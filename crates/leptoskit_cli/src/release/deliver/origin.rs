//! The SDK initially writes an ungoverned index. Ingest in a private sibling
//! store and let `set_rollout` authenticate the old index and replace it there.
//! Only the governed index enters the origin, after its immutable files.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context;
use anyhow::Result;
use anyhow::ensure;
use leptoskit_codepush::ObjectKey;
use leptoskit_codepush::ReleaseRecord;
use leptoskit_codepush::ReleaseSigningKey;
use leptoskit_codepush::ReleaseStore;
use leptoskit_codepush::hash_bytes;
use leptoskit_codepush::installed::entry_module;
use leptoskit_codepush::layout::INDEX_FILE;
use leptoskit_codepush::layout::release_name;
use leptoskit_codepush::rollout::Rollout;
use leptoskit_codepush::rollout::Track;
use serde::Deserialize;
use serde::Serialize;

use super::now;
use crate::release::Plan;
use crate::release::Revision;
use crate::release::version;

pub(super) struct Origin<'a> {
	store: ReleaseStore,
	track: Track<'a>,
	channel: PathBuf,
	journal: PathBuf,
	_store_lock: fs::File,
	_channel_lock: fs::File,
}

// One durable claim per release ID, including across different native
// baselines. Moving the index out of the journal commits the transaction.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Decision {
	approval: String,
	shipped: String,
	candidate: String,
	previous: Option<String>,
	previous_index: Option<String>,
	bundle: String,
	container: String,
	index: String,
}

impl Decision {
	fn read(dir: &Path) -> Result<Self> {
		Ok(serde_json::from_slice(&fs::read(
			dir.join("decision.json"),
		)?)?)
	}

	fn verify(&self, record: &ReleaseRecord) -> Result<()> {
		ensure!(
			self.bundle == record.manifest.bundle_hash()
				&& self.container == hash_bytes(&record.container),
			"stored release differs from delivery decision"
		);
		Ok(())
	}
}

fn lock(path: &Path) -> Result<fs::File> {
	let file = fs::OpenOptions::new()
		.create(true)
		.truncate(false)
		.read(true)
		.write(true)
		.open(path)?;
	file.lock()?;
	Ok(file)
}

fn sync(dir: &Path) -> Result<()> {
	if cfg!(unix) {
		fs::File::open(dir)?.sync_all()?;
	}

	Ok(())
}

fn pin(revision: &Revision) -> Result<&str> {
	Ok(&revision
		.evidence
		.as_ref()
		.context("missing strict receipt pin")?
		.sha256)
}

impl<'a> Origin<'a> {
	pub(super) fn open(path: &Path, track: Track<'a>) -> Result<Self> {
		fs::create_dir_all(path)?;
		let store = ReleaseStore::open(path.canonicalize()?)?;
		let journal = store.root().join(".deliver");
		fs::create_dir_all(&journal)?;
		let store_lock = lock(&journal.join("delivery.lock"))?;
		let index = store
			.root()
			.join(ObjectKey::index(track.app, track.channel).as_str());
		let channel = index.parent().context("missing channel")?.to_owned();
		fs::create_dir_all(&channel)?;

		// Share ReleaseStore's stable lock with ordinary SDK publishers.
		let channel_lock = lock(&channel.join("index.lock"))?;
		Ok(Self {
			store,
			track,
			channel,
			journal,
			_store_lock: store_lock,
			_channel_lock: channel_lock,
		})
	}

	fn history(
		&self,
		plan: &Plan,
		shipped: &str,
	) -> Result<(Option<ReleaseRecord>, Option<ReleaseRecord>)> {
		let Track { app, channel, keys } = self.track;
		let request = &plan.request;
		let candidate = &request.candidate;
		let mut records = self.store.list(app, channel)?.into_iter().peekable();
		let next = version(candidate)?;
		let existing =
			records.next_if(|r| r.manifest.version == next && r.manifest.build == candidate.build);
		let previous = records.next();

		for record in existing.iter().chain(previous.iter()) {
			let manifest = &record.manifest;
			ensure!(
				manifest.app == app && manifest.channel == channel,
				"wrong stored track"
			);
			keys.verify(manifest, record.signature.as_ref())?;
		}

		// On retry the previous guest is the *second* record, never the
		// candidate itself. Its commit is part of its persisted release ID.
		match (&request.previous, &previous) {
			(Some(prior), Some(record)) => {
				let saved = Decision::read(&self.journal.join(request.release_id(prior)?))?;
				saved.verify(record)?;
				ensure!(
					record.manifest.version == version(prior)?
						&& record.manifest.build == prior.build
						&& saved.shipped == shipped
						&& pin(prior)? == saved.candidate,
					"previous guest does not match the approved lineage"
				);
			}
			(None, None) => {}
			_ => anyhow::bail!("previous guest does not match the local store"),
		}

		Ok((existing, previous))
	}

	fn stage(
		&self,
		candidate: &Revision,
		previous: Option<&ReleaseRecord>,
		signer: &ReleaseSigningKey,
		rollout: &Rollout,
		guest: &Path,
	) -> Result<(tempfile::TempDir, ReleaseRecord)> {
		let Track { app, channel, .. } = self.track;
		let next = version(candidate)?;
		let index_key = ObjectKey::index(app, channel);
		let index = self.store.index(app, channel)?;
		ensure!(
			match (&index, previous) {
				(Some(index), Some(prior)) =>
					index.format_version == 2
						&& index.manifest == prior.manifest
						&& index.signature == prior.signature,
				(None, None) => true,
				_ => false,
			},
			"expected a governed index for the previous release"
		);

		let scratch =
			tempfile::tempdir_in(self.store.root().parent().context("store needs a parent")?)?;
		let stage = ReleaseStore::open(scratch.path())?;
		let staged_index = stage.root().join(index_key.as_str());

		if let Some(prior) = previous {
			stage.import_release(
				&prior.container,
				prior
					.signature
					.as_ref()
					.context("unsigned previous release")?,
			)?;
			fs::copy(self.channel.join(INDEX_FILE), &staged_index)?;
		}

		let ingested =
			stage.ingest_directory(signer, app, channel, &next, candidate.build, guest, false)?;
		entry_module(&ingested.record.container)?;
		let manifest = stage.set_rollout(self.track, signer, rollout.clone(), now()?)?;
		ensure!(
			manifest == ingested.record.manifest,
			"unexpected staged release"
		);
		Ok((scratch, ingested.record))
	}

	pub(super) fn publish(
		&self,
		plan: &Plan,
		request_pin: &str,
		signer: &ReleaseSigningKey,
		rollout: &Rollout,
		guest: &Path,
	) -> Result<String> {
		let Track { app, channel, keys } = self.track;
		let request = &plan.request;
		let candidate = &request.candidate;
		let shipped = pin(request
			.shipped
			.as_ref()
			.context("missing shipped revision")?)?;
		let approval = hash_bytes(&serde_json::to_vec(&(
			request_pin,
			app,
			channel,
			signer.public_key().to_hex(),
			rollout,
		))?);
		let claim = self.journal.join(&plan.release_id);
		let (existing, previous) = self.history(plan, shipped)?;
		let next = version(candidate)?;
		let previous_hash = previous.as_ref().map(|r| r.manifest.bundle_hash());
		let index_key = ObjectKey::index(app, channel);
		let current_hash = self
			.store
			.read_object(&index_key)?
			.as_deref()
			.map(hash_bytes);
		let destination = self.channel.join(release_name(&next, candidate.build));

		if !claim.try_exists()? {
			ensure!(
				existing.is_none() && !destination.try_exists()?,
				"unrecognized release already exists"
			);
			let (scratch, record) =
				self.stage(candidate, previous.as_ref(), signer, rollout, guest)?;
			let staged_index = scratch.path().join(index_key.as_str());
			let decision = Decision {
				approval: approval.clone(),
				shipped: shipped.into(),
				candidate: pin(candidate)?.into(),
				previous: previous_hash.clone(),
				previous_index: current_hash.clone(),
				bundle: record.manifest.bundle_hash(),
				container: hash_bytes(&record.container),
				index: hash_bytes(&fs::read(&staged_index)?),
			};
			let transaction = tempfile::tempdir_in(&self.journal)?;
			let dir = transaction.path();
			let mut file = fs::File::create_new(dir.join("decision.json"))?;

			file.write_all(&serde_json::to_vec(&decision)?)?;
			file.sync_all()?;
			// Windows can reject the directory rename while a child file is open.
			drop(file);

			fs::rename(
				staged_index.with_file_name(release_name(&next, candidate.build)),
				dir.join("release"),
			)
			.context("move staged release into delivery journal")?;
			fs::rename(staged_index, dir.join(INDEX_FILE))
				.context("move signed index into delivery journal")?;
			sync(dir)?;
			fs::rename(dir, &claim).context("commit delivery journal directory")?;
			sync(&self.journal)?;
		}

		let saved = Decision::read(&claim)?;
		ensure!(
			saved.approval == approval
				&& saved.previous == previous_hash
				&& saved.shipped == shipped
				&& saved.candidate == pin(candidate)?,
			"conflicting delivery decision"
		);

		if let Some(record) = &existing {
			saved.verify(record)?;
		}

		let pending = claim.join(INDEX_FILE);

		if !pending.try_exists()? {
			ensure!(
				existing.is_some() && current_hash.as_ref() == Some(&saved.index),
				"delivery superseded or damaged"
			);

			return Ok(saved.bundle);
		}

		ensure!(
			current_hash == saved.previous_index && hash_bytes(&fs::read(&pending)?) == saved.index,
			"index changed during delivery"
		);
		ensure!(now()? < rollout.expires_unix, "expired rollout approval");

		if existing.is_none() {
			ensure!(!destination.try_exists()?, "conflicting release directory");
			fs::rename(claim.join("release"), &destination)
				.context("publish immutable release directory")?;
			sync(&self.channel)?;
		}

		let record = self
			.store
			.latest(app, channel)?
			.context("missing staged release")?;
		saved.verify(&record)?;
		keys.verify(&record.manifest, record.signature.as_ref())?;
		fs::rename(pending, self.channel.join(INDEX_FILE))
			.context("publish signed channel index")?;
		sync(&self.channel)?;
		sync(&claim)?;
		Ok(saved.bundle)
	}
}
