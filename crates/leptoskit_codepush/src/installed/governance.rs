//! The selector commits a digest of the separately bounded policy record.
//! Write the replacement first. After a crash only the file named by the
//! selector's digest is usable, including between commit and rename.

use std::fs;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use serde::Deserialize;
use serde::Serialize;

use super::Candidate;
use super::InstalledBundles;
use super::activation;
use super::read_bounded;
use crate::BundleManifest;
use crate::CodePushClient;
use crate::CodePushError;
use crate::Transport;
use crate::UpdateOffer;
use crate::durable::sync_directory;
use crate::durable::write_atomically;
use crate::hash_bytes;
use crate::layout::ObjectKind;
use crate::rollout::Action;
use crate::rollout::Connectivity;
use crate::rollout::Decision;
use crate::rollout::Host;
use crate::rollout::Purpose;
use crate::rollout::ReleaseVersion;
use crate::rollout::RolloutState;
use crate::rollout::Track;
use crate::rollout::Work;

const RECORD: &str = "rollout.json";
const NEXT: &str = "rollout.next";
// The index plus local bookkeeping. Transport URLs are never used offline.
const LIMIT: u64 = ObjectKind::Index.max_bytes() + 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
	channel: String,
	installation: [u8; 16],
	state: RolloutState,
	offer: Option<UpdateOffer>,
}

fn now() -> Result<u64, CodePushError> {
	Ok(SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_err(|e| activation(e.to_string()))?
		.as_secs())
}

impl InstalledBundles {
	pub(super) fn open_rollout(
		&mut self,
		fresh: bool,
		new_build: bool,
	) -> Result<(), CodePushError> {
		// A rebuilt embedded container alone cannot reset a track's history.
		if new_build && self.state.rollout_hash.is_some() {
			match self.read_record() {
				Ok(record) if record.channel != self.config.channel => {
					return self.save_record(&Record {
						channel: self.config.channel.clone(),
						installation: record.installation,
						state: RolloutState::default(),
						offer: None,
					});
				}

				Err(error) => {
					self.recovery = Some(format!("rollout unavailable: {error}"));
					return Ok(());
				}
				Ok(_) => {}
			}
		}

		if (fresh || (new_build && self.state.rollout_hash.is_none()))
			&& !self.directory.join(RECORD).try_exists()?
			&& !self.directory.join(NEXT).try_exists()?
			&& (new_build
				|| fs::read_dir(self.directory.join("releases"))?
					.next()
					.is_none())
		{
			#[cfg(not(target_arch = "wasm32"))]
			{
				let mut installation = [0; 16];
				getrandom::fill(&mut installation).map_err(|e| activation(e.to_string()))?;
				return self.save_record(&Record {
					channel: self.config.channel.clone(),
					installation,
					state: RolloutState::default(),
					offer: None,
				});
			}

			#[cfg(target_arch = "wasm32")]
			return Err(activation("native tracks require native storage"));
		}

		if let Err(error) = self.record() {
			self.recovery = Some(format!("rollout unavailable: {error}"));
		}

		Ok(())
	}

	fn track(&self) -> Result<Track<'_>, CodePushError> {
		Ok(Track {
			app: &self.config.app,
			channel: &self.config.channel,
			keys: self
				.keys
				.as_ref()
				.ok_or_else(|| activation("no update trust keys"))?,
		})
	}

	fn read_record(&self) -> Result<Record, CodePushError> {
		let digest = self
			.state
			.rollout_hash
			.as_ref()
			.ok_or_else(|| activation("missing rollout history"))?;
		let next = self.directory.join(NEXT);
		let path = self.directory.join(RECORD);

		if next.try_exists()? {
			let bytes = read_bounded(&next, LIMIT)?;

			if bytes.len() as u64 <= LIMIT && hash_bytes(&bytes) == *digest {
				fs::rename(&next, &path)?;
				sync_directory(&self.directory)?;
			}
		}

		let bytes = read_bounded(&path, LIMIT)?;

		if bytes.len() as u64 > LIMIT || hash_bytes(&bytes) != *digest {
			return Err(activation("damaged or rolled back rollout history"));
		}

		Ok(serde_json::from_slice(&bytes)?)
	}

	fn record(&self) -> Result<Record, CodePushError> {
		let record = self.read_record()?;

		if record.channel != self.config.channel {
			return Err(activation("rollout history belongs to another track"));
		}

		match (&record.offer, record.state.control()) {
			(Some(offer), Some(control)) => {
				let track = self.track()?;
				self.config.verify_target(&offer.manifest)?;
				track
					.keys
					.verify(&offer.manifest, offer.signature.as_ref())?;
				// Expiry blocks action, but even an expired revision must
				// authenticate before it can be replaced.
				control.policy(track, &offer.manifest)?;
			}
			(None, None) => {}

			_ => return Err(activation("incomplete rollout history")),
		}

		Ok(record)
	}

	fn save_record(&mut self, record: &Record) -> Result<(), CodePushError> {
		let bytes = serde_json::to_vec(record)?;

		if bytes.len() as u64 > LIMIT {
			return Err(activation("oversized rollout history"));
		}

		let digest = hash_bytes(&bytes);

		if self.state.rollout_hash.as_ref() == Some(&digest) {
			return Ok(());
		}

		let next = self.directory.join(NEXT);
		// A failed write must not let this owner fall back to an earlier
		// authorization. Reopen to recover the committed record.
		self.state.rollout_hash = None;
		write_atomically(&next, &bytes)?;
		self.state.rollout_hash = Some(digest);

		if let Err(error) = self.persist() {
			self.state.rollout_hash = None;

			return Err(error);
		}

		fs::rename(next, self.directory.join(RECORD))?;
		sync_directory(&self.directory)?;
		Ok(())
	}

	/// Records protected work even before the first offer. Returns no decision
	/// on legacy tracks or before a control arrives. Report `Work::SavedOrRecovered`
	/// only after outstanding side effects settle and edits are durable.
	/// `Action::Activate` means eligible for the next cold start, never a live swap.
	/// An expired authenticated control returns silent recovery while retaining
	/// any applicable restriction on starting new sensitive work.
	pub fn observe_rollout(
		&mut self,
		work: Work,
		connectivity: Connectivity,
	) -> Result<Option<Decision>, CodePushError> {
		if self.config.track.is_none() || !self.config.enabled {
			return Ok(None);
		}

		let mut record = self.record()?;
		record.state.observe_work(work);
		self.save_record(&record)?;

		if record.offer.is_none() {
			return Ok(None);
		}

		let (_, active, _) = self.load(self.state.confirmed.as_deref())?;
		let decision = self.decide(
			&mut record,
			&active.manifest,
			work,
			connectivity,
			Purpose::ObserveWork,
		)?;

		if decision.action == Action::Activate {
			self.load(self.state.candidate.as_ref().map(Candidate::release))?;
		}

		self.save_record(&record)?;
		Ok(Some(decision))
	}

	/// Hash of the verified staged bundle currently eligible for a cold start.
	/// For passive host notices only. This consumes no prompt and starts no
	/// trial. A later launch always checks its own authorization again.
	pub fn eligible_staged_release(&self) -> Result<Option<&str>, CodePushError> {
		let Some(Candidate::Ready { release }) = &self.state.candidate else {
			return Ok(None);
		};

		if self.config.track.is_none() || !self.authorized_trial()? {
			return Ok(None);
		}

		self.load(Some(release))?;
		Ok(Some(release))
	}

	/// Defer optional interruptions until this Unix second. A signed
	/// security deadline still takes precedence. Legacy channels are unchanged.
	pub fn snooze_rollout_until(&mut self, until: u64) -> Result<(), CodePushError> {
		if self.config.track.is_some() && self.config.enabled {
			let mut record = self.record()?;
			record.state.snooze_until(until);
			self.save_record(&record)?;
		}

		Ok(())
	}

	fn decide(
		&self,
		record: &mut Record,
		active: &BundleManifest,
		work: Work,
		connectivity: Connectivity,
		purpose: Purpose,
	) -> Result<Decision, CodePushError> {
		let native = self
			.config
			.track
			.as_ref()
			.ok_or_else(|| activation("missing native track"))?;
		let offer = record
			.offer
			.as_ref()
			.ok_or_else(|| activation("missing rollout offer"))?;
		let host = Host {
			installation: &record.installation,
			active: &ReleaseVersion::from(active),
			floor: &ReleaseVersion {
				version: self.floor.version.clone(),
				build: self.floor.build,
			},
			native: &ReleaseVersion {
				version: native.native_version.clone(),
				build: native.native_build,
			},
			staged_hash: self.state.candidate.as_ref().map(Candidate::release),
			work,
			connectivity,
			now: now()?,
		};
		let mut decision = record
			.state
			.decide_for(self.track()?, offer, &host, purpose)?;

		if matches!(decision.action, Action::StageSilently | Action::Activate)
			&& self.state.rejected.contains(&offer.manifest.bundle_hash())
		{
			decision.action = Action::Recovery;
		}
		Ok(decision)
	}

	pub(super) fn authorized_trial(&self) -> Result<bool, CodePushError> {
		if !self.config.enabled {
			return Ok(false);
		}

		let mut record = self.record()?;
		let (_, active, _) = self.load(self.state.confirmed.as_deref())?;
		let decision = self.decide(
			&mut record,
			&active.manifest,
			Work::SafePoint,
			Connectivity::Offline,
			Purpose::AuthorizeUpdate,
		)?;
		Ok(decision.action == Action::Activate)
	}

	pub(super) fn governed_offer(
		&mut self,
		client: &mut CodePushClient<impl Transport>,
		active: &BundleManifest,
	) -> Result<Option<UpdateOffer>, CodePushError> {
		let mut record = self.record()?;
		let Some((offer, control)) = client.latest_with_rollout(now()?)? else {
			return Ok(None);
		};
		let control =
			control.ok_or_else(|| activation("native tracks require a signed rollout"))?;

		if record.state.control() != Some(&control) {
			record
				.state
				.accept(self.track()?, &offer, &control, now()?)?;
			let mut cached = offer.clone();
			cached.download_url.clear();
			cached.delta_url = None;
			cached.binary_delta_url = None;
			cached.delta_base_hash = None;
			record.offer = Some(cached);
			self.save_record(&record)?;
		}

		let purpose = Purpose::AuthorizeUpdate;
		let mut decision = self.decide(
			&mut record,
			active,
			Work::SafePoint,
			Connectivity::Online,
			purpose,
		)?;

		if decision.action == Action::WithdrawStaged {
			self.state.candidate = None;
			self.persist()?;
			self.prune()?;
			decision = self.decide(
				&mut record,
				active,
				Work::SafePoint,
				Connectivity::Online,
				purpose,
			)?;
		}

		// This is a silent check. Only observe_rollout consumes a prompt.
		Ok(matches!(decision.action, Action::StageSilently | Action::Activate).then_some(offer))
	}

	pub(super) fn verify_stage(
		&self,
		active: &BundleManifest,
		offered: &str,
	) -> Result<(), CodePushError> {
		let mut record = self.record()?;
		let decision = self.decide(
			&mut record,
			active,
			Work::Running,
			Connectivity::Online,
			Purpose::AuthorizeUpdate,
		)?;

		if decision.action != Action::StageSilently
			|| record
				.offer
				.as_ref()
				.is_none_or(|offer| offer.manifest.bundle_hash() != offered)
		{
			return Err(activation("download is no longer authorized"));
		}
		Ok(())
	}
}
