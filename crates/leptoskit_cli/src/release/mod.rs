//! Offline release routing for a trusted build job. Only the selected
//! shipped native build is a baseline, never a tag or the newest release.

mod deliver;
mod evidence;
mod history;

#[cfg(test)]
mod tests;

use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_codepush::hash_bytes;
use leptoskit_codepush::native_distribution_allowed;
use semver::Version;
use serde::Deserialize;
use serde::Serialize;

use self::evidence::FileDigest;
use self::history::Snapshot;

/// Offline native release commands.
#[derive(Debug, clap::Subcommand)]
pub enum ReleaseCommand {
	/// Signs a verified guest and stages its rollout in a local release store.
	Deliver(deliver::Args),
	/// Internal child process for target selection and build log isolation.
	#[command(hide = true)]
	PrepareEvidence {
		#[arg(value_enum)]
		target: crate::native::Target,
		#[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
		build_number: u64,
	},
	/// Prepares an unsigned iOS or Android release and prints its evidence pin.
	Evidence {
		/// Trusted plan request naming the checked-out candidate.
		#[arg(long)]
		input: PathBuf,
		/// Explicit, nonempty JSON data contract.
		#[arg(long)]
		data: PathBuf,
		/// New directory name beside the request, outside the checkout.
		#[arg(long)]
		out: String,
	},
	/// Prints a JSON routing decision from immutable Git history and build evidence.
	Plan {
		/// Trusted release request in JSON, run from the app's Git root.
		#[arg(long)]
		input: PathBuf,
		/// Approved lowercase SHA-256 of the exact tree request bytes.
		#[arg(long, requires = "merged_commit", value_name = "PIN")]
		request_sha256: Option<String>,
		/// Full commit ID checked out at HEAD after merging the approved tree.
		#[arg(long, requires = "request_sha256", value_name = "COMMIT")]
		merged_commit: Option<String>,
	},
}

pub(crate) fn run(command: ReleaseCommand) -> Result<()> {
	let plan = match command {
		ReleaseCommand::Deliver(args) => return args.run(),
		ReleaseCommand::PrepareEvidence {
			target,
			build_number,
		} => {
			ensure!(
				matches!(
					target,
					crate::native::Target::Ios | crate::native::Target::Android
				),
				"expected an iOS or Android device target"
			);
			return crate::native::prepare_release(target, Some(build_number));
		}
		ReleaseCommand::Evidence { input, data, out } => {
			let pin = evidence::produce(&input, &data, &out)?;
			println!("{}", serde_json::to_string(&pin)?);
			return Ok(());
		}
		ReleaseCommand::Plan {
			input,
			request_sha256,
			merged_commit,
		} => plan_input(
			Path::new("."),
			&input,
			request_sha256.as_deref(),
			merged_commit.as_deref(),
		)?,
	};

	println!("{}", serde_json::to_string(&plan)?);
	ensure!(
		plan.route != Route::Reject,
		"release requires a corrected version or intent"
	);
	Ok(())
}

fn plan_input(root: &Path, input: &Path, pin: Option<&str>, merged: Option<&str>) -> Result<Plan> {
	let bytes = std::fs::read(input)?;
	let parse = || {
		serde_json::from_slice::<Request>(&bytes)
			.with_context(|| format!("read release request {}", input.display()))
	};

	let request = match (pin, merged) {
		(None, None) => parse()?,
		(Some(pin), Some(merged)) => {
			ensure!(
				hash_bytes(&bytes) == pin,
				"release request SHA-256 mismatch"
			);
			let mut request = parse()?;
			// Direct requests historically allow an absent baseline. An approval
			// must explicitly name the shipped build or declare the first release.
			let fields: serde_json::Value = serde_json::from_slice(&bytes)?;
			let shipped = fields
				.get("shipped")
				.context("missing explicit shipped field")?;
			ensure!(
				match request.intent {
					Intent::Bootstrap => shipped.is_null(),
					_ => shipped.is_object(),
				},
				"expected explicit shipped revision, null only for bootstrap"
			);
			ensure!(
				fields["candidate"].is_object()
					&& (fields["previous"].is_null() || fields["previous"].is_object()),
				"expected named revision fields"
			);
			request.candidate.commit =
				history::approved_commit(root, merged, &request.candidate.commit)?;
			request
		}

		_ => anyhow::bail!("--request-sha256 and --merged-commit must be supplied together"),
	};

	plan(
		root,
		input.parent().context("missing input directory")?,
		request,
	)
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Request {
	app_id: String,
	target: String,
	platform: String,
	distribution: String,
	intent: Intent,
	candidate: Revision,
	shipped: Option<Revision>,
	#[serde(skip_serializing_if = "Option::is_none")]
	previous: Option<Revision>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Revision {
	commit: String,
	version: String,
	build: u64,
	#[serde(skip_serializing_if = "Option::is_none")]
	evidence: Option<FileDigest>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Intent {
	Bootstrap,
	Patch,
	Minor,
	Major,
	Breaking,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum Route {
	Store,
	Ota,
	Reject,
}

#[derive(Debug, Serialize)]
struct Plan {
	release_id: String,
	route: Route,
	reasons: Vec<&'static str>,
	#[serde(skip_serializing_if = "Option::is_none")]
	ota: Option<evidence::OtaInputs>,
	#[serde(flatten)]
	request: Request,
}

impl Request {
	// A retry with a different staging directory or newly available evidence
	// is still the same release. Persist the decision alongside this key.
	fn release_id(&self, candidate: &Revision) -> Result<String> {
		Ok(hash_bytes(&serde_json::to_vec(&(
			"lk-release-v1",
			&self.app_id,
			&self.target,
			&self.platform,
			&self.distribution,
			&candidate.commit,
			&candidate.version,
			candidate.build,
		))?))
	}

	// The receipt pins the approved request before inserting its own digest.
	fn approval_digest(&self) -> Result<String> {
		let mut value = serde_json::to_value(self)?;
		value["candidate"]
			.as_object_mut()
			.context("missing candidate")?
			.remove("evidence");
		Ok(hash_bytes(&serde_json::to_vec(&value)?))
	}
}

fn version(build: &Revision) -> Result<Version> {
	let version = Version::parse(&build.version)?;
	ensure!(
		version.pre.is_empty() && version.build.is_empty() && build.build > 0,
		"expected a stable version and a positive build number"
	);
	Ok(version)
}

fn plan(root: &Path, dir: &Path, request: Request) -> Result<Plan> {
	ensure!(
		[
			&request.app_id,
			&request.target,
			&request.platform,
			&request.distribution
		]
		.iter()
		.all(|value| !value.trim().is_empty()),
		"expected an app, target, platform and distribution"
	);
	let candidate = Snapshot::load(root, &request, &request.candidate)?;
	let next = version(&request.candidate)?;
	let guest = evidence::load(dir, &request, &request.candidate, &candidate)?;
	let mut ota = None;
	let mut reasons = Vec::new();

	if !native_distribution_allowed(&request.platform, &request.distribution) {
		reasons.push("distribution_review");
	}

	let mut reject = false;

	if let Some(shipped) = &request.shipped {
		let base = Snapshot::load(root, &request, shipped)?;
		let installed = version(shipped)?;
		let host = evidence::load(dir, &request, shipped, &base)?;
		let previous = request
			.previous
			.as_ref()
			.map(|revision| {
				let prior = version(revision)?;
				ensure!(
					prior.major == installed.major
						&& prior > installed
						&& revision.build > shipped.build,
					"previous guest must follow its shipped native build on the same major"
				);
				let snapshot = Snapshot::load(root, &request, revision)?;
				let prior = evidence::load(dir, &request, revision, &snapshot)?;
				if !evidence::same_lineage(host.as_ref(), prior.as_ref(), shipped) {
					reasons.push("unverified_previous");
				}

				Ok::<_, anyhow::Error>(snapshot)
			})
			.transpose()?;
		let changes = history::compare(root, &base, previous.as_ref(), &candidate)?;
		let last = request.previous.as_ref().unwrap_or(shipped);
		let prior = version(last)?;
		let major = next.major > installed.major;

		let matches_intent = match request.intent {
			Intent::Bootstrap => false,
			Intent::Major | Intent::Breaking => major,
			Intent::Minor => next.major == prior.major && next.minor > prior.minor,
			Intent::Patch => next.major == prior.major && next.minor == prior.minor,
		};

		if !matches_intent || next <= prior || request.candidate.build <= last.build {
			reasons.push("version_or_intent_mismatch");
			reject = true;
		}

		if major {
			reasons.push("major_release");
		}

		if changes.native {
			reasons.push("native_change");
		}

		let incompatible = evidence::compare(host.as_ref(), guest.as_ref(), &mut reasons);

		if !major && (changes.native || incompatible) {
			reasons.push("major_required");
			reject = true;
		}

		if changes.unknown {
			reasons.push("unknown_change");
		}

		if !changes.guest {
			reasons.push("no_guest_change");
		}

		if !base.enabled || !candidate.enabled {
			reasons.push("codepush_disabled");
		}

		if reasons.is_empty() {
			ota = evidence::ota_inputs(host, guest, &request)?;

			if ota.is_none() {
				reasons.push("unverified_native_track");
			}
		}
	} else {
		ensure!(
			request.previous.is_none(),
			"a previous guest requires a shipped build"
		);
		reasons.push("bootstrap");

		if request.intent != Intent::Bootstrap {
			reasons.push("version_or_intent_mismatch");
			reject = true;
		}
	}
	let route = if reject {
		Route::Reject
	} else if reasons.is_empty() {
		reasons.push("verified_guest_change");
		Route::Ota
	} else {
		Route::Store
	};

	Ok(Plan {
		release_id: request.release_id(&request.candidate)?,
		route,
		reasons,
		ota,
		request,
	})
}
