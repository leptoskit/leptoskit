//! Deterministic dependency-ordered activation planning across and within
//! hosts.
//!
//! Each selected unit's `depends_on` prerequisites must also be selected so
//! their readiness can be observed before dependent units or hosts activate.
//! Cross-host dependencies establish a strict host activation order; same-host
//! dependencies establish per-host `unit_order` enforced by `instances.sh`.
use std::collections::BTreeMap;
use std::collections::BTreeSet;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_config::graph::Unit;
use leptoskit_config::graph::plan::Plan;
use serde_json::Value;

/// Deterministic activation ordering for a selected graph release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ActivationPlan {
	/// Hosts in dependency-respecting activation order.
	pub host_order: Vec<String>,
	/// Per-host units in dependency-respecting startup order.
	pub host_unit_orders: BTreeMap<String, Vec<String>>,
	/// Hosts that contain at least one intra-host `depends_on` edge.
	pub hosts_with_internal_deps: BTreeSet<String>,
}

/// Computes deterministic topological host and per-host unit activation orders.
///
/// # Errors
///
/// Fails closed if any selected unit depends on an unselected unit or if
/// cross-host dependencies form a host-level cycle that cannot be activated
/// cleanly one host at a time.
pub(super) fn plan(graph: &Plan, inventory: &Value) -> Result<ActivationPlan> {
	let selected_names: Vec<String> = inventory
		.as_object()
		.context("release inventory missing")?
		.keys()
		.cloned()
		.collect();

	let mut selected_units: BTreeSet<Unit> = BTreeSet::new();

	for name in &selected_names {
		let unit = super::super::unit(name)?;
		ensure!(
			graph.placements().contains_key(&unit),
			"selected unit `{name}` has no placement in graph"
		);
		selected_units.insert(unit);
	}

	// Every readiness prerequisite of a selected unit must be part of this
	// release so its live readiness is verified before activating dependents.
	for unit in &selected_units {
		for dependency in &graph.placements()[unit].depends_on {
			ensure!(
				selected_units.contains(dependency),
				"selected unit `{unit}` depends on `{dependency}`, which is not selected; include \
				 `--unit {dependency}` so readiness can be observed in order"
			);
		}
	}

	let mut units_by_host: BTreeMap<String, BTreeSet<Unit>> = BTreeMap::new();

	for unit in &selected_units {
		let host = graph.placements()[unit].host.clone();
		units_by_host.entry(host).or_default().insert(unit.clone());
	}

	let mut host_unit_orders = BTreeMap::new();
	let mut hosts_with_internal_deps = BTreeSet::new();
	let mut host_deps: BTreeMap<String, BTreeSet<String>> = units_by_host
		.keys()
		.map(|host| (host.clone(), BTreeSet::new()))
		.collect();

	for (host, units) in &units_by_host {
		let mut unit_deps: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();

		for unit in units {
			let unit_name = unit.to_string();
			let entry = unit_deps.entry(unit_name).or_default();

			for dependency in &graph.placements()[unit].depends_on {
				let dep_host = &graph.placements()[dependency].host;

				if dep_host == host {
					hosts_with_internal_deps.insert(host.clone());
					entry.insert(dependency.to_string());
				} else {
					host_deps
						.entry(host.clone())
						.or_default()
						.insert(dep_host.clone());
				}
			}
		}

		let ordered = topo_sort(&unit_deps, "same-host unit dependency cycle")?;
		host_unit_orders.insert(host.clone(), ordered);
	}

	let host_order = topo_sort(
		&host_deps,
		"cross-host dependency cycle prevents ordered host-by-host activation",
	)?;

	Ok(ActivationPlan {
		host_order,
		host_unit_orders,
		hosts_with_internal_deps,
	})
}

/// Deterministic Kahn's topological sort using `BTreeSet` tie-breaking.
/// `deps[node]` holds the set of prerequisites that must precede `node`.
fn topo_sort(deps: &BTreeMap<String, BTreeSet<String>>, cycle_msg: &str) -> Result<Vec<String>> {
	let mut indegree: BTreeMap<String, usize> = BTreeMap::new();
	let mut dependents: BTreeMap<String, Vec<String>> = BTreeMap::new();

	for (node, prereqs) in deps {
		indegree.insert(node.clone(), prereqs.len());

		for prereq in prereqs {
			dependents
				.entry(prereq.clone())
				.or_default()
				.push(node.clone());
		}
	}

	let mut ready: BTreeSet<String> = indegree
		.iter()
		.filter(|&(_, &deg)| deg == 0)
		.map(|(node, _)| node.clone())
		.collect();
	let mut order = Vec::with_capacity(deps.len());

	while let Some(node) = ready.pop_first() {
		order.push(node.clone());

		if let Some(children) = dependents.get(&node) {
			for child in children {
				let deg = indegree
					.get_mut(child)
					.context("missing topological indegree")?;
				*deg -= 1;

				if *deg == 0 {
					ready.insert(child.clone());
				}
			}
		}
	}

	if order.len() != deps.len() {
		let stuck: Vec<String> = indegree
			.into_iter()
			.filter(|(_, deg)| *deg > 0)
			.map(|(node, _)| node)
			.collect();
		anyhow::bail!("{cycle_msg}: {}", stuck.join(", "));
	}

	Ok(order)
}

#[cfg(test)]
mod tests {
	use leptoskit_config::graph::plan::Host;
	use leptoskit_config::graph::plan::Placement;
	use serde_json::json;

	use super::*;

	fn placement(unit: Unit, host: &str, depends_on: Vec<Unit>) -> Placement {
		Placement {
			unit,
			host: host.to_owned(),
			requires_exclusive_host: false,
			container_runtime: None,
			artifacts: Vec::new(),
			depends_on,
		}
	}

	fn host(name: &str) -> Host {
		Host {
			name: name.to_owned(),
			exclusive: false,
			container_runtime: None,
		}
	}

	#[test]
	fn orders_cross_host_and_same_host_dependencies_deterministically() {
		let db = Unit::Service("db".into());
		let api = Unit::Service("api".into());
		let worker = Unit::Service("worker".into());
		let web = Unit::Frontend("web".into());

		// Note host names intentionally reverse alphabetical vs dependency order:
		// z-db -> m-app (api -> worker) -> a-edge (web).
		let graph = Plan::new(
			vec![host("a-edge"), host("m-app"), host("z-db")],
			Vec::new(),
			vec![
				placement(db.clone(), "z-db", vec![]),
				placement(api.clone(), "m-app", vec![db.clone()]),
				placement(worker.clone(), "m-app", vec![api.clone()]),
				placement(web.clone(), "a-edge", vec![api.clone()]),
			],
			Vec::new(),
			Vec::new(),
			Vec::new(),
		)
		.unwrap();

		let inventory = json!({
			"frontends.web": {},
			"services.worker": {},
			"services.api": {},
			"services.db": {},
		});
		let planned = plan(&graph, &inventory).unwrap();
		assert_eq!(planned.host_order, vec!["z-db", "m-app", "a-edge"]);
		assert_eq!(
			planned.host_unit_orders["m-app"],
			vec!["services.api", "services.worker"]
		);
		assert!(planned.hosts_with_internal_deps.contains("m-app"));
		assert!(!planned.hosts_with_internal_deps.contains("z-db"));
		assert!(!planned.hosts_with_internal_deps.contains("a-edge"));
	}

	#[test]
	fn rejects_unselected_dependency_before_activation() {
		let api = Unit::Service("api".into());
		let web = Unit::Frontend("web".into());
		let graph = Plan::new(
			vec![host("app")],
			Vec::new(),
			vec![
				placement(api.clone(), "app", vec![]),
				placement(web.clone(), "app", vec![api.clone()]),
			],
			Vec::new(),
			Vec::new(),
			Vec::new(),
		)
		.unwrap();

		let error = plan(&graph, &json!({"frontends.web": {}}))
			.expect_err("must reject missing dependency");
		assert!(
			error.to_string().contains("services.api"),
			"unexpected error: {error}"
		);
	}

	#[test]
	fn rejects_cross_host_dependency_cycle() {
		let a = Unit::Service("a".into());
		let b = Unit::Service("b".into());
		let c = Unit::Service("c".into());
		let d = Unit::Service("d".into());
		// Acyclic at the unit level (a -> b and c -> d), but cyclic across hosts
		// (h1 -> h2 via b, h2 -> h1 via d).
		let graph = Plan::new(
			vec![host("h1"), host("h2")],
			Vec::new(),
			vec![
				placement(a.clone(), "h1", vec![]),
				placement(b.clone(), "h2", vec![a.clone()]),
				placement(c.clone(), "h2", vec![]),
				placement(d.clone(), "h1", vec![c.clone()]),
			],
			Vec::new(),
			Vec::new(),
			Vec::new(),
		)
		.unwrap();

		let inventory = json!({
			"services.a": {},
			"services.b": {},
			"services.c": {},
			"services.d": {},
		});
		let error = plan(&graph, &inventory).expect_err("must reject cross-host cycle");
		assert!(
			error.to_string().contains("cross-host dependency cycle"),
			"unexpected error: {error}"
		);
	}
}
