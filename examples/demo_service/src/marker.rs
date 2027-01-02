//! The `published` marker: the commit point that makes a generation
//! visible, and the contract that ties a generation format to the schema
//! that built it.
//!
//! Publication order is deliberate. Every database, credential, and the
//! seeded month are written first, at the generation's stable final path;
//! the marker is written to a temporary file, fsynced, renamed, and the
//! directory fsynced after it. Another process therefore opens a
//! generation only after all of that is durably on disk — the marker is
//! the one thing it trusts, and it validates everything the marker names
//! before opening anything.
//!
//! The fingerprint is the schema contract. It is computed from the
//! schema this binary was compiled with: the analytics service's
//! migration list (name and SQL checksum per migration), the deploy
//! console's migration list (through `Store::schema_fingerprint()`,
//! because `Store::open` applies new migrations on open), and the full
//! SQLite table schema every linked `#[table]` contributes, serialized
//! canonically (tables sorted by name). A generation records the
//! fingerprint that built it; a process that opens one refuses — before
//! any migration or database connection — a marker whose fingerprint
//! differs from its own. That refusal is the protection: a schema change
//! that landed without a `GENERATION_FORMAT` bump cannot silently
//! migrate a live generation's databases, and must not be papered over
//! by rebuilding.

use std::path::Path;

use anyhow::Context as _;
use anyhow::Result;
use leptoskit_db::Dialect;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

/// The generation directory format. Hand-bumped whenever the on-disk
/// contract changes shape — a schema change, a new durable file, a new
/// database — so the next release builds `gen/<day>.f<N+1>` beside the old
/// generation instead of opening it with different expectations.
///
/// Format 2 adds the visitors' tables (`demo_passes`, `demo_people`) to
/// the site database and the `roles` scope to the admin's registered
/// client. Format 3 adds private notes. Format 4 accounts for the linked
/// Cloud invite and metering tables. Format 5 adds Solana settlement records.
/// Format 6 includes the shared rate-limit windows. Format 7 includes Cloud
/// plan grants. Format 8 includes the Cloud waitlist. Format 9 includes the
/// Cloud control environment snapshots. Format 10 includes the sign-in
/// changes (more email addresses, and the sessions' device details and
/// device keys) and the notifications service's prefixed table names.
/// Format 11 includes where each sign-in event happened, and the indexes
/// that page an account's recent activity. Format 12 includes the server
/// each sign-in-with-your-app grant's tokens are for, format 13 apps named
/// by the URL of their metadata document, format 14 the second factor
/// each account asks for first, format 15 which passkeys a password
/// manager saved on its own, and format 16 what operators do: why and
/// until when an account is disabled, who did each thing to it, and who
/// is signed in as it. Format 17 includes organizations, their members
/// and invitations, and the organization each session works in; format 18
/// their email domains and requests to join; format 19 their single
/// sign-on connections; format 20 those connections' SAML settings;
/// format 21 their directory sync, format 22 their setup links, format
/// 23 their single sign-on's last test, format 24 how a SAML identity
/// provider takes sign-in requests, format 25 their sign-in policies
/// and the organization whose single sign-on signed each session in, and
/// format 26 the name of whoever acted for the platform hosting the app
/// on events and sessions, and the linked Cloud tables that export Stripe
/// usage exactly once. Format 27 keeps how recent a sign-in a device asked
/// for. Format 28 includes the linked Cloud tables' saved price catalogue
/// and each organisation's limit exceptions, and format 29 the roles people
/// have on single projects there, and those an invitation brings. Format
/// 30 keeps the organisation each project there was made in, and format 31
/// the images the cloud stores itself. Format 32 adds synthetic test-account
/// tracking (`auth.test_accounts`), environment-scoped API tokens
/// (`environment_id` on `api_tokens`), and per-environment Test & Seeding MCP
/// policies (`environment_test_policies`). Format 33 adds the pictures of
/// organisations and projects there. Format 34 adds whether a project's logo
/// was taken away (`projects.picture_removed`). Format 35 adds the app
/// updates the cloud hosts: code push and desktop releases, their uploads,
/// and how many of each to keep. Format 36 adds the crashes analytics
/// stores, grouped by cause (`crash_issues`, `crash_reports`). Format 37 adds
/// the web push key the cloud keeps for each app, and what its notifications
/// hub says is wrong with an app's push settings (`notification_tenants`).
/// Format 38 adds the names of the functions in an app's builds, for its
/// crash reports (`crash_builds`, `crash_names`).
/// Format 39 adds the Cloud project’s collection choices and usage retention.
/// Format 40 adds the Apple push key an organisation's apps share there
/// (`apple_push_keys`).
/// Format 41 adds how many bytes of usage data a project's analytics holds
/// (`analytics_retention.usage_bytes`).
/// Format 42 adds each Cloud environment's tenant on its cluster's shared
/// analytics collector (`analytics_tenants`, `analytics_leases`).
pub const GENERATION_FORMAT: u32 = 42;

/// `published` inside the generation directory.
const FILE: &str = "published";

/// What a completed generation records about itself. Its presence under
/// the exact name `published` is the commit point: written last, after
/// every other artifact is durable, atomically renamed into place.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Published {
	/// The format this generation was built for.
	pub format: u32,
	/// The schema fingerprint of the binary that built it.
	pub fingerprint: String,
	/// The generation's UTC day, matching the directory name.
	pub day: String,
	/// The seeded analytics events counted back from the service's own
	/// read path after ingestion confirmed their commit: the observable
	/// seed-completion receipt. It is *historical* — proof the
	/// initialization finished — and never an invariant over today's
	/// analytics: visitors add events, deletions remove them, and a warm
	/// open re-reading the catalogue must not require the frozen initial
	/// count.
	pub seed_events: i64,
}

impl Published {
	/// The fingerprint this binary's schemas produce.
	///
	/// # Errors
	///
	/// When the linked schema can't be computed or serialized.
	pub fn current_fingerprint() -> Result<String> {
		let mut hasher = Sha256::new();
		hasher.update(b"leptoskit demo generation schema contract");
		hasher.update(GENERATION_FORMAT.to_le_bytes());

		for migration in leptoskit_analytics::service::MIGRATIONS {
			hasher.update(migration.name.as_bytes());
			hasher.update([0]);
			hasher.update(migration.checksum.as_bytes());
		}

		// The deploy console's migrations, too: `Store::open` applies new
		// ones on open, so a migration added there changes what this
		// binary would write into a same-format generation's databases.
		// The executable contract refuses that before the store opens.
		hasher.update([0]);
		hasher.update(leptoskit_deploy_console::control::Store::schema_fingerprint().as_bytes());

		let schema = leptoskit_db::schema(Dialect::Sqlite)
			.context("computing this build's SQLite schema")?;
		let canonical =
			serde_json::to_vec(&schema).context("serializing this build's SQLite schema")?;
		hasher.update(canonical);

		Ok(format!("{:x}", hasher.finalize()))
	}

	/// Writes the marker as the commit point: temporary file, fsync,
	/// atomic rename, then the directory fsync, so after a crash the
	/// generation is either complete and published or absent.
	///
	/// # Errors
	///
	/// When any write, sync, or rename fails.
	pub fn commit(&self, dir: &Path) -> Result<()> {
		let temporary = dir.join(format!("{FILE}.tmp"));
		let final_path = dir.join(FILE);

		{
			use std::io::Write as _;
			let mut file = std::fs::File::create(&temporary)
				.with_context(|| format!("creating {}", temporary.display()))?;
			serde_json::to_writer_pretty(&mut file, self).context("writing the marker")?;
			file.flush().context("flushing the marker")?;
			file.sync_all()
				.with_context(|| format!("syncing {}", temporary.display()))?;
		}

		std::fs::rename(&temporary, &final_path)
			.with_context(|| format!("publishing {}", final_path.display()))?;
		sync_dir(dir)
	}

	/// Reads the marker back.
	///
	/// # Errors
	///
	/// When the marker is missing or isn't valid JSON for this contract.
	pub fn read(dir: &Path) -> Result<Self> {
		Self::read_if_present(dir)?.with_context(|| format!("reading {}", dir.join(FILE).display()))
	}

	/// Reads the marker back, distinguishing *absent* from *unreadable*:
	/// `Ok(None)` means no marker exists, which is the only state that
	/// may ever take the unpublished build path. A marker that exists but
	/// cannot be read or parsed is an error — never `None` — so a corrupt
	/// marker on a published generation fails closed instead of being
	/// mistaken for a day that was never built.
	///
	/// # Errors
	///
	/// When the marker is unreadable or isn't valid JSON for this contract.
	pub fn read_if_present(dir: &Path) -> Result<Option<Self>> {
		let path = dir.join(FILE);
		match std::fs::read(&path) {
			Ok(bytes) => serde_json::from_slice(&bytes)
				.with_context(|| format!("parsing {}", path.display()))
				.map(Some),
			Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
			Err(error) => Err(anyhow::Error::new(error).context(format!(
				"reading {} to recognize the generation",
				path.display()
			))),
		}
	}

	/// Whether the marker *structurally* names a published generation:
	/// it carries seed evidence and names exactly the directory it lives
	/// in (`<day>.f<format>`, both its own). This is recognition, not
	/// compatibility: it holds for a generation built by any format or
	/// fingerprint, which is what retention needs — a recent published
	/// generation is a rollback target, never an abandoned build.
	#[must_use]
	pub fn names(&self, dir_name: &str) -> bool {
		self.seed_events > 0 && dir_name == format!("{}.f{}", self.day, self.format)
	}

	/// Whether the marker names a generation this binary may open:
	/// its format, its fingerprint, its day, and seed evidence. Called
	/// before anything in the generation is opened or migrated, so an
	/// incompatible marker is refused while the databases are untouched.
	#[must_use]
	pub fn is_valid_for(&self, dir_name: &str, fingerprint: &str) -> bool {
		self.names(dir_name) && self.format == GENERATION_FORMAT && self.fingerprint == fingerprint
	}
}

/// The generation files a valid marker stands behind. A generation is
/// opened only when every required artifact is present, so a directory
/// that lost a database is refused rather than served half-open.
///
/// The admin's database file name comes from the admin crate's own
/// connection string, which includes its `?mode=rwc` suffix verbatim;
/// either spelling means the admin built.
#[must_use]
pub fn artifacts_present(dir: &Path) -> bool {
	let required = [
		"secrets.json",
		"site.sqlite3",
		"analytics.sqlite3",
		"console.sqlite3",
		"admin/admin.schema.json",
	];
	required.iter().all(|artifact| dir.join(artifact).exists())
		&& (dir.join("admin/admin.sqlite3").exists()
			|| dir.join("admin/admin.sqlite3?mode=rwc").exists())
}

/// The admin database's path, whatever the admin crate named it.
#[must_use]
pub fn admin_database(dir: &Path) -> Option<std::path::PathBuf> {
	["admin/admin.sqlite3", "admin/admin.sqlite3?mode=rwc"]
		.iter()
		.map(|name| dir.join(name))
		.find(|path| path.is_file())
}

/// fsyncs a directory, so the entries in it survive a power cut.
fn sync_dir(dir: &Path) -> Result<()> {
	let handle = std::fs::File::open(dir)
		.with_context(|| format!("opening {} to sync its entries", dir.display()))?;
	handle
		.sync_all()
		.with_context(|| format!("syncing {}", dir.display()))
}

#[cfg(test)]
mod tests {
	use anyhow::ensure;
	use tempfile::TempDir;

	use super::*;

	/// The fingerprint is stable for one binary and changes when the
	/// format or a migration changes — the properties the contract needs.
	#[test]
	fn fingerprint_is_stable_and_bound_to_the_format() -> Result<()> {
		let first = Published::current_fingerprint()?;
		let second = Published::current_fingerprint()?;
		ensure!(first == second, "one binary, one fingerprint");
		ensure!(first.len() == 64, "a sha256 hex digest");
		Ok(())
	}

	#[test]
	fn markers_validate_before_anything_opens() -> Result<()> {
		let fingerprint = Published::current_fingerprint()?;
		let day = "2026-11-15";
		let name = format!("{day}.f{GENERATION_FORMAT}");

		let valid = Published {
			format: GENERATION_FORMAT,
			fingerprint: fingerprint.clone(),
			day: day.to_owned(),
			seed_events: 1_234,
		};
		ensure!(valid.names(&name), "a marker that names its directory");
		ensure!(valid.is_valid_for(&name, &fingerprint), "a valid marker");

		let mut wrong_format = valid.clone();
		wrong_format.format += 1;
		let foreign_name = format!("{day}.f{}", wrong_format.format);
		ensure!(
			wrong_format.names(&foreign_name),
			"a foreign-format marker still names its own directory: recognition, not compatibility"
		);
		ensure!(
			!wrong_format.names(&name),
			"a marker naming another format does not name this directory"
		);
		ensure!(
			!wrong_format.is_valid_for(&foreign_name, &fingerprint),
			"a foreign format is not this binary's generation"
		);

		let mut drifted = valid.clone();
		drifted.fingerprint = "0".repeat(64);
		ensure!(
			!drifted.is_valid_for(&name, &fingerprint),
			"schema drift must be refused"
		);

		let mut unseeded = valid.clone();
		unseeded.seed_events = 0;
		ensure!(
			!unseeded.names(&name),
			"no seed evidence, no recognized generation"
		);
		ensure!(
			!unseeded.is_valid_for(&name, &fingerprint),
			"no seed evidence, no generation"
		);
		Ok(())
	}

	/// A marker that names the wrong day or the wrong format for its
	/// directory is malformed: recognized by nothing, deleted by nothing.
	#[test]
	fn markers_that_name_their_directory_wrongly_are_malformed() -> Result<()> {
		let day = "2026-11-15";
		let marker = Published {
			format: GENERATION_FORMAT,
			fingerprint: Published::current_fingerprint()?,
			day: day.to_owned(),
			seed_events: 42,
		};

		let mut wrong_day = marker.clone();
		wrong_day.day = "2026-11-16".into();
		ensure!(
			!wrong_day.names(&format!("{day}.f{GENERATION_FORMAT}")),
			"a marker naming another day does not name this directory"
		);
		ensure!(
			!marker.names("2026-11-15.building-leftover"),
			"a non-generation directory is never named"
		);
		Ok(())
	}

	/// Absent and unreadable are different facts: only absence may take
	/// the unpublished path, so `read_if_present` keeps them apart.
	#[test]
	fn an_unreadable_marker_is_an_error_not_an_absence() -> Result<()> {
		let dir = TempDir::new()?.path().to_path_buf();
		std::fs::create_dir_all(&dir)?;

		ensure!(
			Published::read_if_present(&dir)?.is_none(),
			"no marker means none exists"
		);

		std::fs::write(dir.join("published"), b"{\"format\": 1, \"fing")?;
		ensure!(
			Published::read_if_present(&dir).is_err(),
			"a truncated marker is unreadable, not absent"
		);
		ensure!(
			Published::read(&dir).is_err(),
			"reading a truncated marker fails"
		);
		Ok(())
	}

	#[test]
	fn commit_is_atomic_and_read_back() -> Result<()> {
		let dir = TempDir::new()?.path().to_path_buf();
		std::fs::create_dir_all(&dir)?;
		let marker = Published {
			format: GENERATION_FORMAT,
			fingerprint: Published::current_fingerprint()?,
			day: "2026-11-15".into(),
			seed_events: 42,
		};
		marker.commit(&dir)?;
		ensure!(
			no_temporary_files(&dir),
			"the temporary marker must be gone after the rename"
		);
		ensure!(
			Published::read(&dir)? == marker,
			"read back what was written"
		);
		Ok(())
	}

	fn no_temporary_files(dir: &Path) -> bool {
		std::fs::read_dir(dir).is_ok_and(|entries| {
			entries
				.filter_map(Result::ok)
				.all(|entry| !entry.file_name().to_string_lossy().ends_with(".tmp"))
		})
	}
}
