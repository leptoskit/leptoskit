//! Atomic Content Releases (`cms_releases`) and idempotent UTC scheduled
//! publishing.
//!
//! Multiple edits across slots, legal documents, and blog posts can be bundled
//! into one named release (e.g. `"q2-pricing-launch"`), previewed together with
//! `?release=q2-pricing-launch`, scheduled for a UTC timestamp, and published or
//! rolled back atomically in one step.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::RwLock;

use serde::Deserialize;
use serde::Serialize;

use crate::Actor;
use crate::CmsError;
use crate::ContentEntry;
use crate::MemoryCmsOrigin;
use crate::SlotValue;

/// Lifecycle state of a named [`ContentRelease`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseStatus {
	Draft,
	Scheduled,
	Published,
	RolledBack,
}

/// One queued slot/document change inside a [`ContentRelease`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseChange {
	pub key: String,
	pub locale: String,
	pub value: SlotValue,
	pub note: Option<String>,
}

/// Recorded pre-release revision used for atomic [`ReleaseManager::rollback_release`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseRollbackPoint {
	pub key: String,
	pub locale: String,
	/// `Some(rev)` if the key existed before the release; `None` if newly created.
	pub previous_revision: Option<u64>,
}

/// Named bundle of content mutations published or rolled back atomically.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentRelease {
	pub name: String,
	pub title: String,
	pub status: ReleaseStatus,
	pub scheduled_at_ms: Option<u64>,
	pub published_at_ms: Option<u64>,
	pub changes: Vec<ReleaseChange>,
	pub rollback_points: Vec<ReleaseRollbackPoint>,
}

/// Thread-safe manager coordinating Content Releases over a [`MemoryCmsOrigin`].
#[derive(Debug, Default, Clone)]
pub struct ReleaseManager {
	releases: Arc<RwLock<BTreeMap<String, ContentRelease>>>,
}

impl ReleaseManager {
	/// Creates a new empty release manager.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Creates a new named draft release.
	pub fn create_release(
		&self,
		name: impl Into<String>,
		title: impl Into<String>,
	) -> Result<ContentRelease, CmsError> {
		let name = name.into();
		let mut guard = self.releases.write().expect("release lock");
		if guard.contains_key(&name) {
			return Err(CmsError::Codec(format!("release `{name}` already exists")));
		}
		let release = ContentRelease {
			name: name.clone(),
			title: title.into(),
			status: ReleaseStatus::Draft,
			scheduled_at_ms: None,
			published_at_ms: None,
			changes: Vec::new(),
			rollback_points: Vec::new(),
		};
		guard.insert(name, release.clone());
		Ok(release)
	}

	/// Adds or replaces a change for `(key, locale)` inside a draft/scheduled release.
	pub fn add_change(&self, release_name: &str, change: ReleaseChange) -> Result<(), CmsError> {
		let mut guard = self.releases.write().expect("release lock");
		let rel = guard
			.get_mut(release_name)
			.ok_or_else(|| CmsError::NotFound {
				key: release_name.to_owned(),
				locale: "release".to_owned(),
			})?;
		if rel.status == ReleaseStatus::Published {
			return Err(CmsError::Codec(format!(
				"release `{release_name}` is already published"
			)));
		}
		rel.changes
			.retain(|c| !(c.key == change.key && c.locale == change.locale));
		rel.changes.push(change);
		Ok(())
	}

	/// Schedules `release_name` to publish automatically at UTC `publish_at_ms`.
	pub fn schedule_release(&self, release_name: &str, publish_at_ms: u64) -> Result<(), CmsError> {
		let mut guard = self.releases.write().expect("release lock");
		let rel = guard
			.get_mut(release_name)
			.ok_or_else(|| CmsError::NotFound {
				key: release_name.to_owned(),
				locale: "release".to_owned(),
			})?;
		if rel.status == ReleaseStatus::Published {
			return Err(CmsError::Codec(format!(
				"release `{release_name}` is already published"
			)));
		}
		rel.scheduled_at_ms = Some(publish_at_ms);
		rel.status = ReleaseStatus::Scheduled;
		Ok(())
	}

	/// Returns the merged preview map (`(key, locale) -> SlotValue`) applying
	/// `release_name`'s queued changes over `origin`'s published state without
	/// modifying live traffic.
	pub fn preview_overlay(
		&self,
		origin: &MemoryCmsOrigin,
		release_name: &str,
	) -> Result<BTreeMap<(String, String), SlotValue>, CmsError> {
		let guard = self.releases.read().expect("release lock");
		let rel = guard.get(release_name).ok_or_else(|| CmsError::NotFound {
			key: release_name.to_owned(),
			locale: "release".to_owned(),
		})?;
		let mut overlay = BTreeMap::new();
		for entry in origin.list_published() {
			overlay.insert((entry.key, entry.locale), entry.value);
		}
		for change in &rel.changes {
			overlay.insert(
				(change.key.clone(), change.locale.clone()),
				change.value.clone(),
			);
		}
		Ok(overlay)
	}

	/// Atomically publishes every entry in `release_name`, capturing rollback
	/// points beforehand. Re-running on an already-published release is a safe
	/// idempotent no-op returning an empty `Vec`.
	pub fn publish_release(
		&self,
		origin: &MemoryCmsOrigin,
		release_name: &str,
		actor: &Actor,
		now_ms: u64,
	) -> Result<Vec<ContentEntry>, CmsError> {
		let mut guard = self.releases.write().expect("release lock");
		let rel = guard
			.get_mut(release_name)
			.ok_or_else(|| CmsError::NotFound {
				key: release_name.to_owned(),
				locale: "release".to_owned(),
			})?;
		if rel.status == ReleaseStatus::Published {
			return Ok(Vec::new());
		}

		// Snapshot prior live revisions before mutating anything.
		let mut rollback_points = Vec::with_capacity(rel.changes.len());
		for change in &rel.changes {
			let prev = origin
				.list_published()
				.into_iter()
				.find(|e| e.key == change.key && e.locale == change.locale)
				.map(|e| e.revision);
			rollback_points.push(ReleaseRollbackPoint {
				key: change.key.clone(),
				locale: change.locale.clone(),
				previous_revision: prev,
			});
		}

		let mut published = Vec::with_capacity(rel.changes.len());
		for change in &rel.changes {
			let entry = origin.publish(
				change.key.clone(),
				change.locale.clone(),
				change.value.clone(),
				actor.clone(),
				change
					.note
					.clone()
					.or_else(|| Some(format!("Release: {release_name}"))),
			)?;
			published.push(entry);
		}

		rel.rollback_points = rollback_points;
		rel.status = ReleaseStatus::Published;
		rel.published_at_ms = Some(now_ms);
		Ok(published)
	}

	/// Idempotently executes every scheduled release whose `scheduled_at_ms <= now_ms`.
	pub fn execute_due_releases(
		&self,
		origin: &MemoryCmsOrigin,
		now_ms: u64,
	) -> Result<Vec<String>, CmsError> {
		let due: Vec<String> = {
			let guard = self.releases.read().expect("release lock");
			guard
				.values()
				.filter(|r| {
					r.status == ReleaseStatus::Scheduled
						&& r.scheduled_at_ms.is_some_and(|at| at <= now_ms)
				})
				.map(|r| r.name.clone())
				.collect()
		};

		let mut executed = Vec::new();
		for name in due {
			let entries = self.publish_release(origin, &name, &Actor::System, now_ms)?;
			if !entries.is_empty() {
				executed.push(name);
			}
		}
		Ok(executed)
	}

	/// Atomically rolls back every entry modified by `release_name` to its exact
	/// pre-release revision (or unpublishes newly added entries).
	pub fn rollback_release(
		&self,
		origin: &MemoryCmsOrigin,
		release_name: &str,
		actor: &Actor,
	) -> Result<usize, CmsError> {
		let mut guard = self.releases.write().expect("release lock");
		let rel = guard
			.get_mut(release_name)
			.ok_or_else(|| CmsError::NotFound {
				key: release_name.to_owned(),
				locale: "release".to_owned(),
			})?;
		if rel.status != ReleaseStatus::Published {
			return Err(CmsError::Codec(format!(
				"release `{release_name}` is not published"
			)));
		}

		let mut reverted = 0usize;
		for point in &rel.rollback_points {
			match point.previous_revision {
				Some(rev) => {
					origin.rollback(&point.key, &point.locale, rev, actor.clone())?;
					reverted += 1;
				}
				None => {
					if origin.remove(&point.key, &point.locale) {
						reverted += 1;
					}
				}
			}
		}
		rel.status = ReleaseStatus::RolledBack;
		Ok(reverted)
	}

	/// Lists all releases in deterministic name order.
	#[must_use]
	pub fn list_releases(&self) -> Vec<ContentRelease> {
		self.releases
			.read()
			.expect("release lock")
			.values()
			.cloned()
			.collect()
	}
}
