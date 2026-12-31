//! CMS origin storage backends: `MemoryCmsOrigin` (drafts, review gates,
//! revisions, rollback, multi-locale fallback, push invalidation),
//! `FileCmsOrigin` (atomic durable disk store), and `SimulatedNetworkOrigin`
//! (fault/latency/offline simulator for integration tests and benchmarks).

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::RwLock;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use leptoskit_config::CmsConfig;
use serde::Deserialize;
use serde::Serialize;
use thiserror::Error;
use tokio::sync::broadcast;

use crate::freshness::slot_cache_tags;
use crate::model::Actor;
use crate::model::ContentEntry;
use crate::model::EntryStatus;
use crate::model::RedirectTable;
use crate::model::RevisionRecord;
use crate::model::SlotValue;

/// Boxed future returned by object-safe [`CmsOrigin`] methods.
pub type OriginFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Errors returned by CMS storage and publishing operations.
#[derive(Debug, Error)]
pub enum CmsError {
	/// Requested entry or slot does not exist.
	#[error("CMS entry `{key}` (locale `{locale}`) was not found")]
	NotFound { key: String, locale: String },
	/// Workflow policy requires human review before publishing this slug.
	#[error("CMS slug `{slug}` requires human review before publishing; saved as draft in review")]
	ReviewRequired { slug: String },
	/// AI agent attempted to publish directly when `allow_agent_publish = false`.
	#[error("AI agent direct publishing is disabled (`cms.workflow.allow_agent_publish = false`)")]
	AgentPublishDenied,
	/// Requested rollback revision does not exist.
	#[error("CMS revision {revision} for `{key}` ({locale}) was not found")]
	RevisionNotFound {
		key: String,
		locale: String,
		revision: u64,
	},
	/// Origin could not be reached (offline, timeout, or injected network error).
	#[error("CMS origin unavailable: {0}")]
	OriginUnavailable(String),
	/// Disk persistence error.
	#[error("CMS storage I/O error: {0}")]
	StorageIo(String),
	/// Serialization or wire codec failure.
	#[error("CMS codec error: {0}")]
	Codec(String),
}

/// Result of fetching a published CMS entry from an origin with optional `ETag`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OriginFetch {
	/// Published entry returned (new or changed since `if_none_match`).
	Value(Box<ContentEntry>),
	/// Origin confirmed the caller's `ETag` still matches (`304 Not Modified`).
	NotModified,
	/// No published revision exists for this key/locale.
	NotFound,
}

/// Real-time push invalidation event emitted on publish, rollback, or delete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum InvalidationEvent {
	/// A published entry was created, updated, or rolled back.
	EntryPublished {
		/// Slot or entry key.
		key: String,
		/// Locale tag.
		locale: String,
		/// Fresh published entry snapshot.
		entry: Box<ContentEntry>,
	},
	/// An entry was unpublished or deleted.
	EntryRemoved {
		/// Slot or entry key.
		key: String,
		/// Locale tag.
		locale: String,
	},
	/// Broad cache-tag purge (e.g. `cms:col:posts` or `cms:env:production`).
	TagPurged {
		/// Purged cache tag.
		tag: String,
	},
}

/// Origin content source (embedded DB, local file store, HTTP edge API, or
/// LeptosKit Cloud CMS Hub).
pub trait CmsOrigin: Send + Sync {
	/// Fetches the currently published entry for `(key, locale)`.
	///
	/// When `if_none_match` matches the published `ETag`, origins should return
	/// [`OriginFetch::NotModified`] to avoid transmitting unchanged payloads.
	fn fetch_published<'a>(
		&'a self,
		key: &'a str,
		locale: &'a str,
		if_none_match: Option<&'a str>,
	) -> OriginFuture<'a, Result<OriginFetch, CmsError>>;

	/// Subscribes to live push invalidations when supported by this origin.
	fn subscribe_invalidations(&self) -> Option<broadcast::Receiver<InvalidationEvent>> {
		None
	}
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct StoredItem {
	published_revision: Option<u64>,
	draft: Option<RevisionRecord>,
	revisions: Vec<RevisionRecord>,
	schema_version: u32,
}

#[derive(Debug, Clone)]
struct StoreSnapshot {
	space: String,
	env: String,
	default_locale: String,
	require_review_for: Vec<String>,
	allow_agent_publish: bool,
	items: BTreeMap<(String, String), StoredItem>,
	redirects: RedirectTable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedItem {
	key: String,
	locale: String,
	item: StoredItem,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PersistedStoreSnapshot {
	space: String,
	env: String,
	default_locale: String,
	require_review_for: Vec<String>,
	allow_agent_publish: bool,
	items: Vec<PersistedItem>,
	redirects: RedirectTable,
}

impl StoreSnapshot {
	fn to_persisted(&self) -> PersistedStoreSnapshot {
		PersistedStoreSnapshot {
			space: self.space.clone(),
			env: self.env.clone(),
			default_locale: self.default_locale.clone(),
			require_review_for: self.require_review_for.clone(),
			allow_agent_publish: self.allow_agent_publish,
			items: self
				.items
				.iter()
				.map(|((key, locale), item)| PersistedItem {
					key: key.clone(),
					locale: locale.clone(),
					item: item.clone(),
				})
				.collect(),
			redirects: self.redirects.clone(),
		}
	}

	fn from_persisted(persisted: PersistedStoreSnapshot) -> Self {
		let mut items = BTreeMap::new();
		for entry in persisted.items {
			items.insert((entry.key, entry.locale), entry.item);
		}
		Self {
			space: persisted.space,
			env: persisted.env,
			default_locale: persisted.default_locale,
			require_review_for: persisted.require_review_for,
			allow_agent_publish: persisted.allow_agent_publish,
			items,
			redirects: persisted.redirects,
		}
	}
}

impl Default for StoreSnapshot {
	fn default() -> Self {
		Self {
			space: "default".to_owned(),
			env: "production".to_owned(),
			default_locale: "en".to_owned(),
			require_review_for: Vec::new(),
			allow_agent_publish: false,
			items: BTreeMap::new(),
			redirects: RedirectTable::default(),
		}
	}
}

/// Fast in-memory CMS origin supporting drafts, review workflows, immutable
/// revision history, instant rollback, locale fallback, and push invalidation.
#[derive(Debug, Clone)]
pub struct MemoryCmsOrigin {
	state: Arc<RwLock<StoreSnapshot>>,
	bus: broadcast::Sender<InvalidationEvent>,
	clock_override_ms: Arc<AtomicU64>,
}

impl Default for MemoryCmsOrigin {
	fn default() -> Self {
		Self::new()
	}
}

impl MemoryCmsOrigin {
	/// Creates an empty in-memory CMS origin with safe defaults (`en` fallback,
	/// `allow_agent_publish = false`).
	#[must_use]
	pub fn new() -> Self {
		let (bus, _) = broadcast::channel(256);
		Self {
			state: Arc::new(RwLock::new(StoreSnapshot::default())),
			bus,
			clock_override_ms: Arc::new(AtomicU64::new(0)),
		}
	}

	/// Creates an in-memory CMS origin configured from `[cms]` in `leptoskit.toml`.
	#[must_use]
	pub fn from_config(config: &CmsConfig) -> Self {
		let origin = Self::new();
		if let Ok(mut guard) = origin.state.write() {
			guard.space = config
				.space
				.as_ref()
				.map_or_else(|| "default".to_owned(), ToString::to_string);
			guard.default_locale.clone_from(&config.default_locale);
			guard
				.require_review_for
				.clone_from(&config.workflow.require_review_for);
			guard.allow_agent_publish = config.workflow.allow_agent_publish;
		}
		origin
	}

	/// Overrides the internal timestamp clock (used by deterministic tests and
	/// benchmarks; pass `0` to resume wall-clock time).
	pub fn set_clock_ms(&self, unix_ms: u64) {
		self.clock_override_ms.store(unix_ms, Ordering::Relaxed);
	}

	fn now_ms(&self) -> u64 {
		let overridden = self.clock_override_ms.load(Ordering::Relaxed);
		if overridden > 0 {
			return overridden;
		}
		SystemTime::now()
			.duration_since(UNIX_EPOCH)
			.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
	}

	/// Saves a draft revision without modifying live published content.
	pub fn save_draft(
		&self,
		key: impl Into<String>,
		locale: impl Into<String>,
		value: SlotValue,
		author: Actor,
		note: Option<String>,
	) -> RevisionRecord {
		let key = key.into();
		let locale = locale.into();
		let now = self.now_ms();
		let etag = value.content_etag();

		let mut guard = self.state.write().expect("cms origin lock");
		let item = guard
			.items
			.entry((key, locale))
			.or_insert_with(|| StoredItem {
				published_revision: None,
				draft: None,
				revisions: Vec::new(),
				schema_version: 1,
			});
		let next_rev = item
			.revisions
			.last()
			.map_or(0, |r| r.revision)
			.max(item.draft.as_ref().map_or(0, |d| d.revision))
			+ 1;
		let record = RevisionRecord {
			revision: next_rev,
			status: EntryStatus::Draft,
			author,
			created_at_ms: now,
			note,
			value,
			etag,
		};
		item.draft = Some(record.clone());
		record
	}

	/// Publishes `value` directly to live traffic, enforcing `[cms.workflow]`
	/// (`require_review_for` and `allow_agent_publish`).
	///
	/// If workflow blocks direct publish (for example an AI agent editing a
	/// reviewed `privacy-policy` when `allow_agent_publish = false`), the edit
	/// is preserved safely as an [`EntryStatus::InReview`] draft and an error is
	/// returned so no work is lost.
	pub fn publish(
		&self,
		key: impl Into<String>,
		locale: impl Into<String>,
		value: SlotValue,
		author: Actor,
		note: Option<String>,
	) -> Result<ContentEntry, CmsError> {
		self.publish_inner(key.into(), locale.into(), value, author, note, false)
	}

	/// Publishes an approved edit (bypassing `require_review_for` once a human
	/// reviewer approves it, while still forbidding AI agents when
	/// `allow_agent_publish = false`).
	pub fn publish_reviewed(
		&self,
		key: impl Into<String>,
		locale: impl Into<String>,
		value: SlotValue,
		reviewer: Actor,
		note: Option<String>,
	) -> Result<ContentEntry, CmsError> {
		self.publish_inner(key.into(), locale.into(), value, reviewer, note, true)
	}

	fn publish_inner(
		&self,
		key: String,
		locale: String,
		value: SlotValue,
		author: Actor,
		note: Option<String>,
		human_reviewed: bool,
	) -> Result<ContentEntry, CmsError> {
		let now = self.now_ms();
		let etag = value.content_etag();

		let entry = {
			let mut guard = self.state.write().expect("cms origin lock");
			if author.is_agent() && !guard.allow_agent_publish {
				// Save safely as InReview draft so the agent's work is ready for human approval.
				let item = guard
					.items
					.entry((key.clone(), locale.clone()))
					.or_insert_with(|| StoredItem {
						published_revision: None,
						draft: None,
						revisions: Vec::new(),
						schema_version: 1,
					});
				let next_rev = item
					.revisions
					.last()
					.map_or(0, |r| r.revision)
					.max(item.draft.as_ref().map_or(0, |d| d.revision))
					+ 1;
				item.draft = Some(RevisionRecord {
					revision: next_rev,
					status: EntryStatus::InReview,
					author,
					created_at_ms: now,
					note,
					value,
					etag,
				});
				return Err(CmsError::AgentPublishDenied);
			}

			let slug_prefix = key.split(':').next().unwrap_or(&key);
			let needs_review = !human_reviewed
				&& guard
					.require_review_for
					.iter()
					.any(|s| s == &key || s == slug_prefix);
			if needs_review {
				let item = guard
					.items
					.entry((key.clone(), locale.clone()))
					.or_insert_with(|| StoredItem {
						published_revision: None,
						draft: None,
						revisions: Vec::new(),
						schema_version: 1,
					});
				let next_rev = item
					.revisions
					.last()
					.map_or(0, |r| r.revision)
					.max(item.draft.as_ref().map_or(0, |d| d.revision))
					+ 1;
				item.draft = Some(RevisionRecord {
					revision: next_rev,
					status: EntryStatus::InReview,
					author,
					created_at_ms: now,
					note,
					value,
					etag,
				});
				return Err(CmsError::ReviewRequired {
					slug: slug_prefix.to_owned(),
				});
			}

			let space = guard.space.clone();
			let env = guard.env.clone();
			let item = guard
				.items
				.entry((key.clone(), locale.clone()))
				.or_insert_with(|| StoredItem {
					published_revision: None,
					draft: None,
					revisions: Vec::new(),
					schema_version: 1,
				});
			let next_rev = item.revisions.last().map_or(0, |r| r.revision) + 1;
			let record = RevisionRecord {
				revision: next_rev,
				status: EntryStatus::Published,
				author: author.clone(),
				created_at_ms: now,
				note,
				value: value.clone(),
				etag: etag.clone(),
			};
			item.revisions.push(record);
			item.published_revision = Some(next_rev);
			item.draft = None;

			ContentEntry {
				key: key.clone(),
				locale: locale.clone(),
				revision: next_rev,
				schema_version: item.schema_version,
				status: EntryStatus::Published,
				etag,
				cache_tags: slot_cache_tags(&space, &env, &locale, &key),
				updated_at_ms: now,
				author,
				value,
			}
		};

		let _ = self.bus.send(InvalidationEvent::EntryPublished {
			key,
			locale,
			entry: Box::new(entry.clone()),
		});
		Ok(entry)
	}

	/// Atomically rolls back `(key, locale)` to a previous immutable revision
	/// and emits an immediate push invalidation event.
	pub fn rollback(
		&self,
		key: &str,
		locale: &str,
		target_revision: u64,
		actor: Actor,
	) -> Result<ContentEntry, CmsError> {
		let now = self.now_ms();
		let entry = {
			let mut guard = self.state.write().expect("cms origin lock");
			let space = guard.space.clone();
			let env = guard.env.clone();
			let item = guard
				.items
				.get_mut(&(key.to_owned(), locale.to_owned()))
				.ok_or_else(|| CmsError::NotFound {
					key: key.to_owned(),
					locale: locale.to_owned(),
				})?;
			let target = item
				.revisions
				.iter()
				.find(|r| r.revision == target_revision)
				.cloned()
				.ok_or_else(|| CmsError::RevisionNotFound {
					key: key.to_owned(),
					locale: locale.to_owned(),
					revision: target_revision,
				})?;
			let next_rev = item.revisions.last().map_or(0, |r| r.revision) + 1;
			let record = RevisionRecord {
				revision: next_rev,
				status: EntryStatus::Published,
				author: actor.clone(),
				created_at_ms: now,
				note: Some(format!("Rollback to revision {target_revision}")),
				value: target.value.clone(),
				etag: target.etag.clone(),
			};
			item.revisions.push(record);
			item.published_revision = Some(next_rev);

			ContentEntry {
				key: key.to_owned(),
				locale: locale.to_owned(),
				revision: next_rev,
				schema_version: item.schema_version,
				status: EntryStatus::Published,
				etag: target.etag,
				cache_tags: slot_cache_tags(&space, &env, locale, key),
				updated_at_ms: now,
				author: actor,
				value: target.value,
			}
		};

		let _ = self.bus.send(InvalidationEvent::EntryPublished {
			key: key.to_owned(),
			locale: locale.to_owned(),
			entry: Box::new(entry.clone()),
		});
		Ok(entry)
	}

	/// Unpublishes and removes `(key, locale)`, emitting a removal invalidation.
	pub fn remove(&self, key: &str, locale: &str) -> bool {
		let removed = {
			let mut guard = self.state.write().expect("cms origin lock");
			guard
				.items
				.remove(&(key.to_owned(), locale.to_owned()))
				.is_some()
		};
		if removed {
			let _ = self.bus.send(InvalidationEvent::EntryRemoved {
				key: key.to_owned(),
				locale: locale.to_owned(),
			});
		}
		removed
	}

	/// Broadcasts a cache-tag purge across all subscribed clients.
	pub fn purge_tag(&self, tag: impl Into<String>) {
		let _ = self
			.bus
			.send(InvalidationEvent::TagPurged { tag: tag.into() });
	}

	/// Returns the pending draft for `(key, locale)`, if any.
	#[must_use]
	pub fn draft(&self, key: &str, locale: &str) -> Option<RevisionRecord> {
		let guard = self.state.read().expect("cms origin lock");
		guard
			.items
			.get(&(key.to_owned(), locale.to_owned()))
			.and_then(|i| i.draft.clone())
	}

	/// Lists immutable revision history for `(key, locale)`.
	#[must_use]
	pub fn revisions(&self, key: &str, locale: &str) -> Vec<RevisionRecord> {
		let guard = self.state.read().expect("cms origin lock");
		guard
			.items
			.get(&(key.to_owned(), locale.to_owned()))
			.map_or_else(Vec::new, |i| i.revisions.clone())
	}

	/// Lists all published entries currently stored in this origin.
	#[must_use]
	pub fn list_published(&self) -> Vec<ContentEntry> {
		let guard = self.state.read().expect("cms origin lock");
		let mut out = Vec::new();
		for ((key, locale), item) in &guard.items {
			if let Some(rev_id) = item.published_revision
				&& let Some(rec) = item.revisions.iter().find(|r| r.revision == rev_id)
			{
				out.push(ContentEntry {
					key: key.clone(),
					locale: locale.clone(),
					revision: rec.revision,
					schema_version: item.schema_version,
					status: EntryStatus::Published,
					etag: rec.etag.clone(),
					cache_tags: slot_cache_tags(&guard.space, &guard.env, locale, key),
					updated_at_ms: rec.created_at_ms,
					author: rec.author.clone(),
					value: rec.value.clone(),
				});
			}
		}
		out
	}

	/// Registers a `301` redirect with chain flattening and cycle validation.
	pub fn add_redirect(
		&self,
		from: impl Into<String>,
		to: impl Into<String>,
	) -> Result<(), String> {
		let mut guard = self.state.write().expect("cms origin lock");
		guard.redirects.add_redirect(from, to)
	}

	/// Collects every [`SlotValue`] referenced by any active draft or immutable
	/// historical revision across all keys and locales (used by reference-counted
	/// media GC so rollbacks never produce broken images).
	#[must_use]
	pub fn all_referenced_values(&self) -> Vec<SlotValue> {
		let guard = self.state.read().expect("cms origin lock");
		let mut out = Vec::new();
		for item in guard.items.values() {
			if let Some(draft) = &item.draft {
				out.push(draft.value.clone());
			}
			for rec in &item.revisions {
				out.push(rec.value.clone());
			}
		}
		out
	}

	/// Resolves a `301` redirect for `path`, if registered.
	#[must_use]
	pub fn resolve_redirect(&self, path: &str) -> Option<String> {
		let guard = self.state.read().expect("cms origin lock");
		guard.redirects.resolve(path).map(ToOwned::to_owned)
	}

	/// Synchronous published lookup with default-locale fallback and `ETag`
	/// `304 Not Modified` check.
	#[must_use]
	pub fn fetch_sync(&self, key: &str, locale: &str, if_none_match: Option<&str>) -> OriginFetch {
		let guard = self.state.read().expect("cms origin lock");
		let primary = guard
			.items
			.get(&(key.to_owned(), locale.to_owned()))
			.filter(|item| item.published_revision.is_some())
			.map(|item| (item, locale));
		let fallback = if primary.is_none() && locale != guard.default_locale {
			guard
				.items
				.get(&(key.to_owned(), guard.default_locale.clone()))
				.filter(|item| item.published_revision.is_some())
				.map(|item| (item, guard.default_locale.as_str()))
		} else {
			None
		};
		let Some((item, resolved_locale)) = primary.or(fallback) else {
			return OriginFetch::NotFound;
		};
		let Some(rev_id) = item.published_revision else {
			return OriginFetch::NotFound;
		};
		let Some(rec) = item.revisions.iter().find(|r| r.revision == rev_id) else {
			return OriginFetch::NotFound;
		};
		if if_none_match.is_some_and(|etag| etag == rec.etag) {
			return OriginFetch::NotModified;
		}
		OriginFetch::Value(Box::new(ContentEntry {
			key: key.to_owned(),
			locale: resolved_locale.to_owned(),
			revision: rec.revision,
			schema_version: item.schema_version,
			status: EntryStatus::Published,
			etag: rec.etag.clone(),
			cache_tags: slot_cache_tags(&guard.space, &guard.env, resolved_locale, key),
			updated_at_ms: rec.created_at_ms,
			author: rec.author.clone(),
			value: rec.value.clone(),
		}))
	}

	fn snapshot_bytes(&self) -> Result<Vec<u8>, CmsError> {
		let guard = self.state.read().expect("cms origin lock");
		serde_json::to_vec_pretty(&guard.to_persisted()).map_err(|e| CmsError::Codec(e.to_string()))
	}

	fn restore_snapshot_bytes(&self, bytes: &[u8]) -> Result<(), CmsError> {
		let snap: PersistedStoreSnapshot =
			serde_json::from_slice(bytes).map_err(|e| CmsError::Codec(e.to_string()))?;
		let mut guard = self.state.write().expect("cms origin lock");
		*guard = StoreSnapshot::from_persisted(snap);
		Ok(())
	}
}

impl CmsOrigin for MemoryCmsOrigin {
	fn fetch_published<'a>(
		&'a self,
		key: &'a str,
		locale: &'a str,
		if_none_match: Option<&'a str>,
	) -> OriginFuture<'a, Result<OriginFetch, CmsError>> {
		let result = Ok(self.fetch_sync(key, locale, if_none_match));
		Box::pin(async move { result })
	}

	fn subscribe_invalidations(&self) -> Option<broadcast::Receiver<InvalidationEvent>> {
		Some(self.bus.subscribe())
	}
}

/// Durable file-backed CMS origin using atomic write-and-rename persistence
/// (ideal for `lk dev`, standalone self-hosted apps, and CLI workflows).
#[derive(Debug, Clone)]
pub struct FileCmsOrigin {
	path: PathBuf,
	inner: MemoryCmsOrigin,
}

impl FileCmsOrigin {
	/// Opens an existing CMS file store or initializes a new one using `config`.
	pub fn open(path: impl AsRef<Path>, config: &CmsConfig) -> Result<Self, CmsError> {
		let path = path.as_ref().to_path_buf();
		let inner = MemoryCmsOrigin::from_config(config);
		if path.exists() {
			let bytes = std::fs::read(&path).map_err(|e| CmsError::StorageIo(e.to_string()))?;
			inner.restore_snapshot_bytes(&bytes)?;
		}
		Ok(Self { path, inner })
	}

	/// Returns the underlying in-memory origin handle for read/inspection helpers.
	#[must_use]
	pub const fn memory(&self) -> &MemoryCmsOrigin {
		&self.inner
	}

	/// Persists the current state atomically to disk via temporary file + rename.
	pub fn flush(&self) -> Result<(), CmsError> {
		if let Some(parent) = self.path.parent() {
			std::fs::create_dir_all(parent).map_err(|e| CmsError::StorageIo(e.to_string()))?;
		}
		let bytes = self.inner.snapshot_bytes()?;
		let tmp = self.path.with_extension("json.tmp");
		std::fs::write(&tmp, &bytes).map_err(|e| CmsError::StorageIo(e.to_string()))?;
		std::fs::rename(&tmp, &self.path).map_err(|e| CmsError::StorageIo(e.to_string()))?;
		Ok(())
	}

	/// Publishes an entry and flushes atomically to disk.
	pub fn publish(
		&self,
		key: impl Into<String>,
		locale: impl Into<String>,
		value: SlotValue,
		author: Actor,
		note: Option<String>,
	) -> Result<ContentEntry, CmsError> {
		let entry = self.inner.publish(key, locale, value, author, note)?;
		self.flush()?;
		Ok(entry)
	}

	/// Saves a draft and flushes atomically to disk.
	pub fn save_draft(
		&self,
		key: impl Into<String>,
		locale: impl Into<String>,
		value: SlotValue,
		author: Actor,
		note: Option<String>,
	) -> Result<RevisionRecord, CmsError> {
		let record = self.inner.save_draft(key, locale, value, author, note);
		self.flush()?;
		Ok(record)
	}

	/// Rolls back to `target_revision` and flushes atomically to disk.
	pub fn rollback(
		&self,
		key: &str,
		locale: &str,
		target_revision: u64,
		actor: Actor,
	) -> Result<ContentEntry, CmsError> {
		let entry = self.inner.rollback(key, locale, target_revision, actor)?;
		self.flush()?;
		Ok(entry)
	}
}

impl CmsOrigin for FileCmsOrigin {
	fn fetch_published<'a>(
		&'a self,
		key: &'a str,
		locale: &'a str,
		if_none_match: Option<&'a str>,
	) -> OriginFuture<'a, Result<OriginFetch, CmsError>> {
		self.inner.fetch_published(key, locale, if_none_match)
	}

	fn subscribe_invalidations(&self) -> Option<broadcast::Receiver<InvalidationEvent>> {
		self.inner.subscribe_invalidations()
	}
}

/// Network fault & latency wrapper around any [`CmsOrigin`].
///
/// Simulates terrible internet (e.g. 2,000 ms RTT), full offline disconnects,
/// and counts exact origin round-trips for singleflight tests and benchmarks.
#[derive(Debug)]
pub struct SimulatedNetworkOrigin<O> {
	inner: O,
	latency_ms: AtomicU64,
	offline: AtomicBool,
	fetch_count: AtomicU64,
}

impl<O> SimulatedNetworkOrigin<O> {
	/// Wraps `inner` with an initial simulated round-trip latency.
	#[must_use]
	pub const fn new(inner: O, latency_ms: u64) -> Self {
		Self {
			inner,
			latency_ms: AtomicU64::new(latency_ms),
			offline: AtomicBool::new(false),
			fetch_count: AtomicU64::new(0),
		}
	}

	/// Returns a reference to the wrapped origin.
	#[must_use]
	pub const fn inner(&self) -> &O {
		&self.inner
	}

	/// Adjusts simulated network latency dynamically.
	pub fn set_latency_ms(&self, latency_ms: u64) {
		self.latency_ms.store(latency_ms, Ordering::Relaxed);
	}

	/// Toggles full offline mode (`OriginUnavailable` on every request).
	pub fn set_offline(&self, offline: bool) {
		self.offline.store(offline, Ordering::Relaxed);
	}

	/// Returns total origin fetch attempts observed so far.
	#[must_use]
	pub fn fetch_count(&self) -> u64 {
		self.fetch_count.load(Ordering::Relaxed)
	}

	/// Resets the origin fetch counter.
	pub fn reset_fetch_count(&self) {
		self.fetch_count.store(0, Ordering::Relaxed);
	}
}

impl<O: CmsOrigin> CmsOrigin for SimulatedNetworkOrigin<O> {
	fn fetch_published<'a>(
		&'a self,
		key: &'a str,
		locale: &'a str,
		if_none_match: Option<&'a str>,
	) -> OriginFuture<'a, Result<OriginFetch, CmsError>> {
		Box::pin(async move {
			self.fetch_count.fetch_add(1, Ordering::Relaxed);
			let latency = self.latency_ms.load(Ordering::Relaxed);
			if latency > 0 {
				tokio::time::sleep(Duration::from_millis(latency)).await;
			}
			if self.offline.load(Ordering::Relaxed) {
				return Err(CmsError::OriginUnavailable(
					"simulated offline network".to_owned(),
				));
			}
			self.inner.fetch_published(key, locale, if_none_match).await
		})
	}

	fn subscribe_invalidations(&self) -> Option<broadcast::Receiver<InvalidationEvent>> {
		self.inner.subscribe_invalidations()
	}
}
