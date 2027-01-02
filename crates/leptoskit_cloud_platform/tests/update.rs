//! An update, against a cluster that keeps what it is given in memory.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use leptoskit_cloud_platform::PlatformError;
use leptoskit_cloud_platform::config::PlatformConfig;
use leptoskit_cloud_platform::config::ReleaseImages;
use leptoskit_cloud_platform::up::CommandRunner;
use leptoskit_cloud_platform::update;
use leptoskit_cloud_platform::update::Release;
use leptoskit_cloud_platform::update::Session;
use serde_json::Value;
use serde_json::json;

const LAST_APPLIED: &str = "kubectl.kubernetes.io/last-applied-configuration";
const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

fn declaration() -> String {
	format!(
		"image_pull_secret = \"platform-pull\"\n{}\n[updates]\n",
		include_str!("../examples/full-stack.toml")
	)
}

fn digest(digit: char) -> String {
	format!("sha256:{}", String::from(digit).repeat(64))
}

fn release() -> Release {
	Release {
		name: "v1.2.3".into(),
		revision: REVISION.into(),
		channel: "release".into(),
		images: ReleaseImages {
			control: digest('a'),
			worker: digest('b'),
			builder: digest('c'),
			notifications: digest('d'),
		},
		check: false,
	}
}

/// An object's kind, namespace and name.
type Key = (String, String, String);

fn key(kind: &str, namespace: &str, name: &str) -> Key {
	(kind.to_lowercase(), namespace.to_owned(), name.to_owned())
}

/// What `kubectl` would do, as far as an update asks it to.
#[derive(Default)]
struct Cluster {
	objects: BTreeMap<Key, Value>,
	/// What changed the cluster, in order.
	changes: Vec<String>,
	/// How many of the next commands nobody answers.
	silent: u32,
	/// A workload that never becomes ready, as `namespace/name`.
	stuck: Option<&'static str>,
	/// Whether the next look at a rollout still sees the one before it.
	stale: bool,
	/// What a node's setup says when it fails.
	setup_fails: Option<&'static str>,
	/// Whether pods that are deleted don't go.
	pods_stay: bool,
	/// Whether migrations fail.
	migration_fails: bool,
	/// What was said to be applied already.
	taken_over: Vec<Value>,
	/// A verb and a resource the worker's role doesn't give it, and how many
	/// times that is asked before it does.
	withheld: Option<(&'static str, &'static str, u32)>,
}

impl Cluster {
	fn put(&mut self, kind: &str, namespace: &str, name: &str, object: Value) {
		self.objects.insert(key(kind, namespace, name), object);
	}

	fn has(&self, kind: &str, namespace: &str, name: &str) -> bool {
		self.objects.contains_key(&key(kind, namespace, name))
	}

	fn object(&self, kind: &str, namespace: &str, name: &str) -> &Value {
		&self.objects[&key(kind, namespace, name)]
	}

	fn changed(&self, change: &str) -> bool {
		self.changes.iter().any(|entry| entry == change)
	}

	fn order(&self, change: &str) -> usize {
		self.changes
			.iter()
			.position(|entry| entry == change)
			.unwrap_or_else(|| panic!("no `{change}` in {:#?}", self.changes))
	}

	/// Deployments have the revision Kubernetes counts, and Jobs end at once.
	fn store(&mut self, key: Key, mut object: Value) {
		match key.0.as_str() {
			"deployment" => {
				let revision =
					self.objects
						.get(&key)
						.and_then(|old| {
							old["metadata"]["annotations"]["deployment.kubernetes.io/revision"]
								.as_str()?
								.parse()
								.ok()
						})
						.unwrap_or(0_u32) + 1;
				object["metadata"]["annotations"]["deployment.kubernetes.io/revision"] =
					json!(revision.to_string());
			}
			"job" => {
				let end = if self.migration_fails {
					"Failed"
				} else {
					"Complete"
				};
				object["status"] = json!({"conditions": [{"type": end, "status": "True"}]});
			}
			"pod" => {
				object["status"] = match self.setup_fails {
					None => json!({"phase": "Succeeded"}),
					Some(said) => json!({
						"phase": "Failed",
						"containerStatuses": [{"state": {"terminated": {"message": said}}}]
					}),
				};
			}
			"helmchart" => {
				let install = format!("helm-install-{}", key.2);
				self.objects.insert(
					self::key("job", &key.1, &install),
					json!({
						"metadata": {"uid": format!("{}", self.changes.len())},
						"status": {"conditions": [{"type": "Complete", "status": "True"}]}
					}),
				);
			}
			_ => {}
		}
		self.objects.insert(key, object);
	}
}

/// Two objects are the same but for what the cluster adds.
fn same(live: &Value, wanted: &Value) -> bool {
	let spoken = |object: &Value| {
		let mut object = object.clone();
		object.as_object_mut().unwrap().remove("status");
		let Some(metadata) = object["metadata"].as_object_mut() else {
			return object;
		};
		if let Some(annotations) = metadata
			.get_mut("annotations")
			.and_then(Value::as_object_mut)
		{
			annotations.remove("deployment.kubernetes.io/revision");
			annotations.remove(LAST_APPLIED);
			annotations.remove("leptoskit.dev/server-certificate");
			if annotations.is_empty() {
				metadata.remove("annotations");
			}
		}
		object
	};
	spoken(live) == spoken(wanted)
}

impl Cluster {
	fn pods_on(&self, node: &str) -> String {
		let pods: Vec<&Value> = self
			.objects
			.iter()
			.filter(|((kind, ..), pod)| kind == "pod" && pod["spec"]["nodeName"] == node)
			.map(|(_, pod)| pod)
			.collect();
		json!({"items": pods}).to_string()
	}

	fn delete(&mut self, namespace: &str, what: &[&str]) {
		let named: Vec<(&str, &str)> = match what {
			[kind @ ("job" | "pod" | "networkpolicy"), name, ..] => vec![(kind, name)],
			more => more
				.iter()
				.filter_map(|word| word.split_once('/'))
				.collect(),
		};

		for (kind, name) in named {
			if self.objects.remove(&key(kind, namespace, name)).is_some() {
				self.changes.push(format!("delete {kind}/{name}"));
			}
		}
	}

	/// Answers a `SubjectAccessReview` by the roles that were applied and what
	/// binds them.
	fn review(&self, review: &Value) -> Value {
		let asked = &review["spec"]["resourceAttributes"];
		let said = |name: &str| asked[name].as_str().unwrap();
		let resource = match said("subresource") {
			"" => said("resource").to_owned(),
			subresource => format!("{}/{subresource}", said("resource")),
		};
		let is_asked_about = |subject: &Value| {
			let (namespace, name) = (&subject["namespace"], &subject["name"]);
			let user = format!(
				"system:serviceaccount:{}:{}",
				namespace.as_str().unwrap(),
				name.as_str().unwrap()
			);
			review["spec"]["user"] == user
		};
		let holds = |list: &Value, word: &str| list.as_array().unwrap().contains(&json!(word));
		let allowed = self
			.objects
			.iter()
			.filter(|((kind, ..), _)| kind == "clusterrolebinding")
			.map(|(_, binding)| binding)
			.filter(|binding| {
				let subjects = binding["subjects"].as_array().unwrap();
				subjects.iter().any(is_asked_about)
			})
			.filter_map(|binding| {
				let role = binding["roleRef"]["name"].as_str().unwrap();
				self.objects.get(&key("ClusterRole", "", role))
			})
			.flat_map(|role| role["rules"].as_array().unwrap())
			.any(|rule| {
				holds(&rule["apiGroups"], said("group"))
					&& holds(&rule["resources"], &resource)
					&& holds(&rule["verbs"], said("verb"))
			});
		let withheld = self
			.withheld
			.is_some_and(|(verb, held, _)| verb == said("verb") && held == resource);
		let mut answer = review.clone();
		answer["status"] = json!({"allowed": allowed && !withheld});

		// As the cluster does.
		answer["spec"]["resourceAttributes"]
			.as_object_mut()
			.unwrap()
			.retain(|_, value| value != "");
		answer
	}

	/// Answers a file of them, one after the other.
	fn reviews(&mut self, file: &str) -> String {
		let list: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
		let answers: Vec<String> = list["items"]
			.as_array()
			.unwrap()
			.iter()
			.map(|review| format!("{:#}", self.review(review)))
			.collect();

		if let Some((_, _, left)) = &mut self.withheld {
			*left = left.saturating_sub(1);
		}

		self.withheld.take_if(|(_, _, left)| *left == 0);
		answers.join("\n")
	}

	fn taint(&mut self, node: &str, taint: &str) {
		self.changes.push(format!("taint {node} {taint}"));
		let taints = match taint.strip_suffix('-') {
			Some(_) => json!([]),
			None => json!([{"key": taint.split('=').next(), "effect": "NoSchedule"}]),
		};
		self.objects.get_mut(&key("node", "", node)).unwrap()["spec"]["taints"] = taints;
	}
}

impl CommandRunner for Cluster {
	fn run(
		&mut self,
		program: &str,
		arguments: &[String],
		_: Option<&Path>,
	) -> Result<String, PlatformError> {
		assert_eq!(program, "kubectl");
		let refuse = |why: &str| Err(PlatformError::Invalid(why.to_owned()));

		if self.silent > 0 {
			self.silent -= 1;
			return refuse("The connection to the server 10.43.0.1:443 was refused");
		}

		let mut words: Vec<&str> = arguments.iter().map(String::as_str).collect();
		let mut namespace = "";

		if words[0] == "-n" {
			namespace = words[1];
			words.drain(..2);
		}

		match words.as_slice() {
			[
				"apply",
				"set-last-applied",
				"--create-annotation",
				"-f",
				file,
			] => {
				let text = std::fs::read_to_string(file).unwrap();
				let object: Value = serde_json::from_str(&text).unwrap();
				let said = |value: &Value| value.as_str().unwrap().to_owned();
				let (kind, metadata) = (said(&object["kind"]), &object["metadata"]);
				let (namespace, name) = (said(&metadata["namespace"]), said(&metadata["name"]));
				self.changes
					.push(format!("take over {}/{name}", kind.to_lowercase()));
				self.objects
					.get_mut(&key(&kind, &namespace, &name))
					.unwrap()["metadata"]["annotations"][LAST_APPLIED] = json!(text);
				self.taken_over.push(object);
				Ok(String::new())
			}
			["create", "-f", file, "-o", "json"] => Ok(self.reviews(file)),
			[verb @ ("apply" | "create"), "-f", file, only_try @ ..] => {
				let object: Value =
					serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
				let kind = object["kind"].as_str().unwrap().to_lowercase();
				let name = object["metadata"]["name"].as_str().unwrap();
				let namespace = object["metadata"]["namespace"].as_str().unwrap_or("");
				let key = key(&kind, namespace, name);

				if !namespace.is_empty() && !self.has("namespace", "", namespace) {
					return refuse(&format!("namespaces \"{namespace}\" not found"));
				}

				let outcome = match self.objects.get(&key) {
					Some(live) if same(live, &object) => "unchanged",
					Some(_) => "configured",
					None => "created",
				};

				if only_try.is_empty() && outcome != "unchanged" {
					self.changes.push(format!("{kind}/{name}"));
					let mut object = object.clone();
					if *verb == "apply" {
						object["metadata"]["annotations"][LAST_APPLIED] = json!(object.to_string());
					}
					self.store(key, object);
				}
				Ok(format!("{kind}/{name} {outcome}\n"))
			}
			["get", "nodes", ..] => {
				let nodes: Vec<&Value> = self
					.objects
					.iter()
					.filter(|((kind, ..), _)| kind == "node")
					.map(|(_, node)| node)
					.collect();
				Ok(json!({"items": nodes}).to_string())
			}
			["get", "jobs", "-l", ..] => {
				let jobs: Vec<&Value> = self
					.objects
					.iter()
					.filter(|((kind, ..), job)| {
						kind == "job" && job["metadata"]["labels"]["leptoskit.dev/update"] == "run"
					})
					.map(|(_, job)| job)
					.collect();
				Ok(json!({"items": jobs}).to_string())
			}
			["get", "secret", name, "--ignore-not-found", "-o", template] => {
				let data = self
					.objects
					.get(&key("secret", namespace, name))
					.and_then(|secret| secret["data"].as_object());
				let answer = match template.split('"').nth(1) {
					Some(key) => data.and_then(|data| data[key].as_str()).map(str::to_owned),
					None => data.map(|data| data.keys().cloned().collect::<Vec<_>>().join(" ")),
				};
				Ok(answer.unwrap_or_default())
			}
			["get", kind, name, "--ignore-not-found", ..] => Ok(self
				.objects
				.get(&key(kind, namespace, name))
				.map(Value::to_string)
				.unwrap_or_default()),
			["get", "pods", "-A", "--field-selector", on, ..] => {
				Ok(self.pods_on(on.strip_prefix("spec.nodeName=").unwrap()))
			}
			["taint", "node", node, taint, ..] => {
				self.taint(node, taint);
				Ok(String::new())
			}
			["annotate", "node", node, set, "--overwrite"] => {
				let (name, value) = set.split_once('=').unwrap();
				self.changes.push(format!("annotate {node}"));
				self.objects.get_mut(&key("node", "", node)).unwrap()["metadata"]["annotations"]
					[name] = json!(value);
				Ok(String::new())
			}
			// CloudNativePG makes the certificate, and nothing here does.
			["get", "secret/shared-server", "-o", _] => Ok("1041".to_owned()),
			["annotate", object, set, "--overwrite"] => {
				let (kind, name) = object.split_once('/').unwrap();
				let (annotation, value) = set.split_once('=').unwrap();
				let live = self.objects.get_mut(&key(kind, namespace, name)).unwrap();
				let annotation = &mut live["metadata"]["annotations"][annotation];

				if *annotation != value {
					*annotation = json!(value);
					self.changes.push(format!("annotate {object}"));
				}
				Ok(String::new())
			}
			["delete", what @ ..] => {
				if self.pods_stay && what[0] == "pod" {
					return refuse("timed out waiting for the condition on pods");
				}
				self.delete(namespace, what);
				Ok(String::new())
			}
			["rollout", "status", workload, _] => {
				let name = workload.split('/').next_back().unwrap();
				if std::mem::take(&mut self.stale)
					|| self.stuck == Some(format!("{namespace}/{name}").as_str())
				{
					return refuse("deployment exceeded its progress deadline");
				}
				Ok(String::new())
			}
			["rollout", "undo", workload, to @ ..] => {
				self.stuck = None;
				self.stale = true;
				self.changes.push(
					format!("undo {workload} {}", to.join(" "))
						.trim()
						.to_owned(),
				);
				Ok(String::new())
			}
			["wait", ..] => Ok(String::new()),
			other => panic!("no such command here: kubectl {}", other.join(" ")),
		}
	}
}

/// A cluster with one node, and every Secret an operator has to make.
fn cluster() -> Cluster {
	let config = PlatformConfig::parse(&declaration()).unwrap();
	let mut cluster = Cluster::default();

	for text in leptoskit_cloud_platform::addons::generate(&config)
		.unwrap()
		.into_values()
	{
		let document: Value = serde_json::from_str(&text).unwrap();

		if document["kind"] == "Namespace" {
			let name = document["metadata"]["name"].as_str().unwrap();
			cluster.put("Namespace", "", name, document.clone());
		}

		if document["metadata"]["name"] == "required-secrets" {
			let inventory: Vec<Value> =
				serde_json::from_str(document["data"]["requirements.json"].as_str().unwrap())
					.unwrap();
			for secret in inventory.iter().filter(|secret| secret["optional"] != true) {
				let (namespace, name) = (
					secret["namespace"].as_str().unwrap(),
					secret["name"].as_str().unwrap(),
				);
				let data = &mut cluster
					.objects
					.entry(key("secret", namespace, name))
					.or_insert_with(|| json!({"data": {}}))["data"];
				for field in secret["keys"].as_array().unwrap() {
					data[field.as_str().unwrap()] = json!("");
				}
			}
		}
	}

	for (region, entry) in &config.regions {
		for (name, declared) in &entry.clusters {
			assert_eq!((region.as_str(), name.as_str()), ("eu", "launch"));
			for group in declared.nodes.keys() {
				cluster.put(
					"Node",
					"",
					&format!("{group}-0"),
					node(&format!("{group}-0")),
				);
			}
		}
	}
	cluster
}

fn node(name: &str) -> Value {
	json!({
		"metadata": {"name": name, "annotations": {}},
		"status": {
			"nodeInfo": {"kubeletVersion": "v1.35.10+k3s1"},
			"addresses": [{"type": "ExternalIP", "address": "203.0.113.10"}]
		}
	})
}

/// Updates `cluster`, and answers with what was said.
fn update(cluster: &mut Cluster, release: &Release) -> (Vec<String>, Result<(), PlatformError>) {
	let config = PlatformConfig::for_release(&declaration(), &release.images).unwrap();
	let work = tempfile::tempdir().unwrap();
	let mut said = Vec::new();
	let result = update::run(
		&mut Session {
			runner: cluster,
			say: &mut |line| said.push(line.to_owned()),
			pause: &mut |_: Duration| {},
			work: work.path(),
		},
		&config,
		"eu/launch",
		release,
	);
	(said, result)
}

#[test]
fn an_update_sets_the_node_up_migrates_and_rolls_out_in_order() {
	let mut cluster = cluster();
	let (said, result) = update(&mut cluster, &release());
	result.unwrap();

	let migration = "job/control-migrate-0123456789ab-aaaaaaaaaaaa";
	let order = [
		"pod/node-setup-box-0",
		"annotate box-0",
		"runtimeclass/gvisor",
		"helmchart/keda",
		"annotate pooler/shared-pooler-rw",
		migration,
		"deployment/control",
		"deployment/relay",
		"deployment/cluster-worker",
		"deployment/hub",
		"cronjob/platform-update",
	]
	.map(|change| cluster.order(change));
	assert!(order.is_sorted(), "{order:?} in {:#?}", cluster.changes);
	assert_eq!(said.last().unwrap(), "the cluster is on v1.2.3");

	// Every workload is on the release's image, and says so the way a rollout
	// checks it.
	for (namespace, name, container, digit) in [
		("leptoskit-cloud-control", "control", "control", 'a'),
		("leptoskit-cloud-control", "relay", "relay", 'a'),
		("kube-system", "cluster-worker", "cluster-worker", 'b'),
		("kube-system", "build-worker", "build-worker", 'c'),
		("leptoskit-notifications", "hub", "hub", 'd'),
	] {
		let workload = cluster.object("deployment", namespace, name);
		let pod = &workload["spec"]["template"];
		let runs = pod["spec"]["containers"]
			.as_array()
			.unwrap()
			.iter()
			.find(|entry| entry["name"] == container)
			.unwrap();
		assert!(
			runs["image"]
				.as_str()
				.unwrap()
				.ends_with(&format!("@{}", digest(digit))),
			"{name}"
		);
		assert_eq!(pod["spec"]["imagePullSecrets"][0]["name"], "platform-pull");
		for annotations in [&workload["metadata"], &pod["metadata"]].map(|of| &of["annotations"]) {
			assert_eq!(annotations["leptoskit.dev/release"], "v1.2.3");
			assert_eq!(annotations["leptoskit.dev/revision"], REVISION);
			assert_eq!(annotations["leptoskit.dev/image-digest"], digest(digit));
			assert_eq!(annotations["leptoskit.dev/deploy-channel"], "release");
		}
	}

	let job = cluster.object(
		"job",
		"leptoskit-cloud-control",
		"control-migrate-0123456789ab-aaaaaaaaaaaa",
	);
	assert_eq!(
		job["metadata"]["annotations"],
		json!({
			"leptoskit.dev/release": "v1.2.3",
			"leptoskit.dev/revision": REVISION,
			"leptoskit.dev/control-digest": digest('a')
		})
	);
	// Its scripts name the administrators' addresses.
	assert!(!cluster.has("configmap", "leptoskit-platform", "node-setup-box-0"));
}

/// Rules add up: while the old one lets every platform namespace in, the ones
/// that replace it hold nothing back.
#[test]
fn the_rule_the_control_planes_own_replaced_is_removed() {
	const REMOVED: &str = "delete networkpolicy/platform-ingress";
	let mut cluster = cluster();
	cluster.put(
		"NetworkPolicy",
		"leptoskit-cloud-control",
		"platform-ingress",
		json!({"metadata": {"name": "platform-ingress"}}),
	);

	let check = Release {
		check: true,
		..release()
	};
	let (said, result) = update(&mut cluster, &check);
	result.unwrap();
	assert!(said.contains(&"networkpolicy/platform-ingress would be removed".to_owned()));
	assert!(cluster.changes.is_empty(), "{:#?}", cluster.changes);

	let (said, result) = update(&mut cluster, &release());
	result.unwrap();
	assert!(said.contains(&"removed networkpolicy/platform-ingress".to_owned()));
	let order = [
		"networkpolicy/control-ingress",
		"networkpolicy/control-db-ingress",
		REMOVED,
		"deployment/control",
	]
	.map(|change| cluster.order(change));
	assert!(order.is_sorted(), "{order:?} in {:#?}", cluster.changes);
	assert!(cluster.has("networkpolicy", "database", "platform-ingress"));

	cluster.changes.clear();
	update(&mut cluster, &release()).1.unwrap();
	assert!(!cluster.changed(REMOVED));
}

/// A server that was set up by hand can answer on an address that isn't the
/// declared one. Without it the worker loses its cluster.
#[test]
fn the_worker_may_reach_kubernetes_wherever_it_answers() {
	let allowed = |live: &str| {
		let mut cluster = cluster();
		cluster.put(
			"EndpointSlice",
			"default",
			"kubernetes",
			json!({
				"endpoints": [{"addresses": [live]}],
				"ports": [{"name": "https", "port": 6443, "protocol": "TCP"}]
			}),
		);
		update(&mut cluster, &release()).1.unwrap();
		let policy = cluster.object("networkpolicy", "kube-system", "cluster-worker-egress");
		let rules = policy["spec"]["egress"].as_array().unwrap().iter();
		rules
			.filter(|rule| rule["ports"][0]["port"] == 6443)
			.flat_map(|rule| rule["to"].as_array().unwrap())
			.map(|peer| peer["ipBlock"]["cidr"].as_str().unwrap().to_owned())
			.collect::<Vec<_>>()
	};

	assert_eq!(allowed("203.0.113.10"), ["203.0.113.10/32"]);
	assert_eq!(allowed("10.9.0.2"), ["203.0.113.10/32", "10.9.0.2/32"]);
	assert_eq!(
		allowed("2001:db8::7"),
		["203.0.113.10/32", "2001:db8::7/128"]
	);
}

#[test]
fn what_a_workload_was_given_by_hand_counts_as_applied() {
	let mut cluster = cluster();
	let by_hand = json!({
		"apiVersion": "apps/v1",
		"kind": "Deployment",
		"metadata": {"name": "build-worker", "namespace": "kube-system", "uid": "1", "annotations": {}},
		"spec": {"template": {
			"metadata": {"labels": {"app": "x"}, "annotations": {"mark": "kept"}},
			"spec": {"initContainers": [{"name": "by-hand"}]}
		}},
		"status": {"readyReplicas": 0}
	});
	cluster.put("Deployment", "kube-system", "build-worker", by_hand);
	let (_, result) = update(&mut cluster, &release());
	result.unwrap();

	assert!(
		cluster.order("take over deployment/build-worker")
			< cluster.order("deployment/build-worker")
	);
	assert_eq!(
		cluster.taken_over,
		[json!({
			"apiVersion": "apps/v1",
			"kind": "Deployment",
			"metadata": {"name": "build-worker", "namespace": "kube-system"},
			"spec": {"template": {
				"metadata": {"labels": {"app": "x"}},
				"spec": {"initContainers": [{"name": "by-hand"}]}
			}}
		})]
	);
	// Made by the update, so there was nothing to take over.
	assert!(!cluster.changed("take over deployment/control"));

	cluster.changes.clear();
	let mut next = release();
	next.name = "v1.2.4".into();
	update(&mut cluster, &next).1.unwrap();
	assert!(cluster.changed("deployment/build-worker"));
	assert!(
		cluster
			.changes
			.iter()
			.all(|change| !change.starts_with("take over")),
		"{:#?}",
		cluster.changes
	);
}

#[test]
fn a_renewed_certificate_reaches_the_worker() {
	let mut cluster = cluster();
	let renewed = json!({"kind": "Secret", "data": {"ca.crt": "bmV3", "ca.key": "c2VjcmV0"}});
	cluster.put("Secret", "database", "shared-ca", renewed);
	let (said, result) = update(&mut cluster, &release());
	result.unwrap();

	let copy = cluster.object("secret", "kube-system", "cluster-worker-postgres-ca");
	assert_eq!(copy["data"], json!({"ca.crt": "bmV3"}));
	assert!(
		cluster.order("secret/cluster-worker-postgres-ca")
			< cluster.order("deployment/cluster-worker")
	);
	assert!(said.iter().all(|line| !line.contains("bmV3")), "{said:?}");
}

#[test]
fn the_migration_stays_behind_asleep_for_a_rollout_to_copy() {
	let mut cluster = cluster();
	cluster.put(
		"Job",
		"leptoskit-cloud-control",
		"control-migrate",
		json!({
			"kind": "Job",
			"metadata": {"name": "control-migrate"},
			"spec": {"template": {"spec": {"containers": [{"image": "old"}]}}}
		}),
	);
	update(&mut cluster, &release()).1.unwrap();

	let template = cluster.object("job", "leptoskit-cloud-control", "control-migrate");
	assert_eq!(template["spec"]["suspend"], true);
	let image = &template["spec"]["template"]["spec"]["containers"][0]["image"];
	assert!(
		image
			.as_str()
			.unwrap()
			.ends_with(&format!("@{}", digest('a')))
	);
}

#[test]
fn a_second_update_to_the_same_release_changes_nothing() {
	let mut cluster = cluster();
	update(&mut cluster, &release()).1.unwrap();
	cluster.changes.clear();
	update(&mut cluster, &release()).1.unwrap();
	assert_eq!(cluster.changes, Vec::<String>::new());
}

#[test]
fn a_check_says_what_would_change_and_changes_nothing() {
	let mut cluster = cluster();
	let (said, result) = update(
		&mut cluster,
		&Release {
			check: true,
			..release()
		},
	);
	result.unwrap();
	assert_eq!(cluster.changes, Vec::<String>::new());
	assert!(said.contains(&"node box-0 needs setting up".to_owned()));
	assert!(said.contains(&"Deployment/control would change".to_owned()));
	assert!(
		said.last().unwrap().starts_with("v1.2.3 can be rolled out"),
		"{said:?}"
	);
}

#[test]
fn a_namespace_that_is_new_is_tried_with_what_goes_in_it() {
	let mut cluster = cluster();
	cluster
		.objects
		.remove(&key("namespace", "", "leptoskit-notifications"));
	let check = Release {
		check: true,
		..release()
	};
	let (said, result) = update(&mut cluster, &check);
	result.unwrap();
	assert!(said.contains(&"Deployment/hub would change".to_owned()));
}

#[test]
fn a_missing_secret_stops_an_update_before_anything_changes() {
	let mut cluster = cluster();
	cluster
		.objects
		.get_mut(&key("secret", "leptoskit-cloud-control", "control-secrets"))
		.unwrap()["data"]
		.as_object_mut()
		.unwrap()
		.remove("smtp-url");
	let error = update(&mut cluster, &release()).1.unwrap_err().to_string();
	assert_eq!(
		error,
		"this release needs Secrets the cluster doesn't have: \
		 leptoskit-cloud-control/control-secrets (smtp-url)"
	);
	assert_eq!(cluster.changes, Vec::<String>::new());
}

#[test]
fn a_worker_the_cluster_does_not_allow_its_work_stops_an_update() {
	let mut cluster = cluster();
	cluster.withheld = Some(("patch", "deployments", u32::MAX));
	let error = update(&mut cluster, &release()).1.unwrap_err().to_string();

	assert_eq!(
		error,
		"the cluster doesn't let the worker patch `deployments` in `apps`, which its role allows; \
		 the worker was left as it was"
	);
	assert!(cluster.changed("clusterrole/leptoskit-cloud-runtime"));

	for later in [
		"helmchart/keda",
		"deployment/control",
		"deployment/cluster-worker",
	] {
		assert!(!cluster.changed(later), "{later} in {:#?}", cluster.changes);
	}
}

#[test]
fn a_role_the_cluster_does_not_go_by_yet_is_waited_for() {
	let mut cluster = cluster();
	cluster.withheld = Some(("get", "pods/log", 3));
	update(&mut cluster, &release()).1.unwrap();
	assert!(cluster.changed("deployment/cluster-worker"));
}

#[test]
fn a_check_names_what_the_worker_would_newly_be_allowed() {
	let mut cluster = cluster();
	update(&mut cluster, &release()).1.unwrap();
	cluster.changes.clear();
	let check = Release {
		check: true,
		..release()
	};
	let newly = "the worker would newly be allowed to";
	let (said, _) = update(&mut cluster, &check);
	assert!(said.iter().all(|line| !line.starts_with(newly)), "{said:?}");

	// The role of an earlier release.
	let role = key("ClusterRole", "", "leptoskit-cloud-runtime");
	cluster.objects.get_mut(&role).unwrap()["rules"]
		.as_array_mut()
		.unwrap()
		.retain(|rule| rule["resources"] != json!(["pods/log"]));
	let (said, result) = update(&mut cluster, &check);
	result.unwrap();
	assert!(
		said.contains(&format!("{newly} get `pods/log`")),
		"{said:?}"
	);
	assert_eq!(cluster.changes, Vec::<String>::new());
}

#[test]
fn a_node_that_fails_its_setup_stops_an_update_before_the_settings() {
	let mut cluster = cluster();
	cluster.setup_fails = Some("the setup failed, and the node is back as it was\n");
	let error = update(&mut cluster, &release()).1.unwrap_err().to_string();
	assert_eq!(
		error,
		"node box-0: the setup failed, and the node is back as it was"
	);
	assert_eq!(
		cluster.changes,
		[
			"taint box-0 leptoskit.dev/setup=:NoSchedule",
			"configmap/node-setup-box-0",
			"pod/node-setup-box-0",
			"taint box-0 leptoskit.dev/setup-"
		]
	);

	// It isn't marked as set up, so the next try does it again.
	cluster.setup_fails = None;
	update(&mut cluster, &release()).1.unwrap();
	assert!(cluster.changed("annotate box-0"));
}

/// A build worker on `box-0`, in a user namespace of its own, beside a pod
/// that isn't.
fn with_a_build_worker(mut cluster: Cluster) -> Cluster {
	let pod = |name: &str, host_users: bool| {
		json!({
			"metadata": {"namespace": "kube-system", "name": name},
			"spec": {"nodeName": "box-0", "hostUsers": host_users}
		})
	};
	for (name, host_users) in [("build-worker-1", false), ("coredns-1", true)] {
		cluster.put("Pod", "kube-system", name, pod(name, host_users));
	}
	cluster
}

#[test]
fn a_pod_with_ids_of_its_own_is_gone_while_its_node_is_set_up() {
	let mut cluster = with_a_build_worker(cluster());
	let (said, result) = update(&mut cluster, &release());
	result.unwrap();

	let closed = cluster.order("taint box-0 leptoskit.dev/setup=:NoSchedule");
	let stopped = cluster.order("delete pod/build-worker-1");
	let set_up = cluster.order("pod/node-setup-box-0");
	let opened = cluster.order("taint box-0 leptoskit.dev/setup-");
	assert!(closed < stopped && stopped < set_up && set_up < opened);
	assert!(opened < cluster.order("deployment/build-worker"));
	assert!(cluster.has("pod", "kube-system", "coredns-1"));
	assert!(
		said.contains(&"stopping build-worker-1 while node box-0 is set up".to_owned()),
		"{said:#?}"
	);
}

#[test]
fn a_pod_that_does_not_go_stops_the_setup_before_it_starts() {
	let mut cluster = with_a_build_worker(cluster());
	cluster.pods_stay = true;
	let error = update(&mut cluster, &release()).1.unwrap_err().to_string();
	assert_eq!(error, "timed out waiting for the condition on pods");
	assert_eq!(
		cluster.changes,
		[
			"taint box-0 leptoskit.dev/setup=:NoSchedule",
			"taint box-0 leptoskit.dev/setup-"
		]
	);
}

#[test]
fn a_cluster_that_stops_answering_for_a_while_is_waited_for() {
	let mut cluster = cluster();
	cluster.silent = 30;
	update(&mut cluster, &release()).1.unwrap();

	cluster.silent = 100;
	let error = update(&mut cluster, &release()).1.unwrap_err().to_string();
	assert!(error.contains("was refused"), "{error}");
}

#[test]
fn a_failed_migration_leaves_what_serves_alone_and_is_tried_again() {
	let mut cluster = cluster();
	cluster.migration_fails = true;
	let error = update(&mut cluster, &release()).1.unwrap_err().to_string();
	assert!(error.contains("what serves was left as it was"), "{error}");
	assert!(!cluster.changed("deployment/control"));

	cluster.migration_fails = false;
	update(&mut cluster, &release()).1.unwrap();
	assert!(cluster.changed("delete job/control-migrate-0123456789ab-aaaaaaaaaaaa"));
	assert!(cluster.changed("deployment/control"));
}

#[test]
fn a_workload_that_never_becomes_ready_is_put_back() {
	let mut cluster = cluster();
	update(&mut cluster, &release()).1.unwrap();
	cluster.changes.clear();
	cluster.stuck = Some("leptoskit-cloud-control/control");

	let mut next = release();
	next.name = "v1.2.4".into();
	next.images.control = digest('e');
	let error = update(&mut cluster, &next).1.unwrap_err().to_string();
	assert!(
		error.starts_with("control didn't become ready on this release, and runs what it ran"),
		"{error}"
	);
	assert!(cluster.changed("undo deployment/control --to-revision=1"));
	// Nothing after it was touched.
	assert!(!cluster.changed("deployment/cluster-worker"));
}

#[test]
fn a_workload_that_was_never_there_has_nothing_to_go_back_to() {
	let mut cluster = cluster();
	cluster.stuck = Some("kube-system/build-worker");
	let error = update(&mut cluster, &release()).1.unwrap_err().to_string();
	assert_eq!(error, "deployment exceeded its progress deadline");
	assert!(
		!cluster
			.changes
			.iter()
			.any(|change| change.starts_with("undo"))
	);
}

#[test]
fn a_node_outside_what_this_release_can_take_over_is_refused() {
	for (version, why) in [
		("v1.36.0+k3s1", "newer than this release's"),
		("v1.35.10+k3s2", "newer than this release's"),
		("v1.33.9+k3s1", "too old to go straight to"),
		("v1.35.10", "whose version can't be read"),
	] {
		let mut cluster = cluster();
		cluster.objects.get_mut(&key("node", "", "box-0")).unwrap()["status"]["nodeInfo"]["kubeletVersion"] =
			json!(version);
		let error = update(&mut cluster, &release()).1.unwrap_err().to_string();
		assert!(error.contains(why), "{version}: {error}");
		assert_eq!(cluster.changes, Vec::<String>::new());
	}

	let mut cluster = cluster();
	cluster.objects.remove(&key("node", "", "box-0"));
	let error = update(&mut cluster, &release()).1.unwrap_err().to_string();
	assert!(error.contains("node box-0 isn't in the cluster"), "{error}");
}

/// The Job a release starts, as the cluster has it.
fn begun(annotations: &[(&str, &str)]) -> Value {
	let config = PlatformConfig::parse(&declaration()).unwrap();
	let template: Value = leptoskit_cloud_platform::addons::generate(&config)
		.unwrap()
		.values()
		.map(|text| serde_json::from_str::<Value>(text).unwrap())
		.find(|document| document["kind"] == "CronJob")
		.unwrap();
	let mut job = json!({
		"kind": "Job",
		"metadata": {"name": "asked", "namespace": "leptoskit-platform", "annotations": {
			"leptoskit.dev/release": "v1.2.3",
			"leptoskit.dev/revision": REVISION,
			"leptoskit.dev/deploy-channel": "release",
			"leptoskit.dev/control-digest": digest('a'),
			"leptoskit.dev/worker-digest": digest('b'),
			"leptoskit.dev/builder-digest": digest('c'),
			"leptoskit.dev/notifications-digest": digest('d'),
			"leptoskit.dev/update-mode": "apply"
		}},
		"spec": template["spec"]["jobTemplate"]["spec"]
	});
	for (name, value) in annotations {
		job["metadata"]["annotations"][format!("leptoskit.dev/{name}")] = json!(value);
	}
	job
}

fn begin(cluster: &mut Cluster) -> Result<(), PlatformError> {
	let work = tempfile::tempdir().unwrap();
	update::begin(
		&mut Session {
			runner: cluster,
			say: &mut |_| {},
			pause: &mut |_: Duration| {},
			work: work.path(),
		},
		"asked",
		"eu/launch",
		"/etc/leptoskit/platform.toml",
	)
}

#[test]
fn an_update_begins_in_the_release_s_own_image() {
	let mut cluster = cluster();
	cluster.put("job", "leptoskit-platform", "asked", begun(&[]));
	begin(&mut cluster).unwrap();

	let job = cluster.object("job", "leptoskit-platform", "asked-run");
	let pod = &job["spec"]["template"]["spec"];
	let container = &pod["containers"][0];
	assert!(
		container["image"]
			.as_str()
			.unwrap()
			.ends_with(&format!("leptoskit-cloud-worker@{}", digest('b')))
	);
	assert_eq!(pod["serviceAccountName"], "platform-updater");

	// The arguments are ones the release's program takes.
	let words = ["leptoskit-cloud-platform"].into_iter().chain(
		container["args"]
			.as_array()
			.unwrap()
			.iter()
			.map(|word| word.as_str().unwrap()),
	);
	let parsed = <leptoskit_cloud_platform::cli::Cli as clap::Parser>::try_parse_from(words);
	assert!(
		matches!(
			parsed.unwrap().command,
			leptoskit_cloud_platform::cli::Operation::Update { .. }
		),
		"{container:#}"
	);
}

#[test]
fn an_update_begins_only_for_something_that_is_plainly_a_release() {
	let short = "sha256:abc";
	let upper = digest('A');

	for (name, value) in [
		("release", "latest"),
		("release", "v1.2"),
		("release", "v01.2.3"),
		("release", "v1.2.3 --check"),
		("release", "cloud-ffffffffffff"),
		("revision", "main"),
		("deploy-channel", "nightly"),
		("control-digest", short),
		("worker-digest", upper.as_str()),
		("builder-digest", ""),
		("notifications-digest", "latest"),
		("update-mode", "force"),
	] {
		let mut cluster = cluster();
		cluster.put(
			"job",
			"leptoskit-platform",
			"asked",
			begun(&[(name, value)]),
		);
		assert!(begin(&mut cluster).is_err(), "{name}: {value}");
		assert_eq!(cluster.changes, Vec::<String>::new());
	}

	let mut cluster = cluster();
	cluster.put(
		"job",
		"leptoskit-platform",
		"asked",
		begun(&[
			("release", "cloud-0123456789ab"),
			("deploy-channel", "candidate"),
		]),
	);
	begin(&mut cluster).unwrap();
}

#[test]
fn an_update_waits_for_the_one_before_it() {
	let mut cluster = cluster();
	cluster.put("job", "leptoskit-platform", "asked", begun(&[]));
	cluster.put(
		"job",
		"leptoskit-platform",
		"earlier-run",
		json!({"metadata": {"labels": {"leptoskit.dev/update": "run"}}, "status": {}}),
	);
	let error = begin(&mut cluster).unwrap_err().to_string();
	assert!(error.contains("another update"), "{error}");
	assert_eq!(cluster.changes, Vec::<String>::new());
}

#[test]
fn what_is_said_names_no_address_account_or_person() {
	let mut config = PlatformConfig::parse(&declaration()).unwrap();
	config.ssh_cidrs = vec!["198.51.100.7/32".into(), "0.0.0.0/0".into()];
	let private = update::private_words(&config);
	let line = update::redacted(
		"Service at 203.0.113.10 refused operator@example.com from 192.0.2.0/24 and 198.51.100.7 through s3.example.com to 0.0.0.0",
		&private,
	);
	assert_eq!(
		line,
		"Service at [private] refused [private] from [private]/24 and [private] through [private] to 0.0.0.0"
	);
}
