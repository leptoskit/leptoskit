//! Brings a running cluster to a release, from inside the cluster.
//!
//! A release starts a Job that is a copy of the cluster's own template (see
//! [`crate::addons::updates`]), so the first step runs the image the cluster
//! has now. All that [`begin`] does is check what is asked for and start a
//! second Job in the release's own image, which knows the settings that go
//! with it. That one runs [`run`]:
//!
//! 1. everything is tried first without changing anything, and the Secrets
//!    only an operator can make are looked for;
//! 2. nodes whose setup changed are set up, one at a time;
//! 3. the settings are applied in the order `up` applies them. Once the
//!    cluster worker's role is, the cluster is asked whether the worker may do
//!    all of it;
//! 4. the database is migrated, and the control plane, the workers and the
//!    notifications hub are rolled out. One that doesn't become ready goes
//!    back to what it ran before.
//!
//! What it says ends up in a public log, so it names objects and never prints
//! what is in them.

use std::borrow::Borrow;
use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::Value;
use serde_json::json;

use crate::PlatformError;
use crate::addons::updates::UPDATES_NAMESPACE;
use crate::addons::workloads::CONTROL_NAMESPACE;
use crate::addons::workloads::NOTIFICATIONS_NAMESPACE;
use crate::addons::workloads::REPLACED_POLICY;
use crate::addons::workloads::WORKER_EGRESS_POLICY;
use crate::config::Cluster;
use crate::config::PlatformConfig;
use crate::config::ReleaseImages;
use crate::nodes::SETUP_ANNOTATION;
use crate::nodes::SETUP_TAINT;
use crate::nodes::Setup;
use crate::nodes::with_own_ids;
use crate::up::APPLY_PHASES;
use crate::up::CommandRunner;
use crate::up::POLICY_PHASE;

mod permissions;

/// Marks the Jobs that do an update, apart from the ones that begin one.
const UPDATE_LABEL: &str = "leptoskit.dev/update";

/// The Job the control plane's database was first migrated by.
const MIGRATION_TEMPLATE: &str = "control-migrate";

/// Where `kubectl apply` keeps what it applied.
const LAST_APPLIED: &str = "kubectl.kubernetes.io/last-applied-configuration";

/// How long is waited between two looks at something.
const POLL: Duration = Duration::from_secs(5);

/// What a release asks of the cluster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
	/// Its tag (`v1.2.3`), or `cloud-` and twelve digits of the commit.
	pub name: String,
	/// The commit it is made from.
	pub revision: String,
	/// `release` or `candidate`.
	pub channel: String,
	/// The images it is made of.
	pub images: ReleaseImages,
	/// Whether to only find out if it could be done.
	pub check: bool,
}

impl Release {
	/// Refuses anything that isn't plainly a release: these words are typed by
	/// whoever may start an update.
	///
	/// # Errors
	///
	/// [`PlatformError::Invalid`] naming the part that is wrong.
	pub fn validate(&self) -> Result<(), PlatformError> {
		let hex = |value: &str, length: usize| {
			value.len() == length
				&& value
					.bytes()
					.all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
		};
		let number = |part: &str| {
			!part.is_empty()
				&& part.bytes().all(|byte| byte.is_ascii_digit())
				&& (part == "0" || !part.starts_with('0'))
		};
		let tag = self.name.strip_prefix('v').is_some_and(|version| {
			version.split('.').count() == 3 && version.split('.').all(number)
		});
		let candidate = self
			.name
			.strip_prefix("cloud-")
			.is_some_and(|commit| hex(commit, 12) && self.revision.starts_with(commit));

		for (right, wrong) in [
			(tag || candidate, "the release's name"),
			(hex(&self.revision, 40), "the release's commit"),
			(
				matches!(self.channel.as_str(), "release" | "candidate"),
				"the release's channel",
			),
		] {
			crate::config::require(right, &format!("{wrong} isn't one"))?;
		}

		for digest in [
			&self.images.control,
			&self.images.worker,
			&self.images.builder,
			&self.images.notifications,
		] {
			crate::config::require(
				digest
					.strip_prefix("sha256:")
					.is_some_and(|digest| hex(digest, 64)),
				"an image's digest isn't one",
			)?;
		}

		Ok(())
	}

	/// What the Job that begins an update was asked for.
	fn asked_for(job: &Value) -> Result<Self, PlatformError> {
		let said = |name: &str| {
			job["metadata"]["annotations"][format!("leptoskit.dev/{name}")]
				.as_str()
				.map(str::to_owned)
				.ok_or_else(|| {
					PlatformError::Invalid(format!("the update doesn't say leptoskit.dev/{name}"))
				})
		};
		let release = Self {
			name: said("release")?,
			revision: said("revision")?,
			channel: said("deploy-channel")?,
			images: ReleaseImages {
				control: said("control-digest")?,
				worker: said("worker-digest")?,
				builder: said("builder-digest")?,
				notifications: said("notifications-digest")?,
			},
			check: match said("update-mode")?.as_str() {
				"check" => true,
				"apply" => false,
				_ => {
					return Err(PlatformError::Invalid(
						"leptoskit.dev/update-mode is `check` or `apply`".into(),
					));
				}
			},
		};
		release.validate()?;
		Ok(release)
	}

	/// The same as arguments of `update`.
	fn arguments(&self) -> Vec<String> {
		let mut arguments: Vec<String> = [
			("--release", &self.name),
			("--revision", &self.revision),
			("--channel", &self.channel),
			("--control-digest", &self.images.control),
			("--worker-digest", &self.images.worker),
			("--builder-digest", &self.images.builder),
			("--notifications-digest", &self.images.notifications),
		]
		.into_iter()
		.flat_map(|(flag, value)| [flag.to_owned(), value.clone()])
		.collect();

		if self.check {
			arguments.push("--check".to_owned());
		}

		arguments
	}

	/// The migration Job's name, the one a rollout looks for.
	fn migration(&self) -> String {
		format!(
			"{MIGRATION_TEMPLATE}-{}-{}",
			self.revision.get(..12).unwrap_or_default(),
			self.images.control.get(7..19).unwrap_or_default()
		)
	}

	/// What a rollout marks a workload with, and checks it by.
	fn marks(&self, digest: &str) -> Value {
		json!({
			"leptoskit.dev/release": self.name,
			"leptoskit.dev/revision": self.revision,
			"leptoskit.dev/image-digest": digest,
			"leptoskit.dev/deploy-channel": self.channel
		})
	}

	/// Which of the images a workload runs.
	fn digest_of(&self, namespace: &str, name: &str) -> Option<&str> {
		match (namespace, name) {
			(CONTROL_NAMESPACE, "control" | "relay") => Some(&self.images.control),
			("kube-system", "cluster-worker") => Some(&self.images.worker),
			("kube-system", "build-worker") => Some(&self.images.builder),
			(NOTIFICATIONS_NAMESPACE, "hub") => Some(&self.images.notifications),
			_ => None,
		}
	}
}

/// The world outside: the cluster, whoever reads along, and the clock.
pub struct Session<'a> {
	/// Runs `kubectl`.
	pub runner: &'a mut dyn CommandRunner,
	/// Says a line of what is going on.
	pub say: &'a mut dyn FnMut(&str),
	/// Lets some time pass.
	pub pause: &'a mut dyn FnMut(Duration),
	/// A directory of its own to write what is applied in.
	pub work: &'a Path,
}

/// Starts the Job that does the update `job` asks for, in the release's image.
///
/// # Errors
///
/// When `job` doesn't ask for a release, another update won't end, or the
/// cluster refuses.
pub fn begin(
	session: &mut Session<'_>,
	job: &str,
	cluster: &str,
	declaration: &str,
) -> Result<(), PlatformError> {
	let asked = session
		.get(UPDATES_NAMESPACE, "job", job)?
		.ok_or_else(|| PlatformError::Invalid("the Job this runs in can't be found".to_owned()))?;
	let release = Release::asked_for(&asked)?;
	session.wait_for_other_updates()?;

	let name = format!("{job}-run");
	let mut pod = asked["spec"]["template"]["spec"].clone();
	let container = &mut pod["containers"][0];
	let image = container["image"].as_str().ok_or_else(|| {
		PlatformError::Invalid("the Job this runs in has no container".to_owned())
	})?;
	container["image"] = json!(crate::config::at_digest(image, &release.images.worker));
	container["args"] = json!(
		["update", "--cluster", cluster, "--config", declaration]
			.map(str::to_owned)
			.into_iter()
			.chain(release.arguments())
			.collect::<Vec<_>>()
	);
	session.create(&json!({
		"apiVersion": "batch/v1",
		"kind": "Job",
		"metadata": {
			"name": name,
			"namespace": UPDATES_NAMESPACE,
			"labels": {UPDATE_LABEL: "run"}
		},
		"spec": {
			"backoffLimit": 0,
			"ttlSecondsAfterFinished": asked["spec"]["ttlSecondsAfterFinished"],
			"template": {"spec": pod}
		}
	}))?;
	(session.say)(&format!("{} is starting", release.name));
	Ok(())
}

/// Brings `cluster` (`<region>/<name>`) to `release`, as declared.
///
/// # Errors
///
/// With what went wrong, once whatever could be put back has been.
pub fn run(
	session: &mut Session<'_>,
	config: &PlatformConfig,
	cluster_key: &str,
	release: &Release,
) -> Result<(), PlatformError> {
	release.validate()?;
	let cluster = cluster_key
		.split_once('/')
		.and_then(|(region, name)| config.regions.get(region)?.clusters.get(name))
		.ok_or_else(|| PlatformError::Invalid(format!("{cluster_key} isn't a declared cluster")))?;
	let mut documents = session.documents(config, cluster_key, release)?;

	session.let_worker_reach_kubernetes(&mut documents)?;
	session.operator_secrets_exist(&documents)?;
	let changes = session.try_everything(&documents)?;
	let nodes = session.nodes_to_set_up(config, cluster)?;

	for node in &nodes {
		(session.say)(&format!("node {} needs setting up", node.node));
	}

	if release.check {
		for change in &changes {
			(session.say)(&format!("{change} would change"));
		}

		if session.has_replaced_policy(&documents)? {
			(session.say)(&format!("networkpolicy/{REPLACED_POLICY} would be removed"));
		}

		let lacks = session.worker_lacks(&documents)?;

		if !lacks.is_empty() {
			(session.say)(&format!(
				"the worker would newly be allowed to {}",
				permissions::listed(&lacks)
			));
		}

		(session.say)(&format!(
			"{} can be rolled out (settings that would change: {}, nodes that would be set up: {})",
			release.name,
			changes.len(),
			nodes.len()
		));
		return Ok(());
	}

	session.set_up_nodes(config, &nodes)?;

	for &phase in APPLY_PHASES {
		session.apply_phase(config, cluster, release, phase, &documents)?;

		if phase == permissions::ROLE_PHASE {
			session.worker_is_allowed(&documents)?;
		}
	}

	(session.say)(&format!("the cluster is on {}", release.name));
	Ok(())
}

/// One thing to apply.
struct Document {
	phase: String,
	file: PathBuf,
	value: Value,
}

impl Document {
	fn kind(&self) -> &str {
		self.value["kind"].as_str().unwrap_or_default()
	}

	fn name(&self) -> &str {
		self.value["metadata"]["name"].as_str().unwrap_or_default()
	}

	fn namespace(&self) -> &str {
		self.value["metadata"]["namespace"]
			.as_str()
			.unwrap_or_default()
	}

	fn is_migration(&self) -> bool {
		self.kind() == "Job" && self.namespace() == CONTROL_NAMESPACE
	}
}

impl Session<'_> {
	/// Runs `kubectl`, and runs it again while the cluster doesn't answer: a
	/// node's setup restarts what answers.
	fn kubectl(&mut self, arguments: &[&str]) -> Result<String, PlatformError> {
		let arguments: Vec<String> = arguments.iter().map(|&word| word.to_owned()).collect();
		let mut left = 36;

		loop {
			match self.runner.run("kubectl", &arguments, None) {
				Err(error) if left > 0 && unanswered(&error.to_string()) => {
					left -= 1;
					(self.pause)(POLL);
				}
				answer => return answer,
			}
		}
	}

	/// An object, or nothing where there is none.
	fn get(
		&mut self,
		namespace: &str,
		kind: &str,
		name: &str,
	) -> Result<Option<Value>, PlatformError> {
		let answer = self.kubectl(&[
			"-n",
			namespace,
			"get",
			kind,
			name,
			"--ignore-not-found",
			"-o",
			"json",
		])?;

		if answer.trim().is_empty() {
			return Ok(None);
		}

		Ok(Some(serde_json::from_str(&answer)?))
	}

	fn write(&self, name: &str, value: &Value) -> Result<PathBuf, PlatformError> {
		let file = self.work.join(name);
		std::fs::write(&file, serde_json::to_vec(value)?)?;
		Ok(file)
	}

	fn create(&mut self, value: &Value) -> Result<(), PlatformError> {
		let file = self.write("create.json", value)?;
		self.kubectl(&["create", "-f", &file.to_string_lossy()])?;
		Ok(())
	}

	/// Applies a file, and answers with the object's name if that changed
	/// anything (or would, when it is only tried).
	fn apply(&mut self, file: &Path, only_try: bool) -> Result<Option<String>, PlatformError> {
		let file = file.to_string_lossy();
		let mut arguments = vec!["apply", "-f", &file];

		if only_try {
			arguments.push("--dry-run=server");
		}

		let answer = self.kubectl(&arguments)?;
		let mut words = answer.split_whitespace();
		let name = words.next().unwrap_or_default().to_owned();
		Ok((words.next() != Some("unchanged")).then_some(name))
	}

	/// The release's settings for this cluster, in the order to apply them.
	fn documents(
		&self,
		config: &PlatformConfig,
		cluster: &str,
		release: &Release,
	) -> Result<Vec<Document>, PlatformError> {
		let prefix = format!("{cluster}/addons/");
		let mut documents = Vec::new();

		for (path, text) in crate::addons::generate(config)? {
			let Some(name) = path.strip_prefix(&prefix) else {
				continue;
			};
			// `50-control-plane-07.yaml`: the phase, then a running number.
			let phase = name.rsplit_once('-').map_or(name, |(phase, _)| phase);
			let mut document = Document {
				phase: phase.to_owned(),
				file: PathBuf::new(),
				value: serde_json::from_str(&text)?,
			};
			release_marks(&mut document, release);
			document.file = self.write(name, &document.value)?;
			documents.push(document);
		}

		Ok(documents)
	}

	/// Adds the addresses Kubernetes answers on here to what the cluster worker
	/// may reach. They should be the declared servers', but a server that was
	/// set up by hand can answer on another, and the worker would lose its
	/// cluster the moment the rule is applied.
	fn let_worker_reach_kubernetes(
		&mut self,
		documents: &mut [Document],
	) -> Result<(), PlatformError> {
		let Some(policy) = documents.iter_mut().find(|document| {
			document.kind() == "NetworkPolicy" && document.name() == WORKER_EGRESS_POLICY
		}) else {
			return Ok(());
		};
		let Some(live) = self.get("default", "endpointslice", "kubernetes")? else {
			return Ok(());
		};
		let Some(egress) = policy.value["spec"]["egress"].as_array_mut() else {
			return Ok(());
		};
		let addresses = live["endpoints"]
			.as_array()
			.into_iter()
			.flatten()
			.filter_map(|endpoint| endpoint["addresses"].as_array())
			.flatten()
			.filter_map(|address| address.as_str()?.parse::<IpAddr>().ok());

		for address in addresses {
			let cidr = format!("{address}/{}", if address.is_ipv4() { 32 } else { 128 });
			let to = json!({"ipBlock": {"cidr": cidr}});

			for port in live["ports"].as_array().into_iter().flatten() {
				let port = json!({"protocol": "TCP", "port": port["port"]});
				let allowed = egress.iter().any(|rule| {
					let has = |list: &str, entry: &Value| {
						rule[list]
							.as_array()
							.is_some_and(|list| list.contains(entry))
					};
					has("to", &to) && has("ports", &port)
				});

				if !allowed {
					egress.push(json!({"to": [to], "ports": [port]}));
				}
			}
		}

		std::fs::write(&policy.file, serde_json::to_vec(&policy.value)?)?;
		Ok(())
	}

	/// Whether the rule that let every platform namespace into the control
	/// plane's is still there, and these settings have the ones it made way
	/// for. Rules add up, so those hold nothing back until it is gone.
	fn has_replaced_policy(
		&mut self,
		documents: &[impl Borrow<Document>],
	) -> Result<bool, PlatformError> {
		let is_replaced = documents.iter().map(Borrow::borrow).any(|document| {
			document.kind() == "NetworkPolicy" && document.namespace() == CONTROL_NAMESPACE
		});

		Ok(is_replaced
			&& self
				.get(CONTROL_NAMESPACE, "networkpolicy", REPLACED_POLICY)?
				.is_some())
	}

	/// Tries every document on the cluster without changing it, and answers
	/// with the ones that would change something.
	fn try_everything(&mut self, documents: &[Document]) -> Result<Vec<String>, PlatformError> {
		let mut changes = Vec::new();
		let mut new_namespaces = BTreeSet::new();

		for document in documents {
			let name = format!("{}/{}", document.kind(), document.name());

			// Nothing can be tried in a namespace that isn't there yet, and a
			// Job that ran can't be applied again.
			if new_namespaces.contains(document.namespace()) {
				changes.push(name);
				continue;
			}

			if document.is_migration() {
				continue;
			}

			match self.apply(&document.file, true) {
				Ok(None) => {}
				Ok(Some(_)) => {
					if document.kind() == "Namespace"
						&& self.get("", "namespace", document.name())?.is_none()
					{
						new_namespaces.insert(document.name());
					}
					changes.push(name);
				}
				// Its kind comes with a chart that is installed on the way.
				Err(error) if error.to_string().contains("no matches for kind") => {
					changes.push(name);
				}
				Err(error) => return Err(error),
			}
		}

		Ok(changes)
	}

	/// The Secrets an operator has to make, as the settings list them.
	fn operator_secrets(documents: &[Document]) -> Result<Vec<Value>, PlatformError> {
		let mut inventory: Vec<Value> = documents
			.iter()
			.find(|document| document.name() == "required-secrets")
			.and_then(|document| document.value["data"]["requirements.json"].as_str())
			.map(serde_json::from_str)
			.transpose()?
			.unwrap_or_default();
		inventory.retain(|secret| secret["createdBy"] == "operator" && secret["optional"] != true);
		Ok(inventory)
	}

	/// The names of a Secret's keys alone: what they hold isn't this program's
	/// to read.
	fn keys_of(&mut self, secret: &Value) -> Result<BTreeSet<String>, PlatformError> {
		let (namespace, name) = named(secret);
		let keys = self.kubectl(&[
			"-n",
			namespace,
			"get",
			"secret",
			name,
			"--ignore-not-found",
			"-o",
			"go-template={{range $key, $value := .data}}{{$key}} {{end}}",
		])?;
		Ok(keys.split_whitespace().map(str::to_owned).collect())
	}

	/// Looks for the Secrets that only an operator can make. One that can be
	/// copied is there if what it copies is.
	fn operator_secrets_exist(&mut self, documents: &[Document]) -> Result<(), PlatformError> {
		let mut missing = Vec::new();

		for secret in Self::operator_secrets(documents)? {
			let mut keys = self.keys_of(&secret)?;

			if secret["copyOf"].is_object() {
				keys.extend(self.keys_of(&secret["copyOf"])?);
			}

			let (namespace, name) = named(&secret);
			missing.extend(
				secret["keys"]
					.as_array()
					.into_iter()
					.flatten()
					.filter_map(Value::as_str)
					.filter(|&key| !keys.contains(key))
					.map(|key| format!("{namespace}/{name} ({key})")),
			);
		}

		crate::config::require(
			missing.is_empty(),
			&format!(
				"this release needs Secrets the cluster doesn't have: {}",
				missing.join(", ")
			),
		)
	}

	/// Brings the copies of the databases' certificates up to date: the
	/// database operator renews those every few months.
	fn copy_certificates(&mut self, documents: &[Document]) -> Result<(), PlatformError> {
		for secret in Self::operator_secrets(documents)? {
			let original = &secret["copyOf"];

			if !original.is_object() {
				continue;
			}

			let mut data = serde_json::Map::new();

			for key in secret["keys"]
				.as_array()
				.into_iter()
				.flatten()
				.filter_map(Value::as_str)
			{
				let value = self.kubectl(&[
					"-n",
					named(original).0,
					"get",
					"secret",
					named(original).1,
					"--ignore-not-found",
					"-o",
					&format!("go-template={{{{index .data \"{key}\"}}}}"),
				])?;

				if !value.trim().is_empty() {
					data.insert(key.to_owned(), json!(value.trim()));
				}
			}

			if data.is_empty() {
				continue;
			}

			let (namespace, name) = named(&secret);
			let file = self.write(
				"copy.json",
				&json!({
					"apiVersion": "v1",
					"kind": "Secret",
					"metadata": {"name": name, "namespace": namespace},
					"data": data
				}),
			)?;

			if let Some(changed) = self.apply(&file, false)? {
				(self.say)(&format!("changed {changed}"));
			}
		}

		Ok(())
	}

	fn nodes_to_set_up(
		&mut self,
		config: &PlatformConfig,
		cluster: &Cluster,
	) -> Result<Vec<Setup>, PlatformError> {
		let nodes = self.kubectl(&["get", "nodes", "-o", "json"])?;
		crate::nodes::outdated(config, cluster, &serde_json::from_str(&nodes)?)
	}

	/// One node at a time, and none after one that failed.
	fn set_up_nodes(
		&mut self,
		config: &PlatformConfig,
		setups: &[Setup],
	) -> Result<(), PlatformError> {
		let Some(workers) = &config.workers else {
			return Ok(());
		};

		for setup in setups {
			(self.say)(&format!("setting node {} up", setup.node));
			self.close(&setup.node)?;
			let outcome = self.stop_own_ids(&setup.node).and_then(|()| {
				self.set_up_node(
					setup,
					&workers.cluster_image,
					config.image_pull_secret.as_deref(),
				)
			});
			let opened = self.open(&setup.node);
			outcome.and(opened)?;
			(self.say)(&format!("node {} is set up", setup.node));
		}

		Ok(())
	}

	fn set_up_node(
		&mut self,
		setup: &Setup,
		image: &str,
		pull_secret: Option<&str>,
	) -> Result<(), PlatformError> {
		self.forget(setup)?;
		self.create(&setup.scripts())?;
		self.create(&setup.pod(image, pull_secret))?;
		self.wait_for_setup(setup)?;
		self.wait_for_node(&setup.node)?;
		self.kubectl(&[
			"annotate",
			"node",
			&setup.node,
			&format!("{SETUP_ANNOTATION}={}", setup.id),
			"--overwrite",
		])?;
		// What it was told names the administrators' addresses.
		self.forget(setup)
	}

	/// Stops the pods that run with ids of their own on a node.
	///
	/// A setup can change how many ids such a pod gets, and a kubelet that
	/// finds one with another number doesn't start, nor k3s with it.
	fn stop_own_ids(&mut self, node: &str) -> Result<(), PlatformError> {
		let on_node = format!("spec.nodeName={node}");
		let pods = self.kubectl(&[
			"get",
			"pods",
			"-A",
			"--field-selector",
			&on_node,
			"-o",
			"json",
		])?;

		for (namespace, name) in with_own_ids(&serde_json::from_str(&pods)?) {
			(self.say)(&format!("stopping {name} while node {node} is set up"));
			self.kubectl(&[
				"-n",
				namespace,
				"delete",
				"pod",
				name,
				"--ignore-not-found",
				"--timeout=300s",
			])?;
		}

		Ok(())
	}

	/// Keeps new pods off a node, those that replace a stopped one too.
	fn close(&mut self, node: &str) -> Result<(), PlatformError> {
		let taint = format!("{SETUP_TAINT}=:NoSchedule");
		self.kubectl(&["taint", "node", node, &taint, "--overwrite"])?;
		Ok(())
	}

	fn open(&mut self, node: &str) -> Result<(), PlatformError> {
		let opened = self.kubectl(&["taint", "node", node, &format!("{SETUP_TAINT}-")]);

		if opened.is_err() {
			(self.say)(&format!(
				"node {node} takes no new pods until the taint {SETUP_TAINT} is off it"
			));
		}

		opened.map(drop)
	}

	fn forget(&mut self, setup: &Setup) -> Result<(), PlatformError> {
		let name = setup.name();
		self.kubectl(&[
			"-n",
			UPDATES_NAMESPACE,
			"delete",
			&format!("pod/{name}"),
			&format!("configmap/{name}"),
			"--ignore-not-found",
		])?;
		Ok(())
	}

	fn wait_for_setup(&mut self, setup: &Setup) -> Result<(), PlatformError> {
		// 45 minutes, which is when Kubernetes stops the pod itself.
		for _ in 0..540 {
			if let Some(pod) = self.get(UPDATES_NAMESPACE, "pod", &setup.name())? {
				match pod["status"]["phase"].as_str() {
					Some("Succeeded") => return Ok(()),
					Some("Failed") => {
						let said =
							pod["status"]["containerStatuses"][0]["state"]["terminated"]["message"]
								.as_str()
								.unwrap_or("the setup was stopped");
						return Err(PlatformError::Invalid(format!(
							"node {}: {}",
							setup.node,
							said.trim()
						)));
					}
					_ => {}
				}
			}
			(self.pause)(POLL);
		}

		Err(PlatformError::Invalid(format!(
			"node {} wasn't set up within 45 minutes",
			setup.node
		)))
	}

	fn wait_for_node(&mut self, node: &str) -> Result<(), PlatformError> {
		self.kubectl(&[
			"wait",
			"--for=condition=Ready",
			&format!("node/{node}"),
			"--timeout=300s",
		])?;
		Ok(())
	}

	fn apply_phase(
		&mut self,
		config: &PlatformConfig,
		cluster: &Cluster,
		release: &Release,
		phase: &str,
		documents: &[Document],
	) -> Result<(), PlatformError> {
		// The workers mount them.
		if phase == "60-workers" {
			self.copy_certificates(documents)?;
		}

		let documents: Vec<&Document> = documents
			.iter()
			.filter(|document| document.phase == phase)
			.collect();

		if documents.is_empty() {
			return Ok(());
		}

		for document in &documents {
			if document.is_migration() {
				self.migrate(document)?;
			} else if release
				.digest_of(document.namespace(), document.name())
				.is_some() && matches!(document.kind(), "Deployment" | "StatefulSet")
			{
				self.roll_out(document)?;
			} else if document.kind() == "HelmChart" {
				self.install_chart(document)?;
			} else if let Some(changed) = self.apply(&document.file, false)? {
				(self.say)(&format!("changed {changed}"));
			}
		}

		// What replaces it is there now.
		if phase == POLICY_PHASE && self.has_replaced_policy(&documents)? {
			self.kubectl(&[
				"-n",
				CONTROL_NAMESPACE,
				"delete",
				"networkpolicy",
				REPLACED_POLICY,
				"--ignore-not-found",
			])?;
			(self.say)(&format!("removed networkpolicy/{REPLACED_POLICY}"));
		}

		// Those two wait for what they roll out as they go.
		if matches!(phase, "50-control-plane" | "60-workers") {
			return Ok(());
		}

		crate::up::wait_after_phase(self.runner, None, config, cluster, phase)
	}

	/// Applies a chart, and waits for k3s to install what changed in it.
	fn install_chart(&mut self, document: &Document) -> Result<(), PlatformError> {
		let install = format!("helm-install-{}", document.name());
		let installed = |job: Option<Value>| {
			let done = job.as_ref().is_some_and(|job| finished(job) == Some(true));
			(
				job.and_then(|job| job["metadata"]["uid"].as_str().map(str::to_owned)),
				done,
			)
		};
		let (before, _) = installed(self.get(document.namespace(), "job", &install)?);

		if self.apply(&document.file, false)?.is_none() {
			return Ok(());
		}

		(self.say)(&format!("installing chart {}", document.name()));

		for attempt in 0..120 {
			let (now, done) = installed(self.get(document.namespace(), "job", &install)?);

			// k3s starts another Job when a chart changed. After a minute
			// without one, nothing it goes by had.
			if done && (now != before || attempt >= 12) {
				return Ok(());
			}
			(self.pause)(POLL);
		}

		Err(PlatformError::Invalid(format!(
			"chart {} wasn't installed within ten minutes",
			document.name()
		)))
	}

	/// Migrates the control plane's database, once for each release.
	fn migrate(&mut self, document: &Document) -> Result<(), PlatformError> {
		self.kubectl(&[
			"-n",
			CONTROL_NAMESPACE,
			"wait",
			"--for=condition=Ready",
			"cluster.postgresql.cnpg.io/control",
			"--timeout=600s",
		])?;
		let name = document.name();
		let mut state = self
			.get(CONTROL_NAMESPACE, "job", name)?
			.map(|job| finished(&job));

		// An earlier try at this release failed. Migrations take up where they
		// left off.
		if state == Some(Some(false)) {
			self.kubectl(&["-n", CONTROL_NAMESPACE, "delete", "job", name])?;
			state = None;
		}

		if state.is_none() {
			(self.say)("migrating the database");
			self.kubectl(&["create", "-f", &document.file.to_string_lossy()])?;
		}

		for _ in 0..240 {
			match self
				.get(CONTROL_NAMESPACE, "job", name)?
				.and_then(|job| finished(&job))
			{
				Some(true) => return self.keep_migration_template(document),
				Some(false) => {
					return Err(PlatformError::Invalid(format!(
						"Job/{name} failed; what serves was left as it was"
					)));
				}
				None => (self.pause)(POLL),
			}
		}

		Err(PlatformError::Invalid(format!(
			"Job/{name} didn't finish within twenty minutes"
		)))
	}

	/// Keeps this release's migration as [`MIGRATION_TEMPLATE`] too, asleep:
	/// what rolls images out by themselves makes its own Job from that one.
	fn keep_migration_template(&mut self, document: &Document) -> Result<(), PlatformError> {
		let mut template = document.value.clone();
		template["metadata"]["name"] = json!(MIGRATION_TEMPLATE);
		template["spec"]["suspend"] = json!(true);
		let marks = &template["metadata"]["annotations"];

		if self
			.get(CONTROL_NAMESPACE, "job", MIGRATION_TEMPLATE)?
			.is_some_and(|job| {
				["revision", "control-digest"]
					.map(|mark| format!("leptoskit.dev/{mark}"))
					.iter()
					.all(|mark| job["metadata"]["annotations"][mark] == marks[mark])
			}) {
			return Ok(());
		}

		// A Job's pods can't be changed in place.
		self.kubectl(&[
			"-n",
			CONTROL_NAMESPACE,
			"delete",
			"job",
			MIGRATION_TEMPLATE,
			"--ignore-not-found",
		])?;
		self.create(&template)
	}

	/// Has what a workload runs with now count as applied, if it was made some
	/// other way. `kubectl` only removes what it knows was applied, so what a
	/// release no longer has, such as a second container, would stay for good.
	fn take_over(&mut self, live: &Value) -> Result<(), PlatformError> {
		if live["metadata"]["annotations"][LAST_APPLIED].is_string() {
			return Ok(());
		}

		let metadata = &live["metadata"];
		let mut applied = json!({
			"apiVersion": live["apiVersion"],
			"kind": live["kind"],
			"metadata": {"name": metadata["name"], "namespace": metadata["namespace"]},
			"spec": live["spec"]
		});

		// Whatever else marks the pods goes on doing so.
		if let Some(pods) = applied["spec"]["template"]["metadata"].as_object_mut() {
			pods.remove("annotations");
		}

		let file = self.write("live.json", &applied)?;
		self.kubectl(&[
			"apply",
			"set-last-applied",
			"--create-annotation",
			"-f",
			&file.to_string_lossy(),
		])?;
		Ok(())
	}

	/// Applies a workload and waits until it is ready, or puts it back.
	fn roll_out(&mut self, document: &Document) -> Result<(), PlatformError> {
		let (namespace, name) = (document.namespace(), document.name());
		let kind = document.kind().to_lowercase();
		let workload = format!("{kind}/{name}");
		let live = self.get(namespace, &kind, name)?;
		let before = live.as_ref().and_then(revision_of);

		if let Some(live) = &live {
			self.take_over(live)?;
		}

		if let Some(changed) = self.apply(&document.file, false)? {
			(self.say)(&format!("changed {changed}"));
		}

		let status = [
			"-n",
			namespace,
			"rollout",
			"status",
			&workload,
			"--timeout=900s",
		];
		let Err(failure) = self.kubectl(&status) else {
			(self.say)(&format!("{name} is ready"));
			return Ok(());
		};
		let after = self
			.get(namespace, &kind, name)?
			.as_ref()
			.and_then(revision_of);

		let (Some(before), true) = (&before, before != after) else {
			return Err(failure);
		};
		(self.say)(&format!("{name} didn't become ready, and is put back"));
		let to = format!("--to-revision={before}");
		let mut undo = vec!["-n", namespace, "rollout", "undo", &workload];

		// A StatefulSet's revisions have names here, and numbers there: it goes
		// back by one.
		if kind == "deployment" {
			undo.push(&to);
		}
		self.kubectl(&undo)?;

		// What the release ran into is said of the old one too, until the
		// cluster has looked at it again.
		for left in (0..12).rev() {
			match self.kubectl(&status) {
				Ok(_) => break,
				Err(error) if left == 0 => return Err(error),
				Err(_) => (self.pause)(POLL),
			}
		}
		Err(PlatformError::Invalid(format!(
			"{name} didn't become ready on this release, and runs what it ran before: {failure}"
		)))
	}

	/// Lets an update that is still going on, from a rollout that was cut
	/// short, come to its end.
	fn wait_for_other_updates(&mut self) -> Result<(), PlatformError> {
		let selector = format!("{UPDATE_LABEL}=run");

		for attempt in 0..720 {
			let jobs: Value = serde_json::from_str(&self.kubectl(&[
				"-n",
				UPDATES_NAMESPACE,
				"get",
				"jobs",
				"-l",
				&selector,
				"-o",
				"json",
			])?)?;

			if jobs["items"]
				.as_array()
				.into_iter()
				.flatten()
				.all(|job| finished(job).is_some())
			{
				return Ok(());
			}

			if attempt == 0 {
				(self.say)("waiting for another update to end");
			}
			(self.pause)(POLL);
		}

		Err(PlatformError::Invalid(
			"another update has been going on for an hour".to_owned(),
		))
	}
}

/// The namespace and the name an entry of the Secrets' list gives.
fn named(secret: &Value) -> (&str, &str) {
	(
		secret["namespace"].as_str().unwrap_or_default(),
		secret["name"].as_str().unwrap_or_default(),
	)
}

/// Which revision of its pods a workload is on.
fn revision_of(workload: &Value) -> Option<String> {
	workload["metadata"]["annotations"]["deployment.kubernetes.io/revision"]
		.as_str()
		.or_else(|| workload["status"]["updateRevision"].as_str())
		.map(str::to_owned)
}

/// Whether a Job has succeeded, or failed; nothing while it runs.
fn finished(job: &Value) -> Option<bool> {
	job["status"]["conditions"]
		.as_array()?
		.iter()
		.filter(|condition| condition["status"] == "True")
		.find_map(|condition| match condition["type"].as_str() {
			Some("Complete") => Some(true),
			Some("Failed") => Some(false),
			_ => None,
		})
}

/// Whether a failure means that the cluster's API wasn't there to answer.
fn unanswered(failure: &str) -> bool {
	[
		"connection refused",
		"connection reset",
		"was refused",
		"i/o timeout",
		"TLS handshake timeout",
		"no route to host",
		"unexpected EOF",
		"http2: client connection lost",
		"Client.Timeout exceeded",
		"apiserver not ready",
		"etcdserver:",
		"(ServiceUnavailable)",
		"currently unable to handle the request",
		"failed calling webhook",
	]
	.iter()
	.any(|sign| failure.contains(sign))
}

/// Puts the release's marks on the workloads it rolls out, and gives the
/// migration the name it is looked for under.
fn release_marks(document: &mut Document, release: &Release) {
	if document.is_migration() {
		let name = release.migration();
		let marks = json!({
			"leptoskit.dev/release": release.name,
			"leptoskit.dev/revision": release.revision,
			"leptoskit.dev/control-digest": release.images.control
		});
		document.value["metadata"]["name"] = json!(name);
		document.value["metadata"]["annotations"] = marks;
		return;
	}

	if !matches!(document.kind(), "Deployment" | "StatefulSet") {
		return;
	}

	let Some(marks) = release
		.digest_of(document.namespace(), document.name())
		.map(|digest| release.marks(digest))
	else {
		return;
	};
	document.value["metadata"]["annotations"] = marks.clone();
	document.value["spec"]["template"]["metadata"]["annotations"] = marks;
}

/// What a declaration says that isn't for a public log: addresses, accounts
/// and people.
#[must_use]
pub fn private_words(config: &PlatformConfig) -> Vec<String> {
	let mut words = vec![
		config.edge.account_id.clone(),
		config.edge.zone_id.clone(),
		config.addons.acme_email.clone(),
	];
	let origins = [&config.object_storage.endpoint].into_iter().chain(
		config
			.object_storage
			.cold
			.as_ref()
			.map(|cold| &cold.endpoint),
	);
	words.extend(
		origins.filter_map(|origin| url::Url::parse(origin).ok()?.host_str().map(str::to_owned)),
	);
	words.extend(
		config
			.control_plane
			.iter()
			.filter_map(|control| control.bootstrap_operator_email.clone()),
	);
	words.extend(
		config
			.admin_cidrs
			.iter()
			.chain(&config.ssh_cidrs)
			.filter(|cidr| !crate::config::ANYWHERE.contains(&cidr.as_str()))
			.map(|cidr| cidr.split('/').next().unwrap_or(cidr).to_owned()),
	);

	for cluster in config
		.regions
		.values()
		.flat_map(|region| region.clusters.values())
	{
		words.extend(cluster.registration_address.clone());

		for node in cluster.nodes.values() {
			if let crate::config::Node::Existing {
				public_address,
				private_address,
				..
			} = node
			{
				words.push(public_address.to_string());
				words.extend(private_address.map(|address| address.to_string()));
			}
		}
	}

	// The longest first, so that no part of one is left standing.
	words.sort_by_key(|word| std::cmp::Reverse(word.len()));
	words
}

/// `line` without any of `private`.
#[must_use]
pub fn redacted(line: &str, private: &[String]) -> String {
	private.iter().fold(line.to_owned(), |line, word| {
		line.replace(word, "[private]")
	})
}
