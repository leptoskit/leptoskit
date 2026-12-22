//! Managed publishing is a Play Console setting. The owner confirms it for
//! this artifact before we send a completed production update for review.

mod journal;

use std::collections::HashSet;
use std::path::Path;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use serde::Deserialize;
use serde::Serialize;

use self::journal::Journal;
use super::Args;
use super::Inventory;
use super::play;

const TRACK: &str = "production";

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
enum Observation {
	InReview,
	ApprovedNotPublished,
	Published,
}

impl Observation {
	fn label(self) -> &'static str {
		match self {
			Self::InReview => "IN_REVIEW",
			Self::ApprovedNotPublished => "APPROVED_NOT_PUBLISHED",
			Self::Published => "PUBLISHED",
		}
	}
}

impl Args {
	pub(super) fn submit_review(
		&self,
		client: &play::Play<'_>,
		root: &Path,
		bytes: Vec<u8>,
	) -> Result<&'static str> {
		let directory = self
			.state_dir
			.clone()
			.unwrap_or_else(|| root.join(".leptoskit/publish/play-artifact"));
		let journal = Journal::open(&directory, self)?;

		if self.resume {
			// Only an acknowledged upload and track update qualify. Neither a
			// lost commit response nor a stale lifecycle read warrants a replay.
			let edit = journal.require_commit_attempt(self)?;

			return self
				.confirm_review(client, &journal, &edit)
				.map(Observation::label);
		}

		journal.require_new()?;
		let lifecycle = self.production(client)?;
		journal.opening(self)?;
		let edit = client
			.edit()?
			.context("managed review needs an existing published Play app")?;
		let checked = (|| {
			let (tracks, bundles) = edit.inventory()?;
			let inventory = self.inventory(TRACK, tracks, bundles)?;
			lifecycle.check_track(&inventory, self.build_number)
		})();

		match checked {
			Err(error) => {
				edit.discard();
				return Err(error);
			}
			Ok(Some(status)) => {
				let recorded = journal.record(self, edit.id(), status);
				edit.discard();
				recorded?;
				return Ok(status.label());
			}
			Ok(None) => {}
		}

		// Once this record exists, never repeat a write automatically. Even
		// an upload timeout may mean Play accepted the version code.
		journal.prepare(self, edit.id())?;
		let release = play::release(
			&self.marketing_version,
			self.build_number,
			play::Rollout::Everyone,
			None,
		);
		self.upload_release(&edit, TRACK, &release, bytes).context(
			"production edit incomplete. Inspect Play Console before any further action",
		)?;
		journal.confirming(self, edit.id())?;
		edit.commit_guarded()
			.context("production commit unconfirmed. Use --resume only, never repeat the upload")?;
		let status = self.confirm_review(client, &journal, edit.id())?;
		ensure!(
			status != Observation::Published,
			"Play reported PUBLISHED immediately after submission. Public rollout was not requested. Check Managed publishing and the production track in Play Console now"
		);
		Ok(status.label())
	}

	fn confirm_review(
		&self,
		client: &play::Play<'_>,
		journal: &Journal,
		edit: &str,
	) -> Result<Observation> {
		let status = self.production(client)?.matched.context(
			"exact production release is not visible. Check Play Console and use --resume",
		)?;
		journal.record(self, edit, status)?;
		Ok(status)
	}

	fn production(&self, client: &play::Play<'_>) -> Result<Lifecycle> {
		let mut result = Lifecycle::default();
		let mut tokens = HashSet::new();
		let mut next = String::new();

		loop {
			let response =
				client.production_releases((!next.is_empty()).then_some(next.as_str()))?;
			let page: Page = serde_json::from_value(response)
				.context("missing or invalid Play production release list")?;
			// Play documents a maximum of 20, currently without a pagination
			// contract. Follow explicit continuations, never infer an offset.
			ensure!(
				page.releases.len() < 20
					|| (page.releases.len() == 20 && !page.next_page_token.is_empty()),
				"possibly truncated Play release list"
			);

			for release in &page.releases {
				result.observe(release, self)?;
			}

			next = page.next_page_token;

			if next.is_empty() {
				break;
			}

			ensure!(
				tokens.len() < 100 && tokens.insert(next.clone()),
				"invalid Play release pagination"
			);
		}

		ensure!(
			result.published.is_some() || result.matched.is_some(),
			"managed review requires an already published production app. For a first publication, set up Closed testing manually in Play Console"
		);
		Ok(result)
	}
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page {
	releases: Vec<Summary>,
	#[serde(default)]
	next_page_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Summary {
	track: String,
	release_name: Option<String>,
	active_artifacts: Vec<Artifact>,
	release_lifecycle_state: String,
}

#[derive(Deserialize)]
struct Artifact {
	#[serde(rename = "versionCode")]
	version_code: u64,
}

#[derive(Default)]
struct Lifecycle {
	published: Option<u64>,
	matched: Option<Observation>,
}

impl Lifecycle {
	fn observe(&mut self, release: &Summary, args: &Args) -> Result<()> {
		ensure!(release.track == TRACK, "unexpected Play release track");
		let [artifact] = release.active_artifacts.as_slice() else {
			anyhow::bail!("ambiguous production release artifacts");
		};
		let code = artifact.version_code;
		ensure!(
			code > 0 && code <= args.build_number,
			"unexpected production versionCode {code}"
		);

		let state = match release.release_lifecycle_state.as_str() {
			"RELEASE_LIFECYCLE_STATE_PUBLISHED" => {
				ensure!(
					self.published.replace(code).is_none(),
					"multiple published releases or a partial rollout"
				);
				Observation::Published
			}
			"RELEASE_LIFECYCLE_STATE_IN_REVIEW" => Observation::InReview,
			"RELEASE_LIFECYCLE_STATE_APPROVED_NOT_PUBLISHED" => Observation::ApprovedNotPublished,
			other => {
				anyhow::bail!("production review not established ({other}). Check Play Console")
			}
		};

		if code == args.build_number {
			ensure!(
				release.release_name.as_deref() == Some(&args.marketing_version)
					&& self.matched.replace(state).is_none(),
				"ambiguous production release or release name mismatch"
			);
		} else {
			ensure!(
				state == Observation::Published,
				"another production release is pending"
			);
		}

		Ok(())
	}

	// PUBLISHED also covers halted and partially rolled out releases. Require
	// the edit snapshot to show one fully completed release before replacing it.
	fn check_track(&self, inventory: &Inventory, code: u64) -> Result<Option<Observation>> {
		let [active] = inventory.releases.as_slice() else {
			anyhow::bail!("managed review requires one active production release");
		};
		ensure!(
			active["status"] == "completed"
				&& active.get("userFraction").is_none()
				&& active.get("countryTargeting").is_none(),
			"refusing to modify a rollout, draft or targeted production release"
		);
		let codes = active["versionCodes"]
			.as_array()
			.context("missing production versionCodes")?;
		ensure!(codes.len() == 1, "ambiguous production versionCodes");
		let active_code = codes[0]
			.as_str()
			.context("invalid production versionCode")?
			.parse::<u64>()?;
		ensure!(
			inventory.found == self.matched.is_some(),
			"Play bundle and production lifecycle disagree"
		);
		ensure!(
			Some(active_code) == self.published || (inventory.found && active_code == code),
			"production track and published release disagree"
		);

		Ok(self.matched)
	}
}
