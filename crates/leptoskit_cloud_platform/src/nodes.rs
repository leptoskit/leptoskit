//! Sets a running cluster's nodes up from inside it.
//!
//! What a node needs is the script [`crate::bootstrap`] makes for it, which
//! `up` runs over SSH. Here a pod hands the same script to the node's own
//! systemd (`nodes/start.sh`), and `nodes/guard.sh` runs it there and puts the
//! node back if k3s isn't healthy afterwards. A node remembers the script it
//! was last set up with, so that one that hasn't changed is left alone.

use std::collections::BTreeMap;

use serde_json::Value;
use serde_json::json;
use sha2::Digest as _;
use sha2::Sha256;

use crate::PlatformError;
use crate::addons::updates::UPDATES_NAMESPACE;
use crate::config::Cluster;
use crate::config::K3S_VERSION;
use crate::config::PlatformConfig;

/// Where a node keeps which script it was set up with.
pub(crate) const SETUP_ANNOTATION: &str = "leptoskit.dev/setup";

/// Keeps new pods off a node while it is set up.
pub(crate) const SETUP_TAINT: &str = "leptoskit.dev/setup";

const START: &str = include_str!("nodes/start.sh");
const GUARD: &str = include_str!("nodes/guard.sh");

/// A node whose setup isn't the one it should have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Setup {
	/// The node's name.
	pub node: String,
	/// What tells this script from another.
	pub id: String,
	script: String,
}

impl Setup {
	/// The name of the pod, and of what it reads.
	pub fn name(&self) -> String {
		format!("node-setup-{}", self.node)
	}

	/// The scripts, as the pod reads them.
	pub fn scripts(&self) -> Value {
		json!({
			"apiVersion": "v1",
			"kind": "ConfigMap",
			"metadata": {"name": self.name(), "namespace": UPDATES_NAMESPACE},
			"data": {"start.sh": START, "guard.sh": GUARD, "setup.sh": self.script}
		})
	}

	/// The pod: on the node itself, and allowed into it.
	pub fn pod(&self, image: &str, pull_secret: Option<&str>) -> Value {
		let mut spec = json!({
			"nodeName": self.node,
			"restartPolicy": "Never",
			"activeDeadlineSeconds": 45 * 60,
			"automountServiceAccountToken": false,
			"hostPID": true,
			"tolerations": [{"operator": "Exists"}],
			"containers": [{
				"name": "setup",
				"image": image,
				"command": ["/bin/sh", "/setup/start.sh"],
				"env": [{"name": "SETUP", "value": self.id}],
				"securityContext": {"privileged": true, "runAsUser": 0, "runAsGroup": 0},
				"volumeMounts": [{"name": "setup", "mountPath": "/setup", "readOnly": true}]
			}],
			"volumes": [{"name": "setup", "configMap": {"name": self.name()}}]
		});

		if let Some(secret) = pull_secret {
			spec["imagePullSecrets"] = json!([{"name": secret}]);
		}

		json!({
			"apiVersion": "v1",
			"kind": "Pod",
			"metadata": {"name": self.name(), "namespace": UPDATES_NAMESPACE},
			"spec": spec
		})
	}
}

/// The namespaces and names of the pods that run in a user namespace of their
/// own, out of what `kubectl get pods -o json` answers.
pub(crate) fn with_own_ids(pods: &Value) -> Vec<(&str, &str)> {
	pods["items"]
		.as_array()
		.into_iter()
		.flatten()
		.filter(|pod| pod["spec"]["hostUsers"] == false)
		.filter_map(|pod| {
			let metadata = &pod["metadata"];
			Some((metadata["namespace"].as_str()?, metadata["name"].as_str()?))
		})
		.collect()
}

/// The cluster's nodes that have to be set up, in the order to do it in, out
/// of what `kubectl get nodes -o json` answers.
///
/// # Errors
///
/// When a declared node isn't in the cluster, or runs a k3s that this release
/// can't take over from.
pub(crate) fn outdated(
	config: &PlatformConfig,
	cluster: &Cluster,
	nodes: &Value,
) -> Result<Vec<Setup>, PlatformError> {
	let live: BTreeMap<&str, &Value> = nodes["items"]
		.as_array()
		.into_iter()
		.flatten()
		.filter_map(|node| Some((node["metadata"]["name"].as_str()?, node)))
		.collect();
	let addresses: BTreeMap<String, String> = live
		.iter()
		.filter_map(|(name, node)| Some(((*name).to_owned(), external_address(node)?.to_owned())))
		.collect();
	let mut setups = Vec::new();

	for (machine, script) in crate::bootstrap::node_scripts(config, cluster, Some(&addresses))? {
		let node = live.get(machine.id.as_str()).ok_or_else(|| {
			PlatformError::Invalid(format!(
				"node {} isn't in the cluster; bring it in with `leptoskit-cloud-platform up`",
				machine.id
			))
		})?;
		can_take_over(
			&machine.id,
			node["status"]["nodeInfo"]["kubeletVersion"]
				.as_str()
				.unwrap_or_default(),
		)?;
		let digest = Sha256::digest(script.as_bytes());
		let mut start = [0; 8];
		start.copy_from_slice(&digest[..8]);
		let id = format!("{:016x}", u64::from_be_bytes(start));

		if node["metadata"]["annotations"][SETUP_ANNOTATION].as_str() != Some(id.as_str()) {
			setups.push(Setup {
				node: machine.id,
				id,
				script,
			});
		}
	}

	Ok(setups)
}

fn external_address(node: &Value) -> Option<&str> {
	node["status"]["addresses"]
		.as_array()?
		.iter()
		.find(|address| address["type"] == "ExternalIP")?["address"]
		.as_str()
}

/// Kubernetes goes up one minor version at a time, and its data doesn't go
/// back: <https://docs.k3s.io/upgrades>.
fn can_take_over(node: &str, live: &str) -> Result<(), PlatformError> {
	let (Some(from), Some(to)) = (k3s_version(live), k3s_version(K3S_VERSION)) else {
		return Err(PlatformError::Invalid(format!(
			"node {node} runs a k3s whose version can't be read"
		)));
	};

	if from > to {
		return Err(PlatformError::Invalid(format!(
			"node {node} runs k3s {live}, newer than this release's {K3S_VERSION}"
		)));
	}

	if from.0 != to.0 || to.1 - from.1 > 1 {
		return Err(PlatformError::Invalid(format!(
			"node {node} runs k3s {live}, too old to go straight to {K3S_VERSION}"
		)));
	}

	Ok(())
}

/// `v1.35.10+k3s1` as numbers that order.
fn k3s_version(version: &str) -> Option<(u32, u32, u32, u32)> {
	let (kubernetes, build) = version.strip_prefix('v')?.split_once("+k3s")?;
	let mut parts = kubernetes.split('.').map(str::parse::<u32>);
	let version = (
		parts.next()?.ok()?,
		parts.next()?.ok()?,
		parts.next()?.ok()?,
		build.parse().ok()?,
	);
	parts.next().is_none().then_some(version)
}

#[cfg(test)]
mod tests {
	use std::collections::BTreeSet;

	use super::*;

	/// The files `script` writes, by how it is written.
	fn written(script: &str) -> BTreeSet<String> {
		let words: Vec<&str> = script.split_whitespace().collect();
		let redirected = words
			.windows(2)
			.filter(|pair| matches!(pair[0], ">" | ">>"))
			.map(|pair| pair[1]);
		let installed = words
			.windows(5)
			.filter(|words| words[0] == "install" && words[1] == "-m")
			.map(|words| words[4]);
		redirected
			.chain(installed)
			.filter(|word| word.starts_with('/'))
			.map(str::to_owned)
			.collect()
	}

	#[test]
	fn the_guard_puts_back_every_file_a_setup_writes() {
		let mut all = BTreeSet::new();

		for declaration in [
			include_str!("../examples/launch.toml"),
			include_str!("../examples/growth.toml"),
			include_str!("../examples/full-stack.toml"),
			include_str!("../examples/scale-1m.toml"),
		] {
			let config = PlatformConfig::parse(declaration).unwrap();

			for cluster in config
				.regions
				.values()
				.flat_map(|region| region.clusters.values())
			{
				let addresses = cluster
					.nodes
					.keys()
					.flat_map(|group| (0..64).map(move |index| format!("{group}-{index}")))
					.map(|node| (node, "203.0.113.10".to_owned()))
					.collect();

				for (_, script) in
					crate::bootstrap::node_scripts(&config, cluster, Some(&addresses)).unwrap()
				{
					all.extend(written(&script));
				}
			}
		}

		let kept: BTreeSet<&str> = GUARD
			.split_once("files=\"")
			.and_then(|(_, rest)| rest.split_once('"'))
			.unwrap()
			.0
			.split_whitespace()
			.collect();
		assert!(all.len() > 10, "{all:?}");
		let forgotten: Vec<&String> = all
			.iter()
			.filter(|file| !kept.contains(file.as_str()))
			.collect();
		assert!(forgotten.is_empty(), "{forgotten:?}");
	}

	#[test]
	fn a_node_is_only_taken_to_a_k3s_it_can_go_to() {
		let (major, minor, patch, build) = k3s_version(K3S_VERSION).unwrap();
		let version = |minor: u32, patch: u32| format!("v{major}.{minor}.{patch}+k3s{build}");
		for good in [
			version(minor, patch),
			version(minor, 0),
			version(minor - 1, 9),
		] {
			can_take_over("box-0", &good).unwrap();
		}
		for bad in [
			version(minor, patch + 1),
			version(minor + 1, 0),
			version(minor - 2, 9),
			"v1.35.10".to_owned(),
			String::new(),
		] {
			can_take_over("box-0", &bad).unwrap_err();
		}
	}
}
