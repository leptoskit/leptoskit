//! Extended `lk cms` operations: releases, scheduled publishing, redirects,
//! media registry with XSS & revision-safe GC checks, signed preview URLs,
//! revision history & diffs, full-text search, cross-store promotion, starter
//! scaffolding (`lk cms add`), schema export, and Studio launch URLs.

use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::bail;
use anyhow::ensure;
use base64::Engine as _;
use clap::Subcommand;
use clap::ValueEnum;
use leptoskit_config::LeptoskitConfig;
use ring::hmac;
use serde::Deserialize;
use serde::Serialize;

use super::CmsActor;
use super::CmsEntryStatus;
use super::CmsMutationOutcome;
use super::CmsRevisionRecord;
use super::CmsSlotValue;
use super::CmsStoreSnapshot;
use super::SetSlotRequest;
use super::SlotValueKind;
use super::audit_project_cms;
use super::load_store;
use super::now_unix_ms;
use super::resolve_context;
use super::save_store;
use super::set_slot;

/// Starter kinds supported by `lk cms add <kind>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum CmsStarterKind {
	/// Blog site (`[cms.sites.blog]`, `template = "blog"`).
	Blog,
	/// Documentation site (`[cms.sites.docs]`, `template = "docs"`).
	Docs,
	/// Changelog feed (`[cms.sites.changelog]`, `template = "changelog"`).
	Changelog,
	/// Composable landing site (`[cms.sites.landing]`, `template = "landing"`).
	Landing,
	/// Portfolio showcase (`[cms.sites.portfolio]`, `template = "portfolio"`).
	Portfolio,
	/// Editable legal singletons (`privacy-policy`, `terms-of-use`) with review gates.
	Legal,
}

impl CmsStarterKind {
	#[must_use]
	pub const fn slug(self) -> &'static str {
		match self {
			Self::Blog => "blog",
			Self::Docs => "docs",
			Self::Changelog => "changelog",
			Self::Landing => "landing",
			Self::Portfolio => "portfolio",
			Self::Legal => "legal",
		}
	}
}

/// Lifecycle state of an atomic Content Release in `.leptoskit/cms-store.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmsReleaseStatus {
	Draft,
	Scheduled,
	Published,
	RolledBack,
}

/// One staged `(key, locale)` change inside a [`CmsReleaseRecord`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsReleaseChange {
	pub key: String,
	pub locale: String,
	pub value: CmsSlotValue,
	pub etag: String,
	/// Live revision recorded just before this release published (for atomic rollback).
	#[serde(default)]
	pub previous_published_revision: Option<u64>,
}

/// Atomic multi-entry Content Release persisted inside [`CmsStoreSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsReleaseRecord {
	pub id: String,
	pub name: String,
	pub status: CmsReleaseStatus,
	pub scheduled_at: Option<String>,
	pub created_at_ms: u64,
	pub published_at_ms: Option<u64>,
	#[serde(default)]
	pub changes: Vec<CmsReleaseChange>,
}

/// Tracked media asset stored inside [`CmsStoreSnapshot`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsMediaAsset {
	pub id: String,
	pub url: String,
	pub alt: String,
	pub mime_type: String,
	pub byte_len: u64,
	pub sha256: Option<String>,
	pub created_at_ms: u64,
}

/// Structured diff between two revisions (or live vs pending draft).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsDiffView {
	pub key: String,
	pub locale: String,
	pub changed: bool,
	pub from_label: String,
	pub to_label: String,
	pub from_etag: Option<String>,
	pub to_etag: Option<String>,
	pub from_json: Option<String>,
	pub to_json: Option<String>,
}

/// Signed time-limited preview link metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsPreviewLink {
	pub url: String,
	pub token: String,
	pub key: String,
	pub locale: String,
	pub release: Option<String>,
	pub expires_at_ms: u64,
	pub cache_control: String,
	pub x_robots_tag: String,
}

/// One entry difference produced by `lk cms promote`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsPromoteDiffItem {
	pub key: String,
	pub locale: String,
	pub source_revision: u64,
	pub source_etag: String,
	pub target_previous_revision: Option<u64>,
	pub applied: bool,
}

/// One search result produced by `cms_search`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsSearchHit {
	pub key: String,
	pub locale: String,
	pub published_revision: Option<u64>,
	pub snippet: String,
	pub score: usize,
}

/// Result returned by `lk cms add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsAddOutcome {
	pub kind: String,
	pub config_path: String,
	pub store_path: String,
	pub slots_file: Option<String>,
}

/// `lk cms release` subcommands.
#[derive(Debug, Subcommand)]
pub enum CmsReleaseCommand {
	/// Lists all Content Releases and their statuses.
	List {
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Creates a new draft Content Release.
	Create {
		/// Human-readable release name (for example `spring-launch`).
		name: String,
		/// Optional RFC 3339 scheduled publish timestamp.
		#[arg(long)]
		scheduled_at: Option<String>,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Stages a `(key, value)` mutation inside an existing draft/scheduled release.
	Add {
		/// Release ID or name.
		release: String,
		/// Slot key to update atomically with the release.
		key: String,
		/// Payload value.
		value: String,
		#[arg(long, value_enum, default_value_t = SlotValueKind::Text)]
		kind: SlotValueKind,
		#[arg(long)]
		alt: Option<String>,
		#[arg(long)]
		locale: Option<String>,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Schedules a draft release for future publication (`RFC 3339`).
	Schedule {
		/// Release ID or name.
		release: String,
		/// Publication timestamp in RFC 3339 format (for example `2027-01-15T09:00:00Z`).
		#[arg(long)]
		at: String,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Atomically publishes every staged entry in a Content Release.
	Publish {
		/// Release ID or name.
		release: String,
		/// Act as an AI agent token (enforces `allow_agent_publish`).
		#[arg(long, value_name = "TOKEN_ID")]
		agent: Option<String>,
		/// Confirm human editorial approval for `require_review_for` slots.
		#[arg(long)]
		review_approved: bool,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Atomically rolls back every entry modified by a published Content Release.
	Rollback {
		/// Release ID or name.
		release: String,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
}

/// `lk cms redirect` subcommands.
#[derive(Debug, Subcommand)]
pub enum CmsRedirectCommand {
	/// Lists configured `301` slug-rename redirects.
	List {
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Adds a `301` redirect from `from` to `to` (rejects cycles and invalid paths).
	Add {
		/// Source path starting with `/` (for example `/posts/old-slug`).
		from: String,
		/// Target path starting with `/` (for example `/posts/new-slug`).
		to: String,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Removes a configured redirect.
	Remove {
		/// Source path to remove.
		from: String,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
}

/// `lk cms media` subcommands.
#[derive(Debug, Subcommand)]
pub enum CmsMediaCommand {
	/// Lists registered media assets.
	List {
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Registers a verified media asset (rejects SVG XSS payloads).
	Register {
		/// Stable media asset ID (for example `hero-office`).
		id: String,
		/// Public or CDN URL.
		url: String,
		/// Accessible alt text.
		#[arg(long, default_value = "")]
		alt: String,
		/// MIME type (for example `image/webp` or `image/avif`; `image/svg+xml` is rejected).
		#[arg(long, default_value = "image/webp")]
		mime_type: String,
		/// Asset byte size.
		#[arg(long, default_value_t = 0)]
		bytes: u64,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Removes an unreferenced media asset (refuses assets still referenced by any revision).
	Remove {
		/// Asset ID to remove.
		id: String,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
}

/// `lk cms schema` subcommands.
#[derive(Debug, Subcommand)]
pub enum CmsSchemaCommand {
	/// Checks typed `#[derive(cms::Slots)]` declarations against the local CMS store.
	Check {
		#[arg(long)]
		path: Option<PathBuf>,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Exports discovered typed slot schemas as JSON to stdout or `--out`.
	Export {
		#[arg(long)]
		path: Option<PathBuf>,
		#[arg(long)]
		out: Option<PathBuf>,
	},
}

/// Unpublishes `(key, locale)` while preserving its full immutable revision history.
pub fn unpublish_slot(
	start_dir: &Path,
	store_override: Option<&Path>,
	key: &str,
	locale_opt: Option<&str>,
) -> Result<CmsMutationOutcome> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	let locale = locale_opt.unwrap_or(&snap.default_locale).to_owned();
	let idx = snap
		.items
		.iter()
		.position(|row| row.key == key && row.locale == locale)
		.with_context(|| format!("CMS entry `{key}` (locale `{locale}`) not found"))?;
	let item = &mut snap.items[idx].item;
	let last_rev = item.published_revision.unwrap_or(0);
	let etag = item
		.revisions
		.iter()
		.find(|r| Some(r.revision) == item.published_revision)
		.map_or_else(String::new, |r| r.etag.clone());
	item.published_revision = None;
	save_store(&store_path, &snap)?;
	Ok(CmsMutationOutcome {
		key: key.to_owned(),
		locale,
		status: CmsEntryStatus::Archived,
		revision: last_rev,
		etag,
		published: false,
		review_required_reason: None,
	})
}

/// Returns immutable revision history for `(key, locale)`.
pub fn slot_history(
	start_dir: &Path,
	store_override: Option<&Path>,
	key: &str,
	locale_opt: Option<&str>,
) -> Result<Vec<CmsRevisionRecord>> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let snap = load_store(&store_path, cms_config.as_ref())?;
	let locale = locale_opt.unwrap_or(&snap.default_locale);
	let row = snap
		.items
		.iter()
		.find(|r| r.key == key && r.locale == locale)
		.with_context(|| format!("CMS entry `{key}` (locale `{locale}`) not found"))?;
	Ok(row.item.revisions.clone())
}

/// Computes a structured diff between two revisions (or live vs pending draft).
pub fn diff_slot(
	start_dir: &Path,
	store_override: Option<&Path>,
	key: &str,
	locale_opt: Option<&str>,
	from_revision: Option<u64>,
	to_revision: Option<u64>,
) -> Result<CmsDiffView> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let snap = load_store(&store_path, cms_config.as_ref())?;
	let locale = locale_opt.unwrap_or(&snap.default_locale).to_owned();
	let row = snap
		.items
		.iter()
		.find(|r| r.key == key && r.locale == locale)
		.with_context(|| format!("CMS entry `{key}` (locale `{locale}`) not found"))?;

	let find_rev = |rev: u64| row.item.revisions.iter().find(|r| r.revision == rev);

	let (from_label, from_rec) = match from_revision {
		Some(rev) => (format!("r{rev}"), find_rev(rev)),
		None => match row.item.published_revision {
			Some(rev) => (format!("live:r{rev}"), find_rev(rev)),
			None => ("live:none".to_owned(), None),
		},
	};
	let (to_label, to_rec) = match to_revision {
		Some(rev) => (format!("r{rev}"), find_rev(rev)),
		None => match &row.item.draft {
			Some(draft) => (format!("draft:r{}", draft.revision), Some(draft)),
			None => match row.item.published_revision {
				Some(rev) => (format!("live:r{rev}"), find_rev(rev)),
				None => ("draft:none".to_owned(), None),
			},
		},
	};

	let from_etag = from_rec.map(|r| r.etag.clone());
	let to_etag = to_rec.map(|r| r.etag.clone());
	let from_json = from_rec.and_then(|r| serde_json::to_string_pretty(&r.value).ok());
	let to_json = to_rec.and_then(|r| serde_json::to_string_pretty(&r.value).ok());
	let changed = from_etag != to_etag;

	Ok(CmsDiffView {
		key: key.to_owned(),
		locale,
		changed,
		from_label,
		to_label,
		from_etag,
		to_etag,
		from_json,
		to_json,
	})
}

/// Full-text search across published entries and pending drafts.
pub fn search_entries(
	start_dir: &Path,
	store_override: Option<&Path>,
	query: &str,
	locale_filter: Option<&str>,
	limit: usize,
) -> Result<Vec<CmsSearchHit>> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let snap = load_store(&store_path, cms_config.as_ref())?;
	let terms: Vec<String> = query
		.split_whitespace()
		.map(str::to_ascii_lowercase)
		.filter(|t| !t.is_empty())
		.collect();
	ensure!(!terms.is_empty(), "search query must not be empty");

	let mut hits = Vec::new();
	for row in &snap.items {
		if locale_filter.is_some_and(|loc| row.locale != loc) {
			continue;
		}
		let active = row
			.item
			.published_revision
			.and_then(|rev| row.item.revisions.iter().find(|r| r.revision == rev))
			.or(row.item.draft.as_ref());
		let text = active
			.map(|r| slot_value_plain_text(&r.value))
			.unwrap_or_default();
		let haystack = format!("{} {}", row.key, text).to_ascii_lowercase();
		let score: usize = terms
			.iter()
			.map(|t| haystack.matches(t.as_str()).count())
			.sum();
		if score > 0 {
			let snippet: String = text.chars().take(160).collect();
			hits.push(CmsSearchHit {
				key: row.key.clone(),
				locale: row.locale.clone(),
				published_revision: row.item.published_revision,
				snippet,
				score,
			});
		}
	}
	hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.key.cmp(&b.key)));
	hits.truncate(limit.max(1));
	Ok(hits)
}

fn slot_value_plain_text(value: &CmsSlotValue) -> String {
	match value {
		CmsSlotValue::Text(s) | CmsSlotValue::Json(s) => s.clone(),
		CmsSlotValue::Image(img) => format!("{} {}", img.alt, img.url),
		CmsSlotValue::RichText(rt) => serde_json::to_string(rt).unwrap_or_default(),
		CmsSlotValue::Canvas(c) => serde_json::to_string(c).unwrap_or_default(),
	}
}

/// Mints a time-limited HMAC-SHA256-signed preview URL (`no-store`, `noindex`).
#[allow(clippy::too_many_arguments)]
pub fn mint_preview_url(
	start_dir: &Path,
	store_override: Option<&Path>,
	key: &str,
	locale_opt: Option<&str>,
	release: Option<&str>,
	origin: &str,
	ttl_seconds: u64,
	secret_override: Option<&str>,
) -> Result<CmsPreviewLink> {
	ensure!(!key.trim().is_empty(), "preview key must not be empty");
	ensure!(
		(60..=86_400).contains(&ttl_seconds),
		"preview TTL must be between 60 and 86400 seconds"
	);
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let snap = load_store(&store_path, cms_config.as_ref())?;
	let studio_path = cms_config
		.as_ref()
		.map_or("/_leptoskit/cms", |c| c.studio_path.as_str());
	let locale = locale_opt.unwrap_or(&snap.default_locale).to_owned();
	let now = now_unix_ms();
	let expires_at_ms = now.saturating_add(ttl_seconds.saturating_mul(1_000));

	let secret = secret_override
		.map(ToOwned::to_owned)
		.or_else(|| std::env::var("LEPTOSKIT_CMS_PREVIEW_SECRET").ok())
		.unwrap_or_else(|| format!("local-dev-preview-secret:{}", snap.space));
	let payload = serde_json::json!({
		"k": key,
		"l": locale,
		"r": release,
		"exp": expires_at_ms,
		"nonce": now,
	});
	let payload_b64 =
		base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(payload.to_string().as_bytes());
	let signing_key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
	let sig = hmac::sign(&signing_key, payload_b64.as_bytes());
	let sig_b64 = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(sig.as_ref());
	let token = format!("{payload_b64}.{sig_b64}");

	let base = origin.trim_end_matches('/');
	let url = format!("{base}{studio_path}/preview/{token}?key={key}&locale={locale}");
	Ok(CmsPreviewLink {
		url,
		token,
		key: key.to_owned(),
		locale,
		release: release.map(ToOwned::to_owned),
		expires_at_ms,
		cache_control: "private, no-store".to_owned(),
		x_robots_tag: "noindex, nofollow".to_owned(),
	})
}

/// Lists all Content Releases in the store.
pub fn release_list(
	start_dir: &Path,
	store_override: Option<&Path>,
) -> Result<Vec<CmsReleaseRecord>> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let snap = load_store(&store_path, cms_config.as_ref())?;
	Ok(snap.releases)
}

/// Creates a new draft or scheduled Content Release.
pub fn release_create(
	start_dir: &Path,
	store_override: Option<&Path>,
	name: &str,
	scheduled_at: Option<&str>,
) -> Result<CmsReleaseRecord> {
	let trimmed = name.trim();
	ensure!(!trimmed.is_empty(), "release name must not be empty");
	if let Some(ts) = scheduled_at {
		chrono::DateTime::parse_from_rfc3339(ts)
			.with_context(|| format!("invalid RFC 3339 timestamp `{ts}`"))?;
	}
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	ensure!(
		!snap.releases.iter().any(|r| r.name == trimmed),
		"release `{trimmed}` already exists"
	);
	let id = format!("rel-{}", snap.releases.len() + 1);
	let record = CmsReleaseRecord {
		id,
		name: trimmed.to_owned(),
		status: if scheduled_at.is_some() {
			CmsReleaseStatus::Scheduled
		} else {
			CmsReleaseStatus::Draft
		},
		scheduled_at: scheduled_at.map(ToOwned::to_owned),
		created_at_ms: now_unix_ms(),
		published_at_ms: None,
		changes: Vec::new(),
	};
	snap.releases.push(record.clone());
	save_store(&store_path, &snap)?;
	Ok(record)
}

fn find_release_idx(snap: &CmsStoreSnapshot, selector: &str) -> Result<usize> {
	snap.releases
		.iter()
		.position(|r| r.id == selector || r.name == selector)
		.with_context(|| format!("CMS release `{selector}` not found"))
}

/// Stages a slot mutation into a draft/scheduled Content Release.
pub fn release_add(
	start_dir: &Path,
	store_override: Option<&Path>,
	selector: &str,
	key: &str,
	locale_opt: Option<&str>,
	value: CmsSlotValue,
) -> Result<CmsReleaseRecord> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	let locale = locale_opt.unwrap_or(&snap.default_locale).to_owned();
	let idx = find_release_idx(&snap, selector)?;
	ensure!(
		matches!(
			snap.releases[idx].status,
			CmsReleaseStatus::Draft | CmsReleaseStatus::Scheduled
		),
		"cannot modify release `{selector}` because it is already {:?}",
		snap.releases[idx].status
	);
	let change = CmsReleaseChange {
		key: key.to_owned(),
		locale: locale.clone(),
		etag: value.content_etag(),
		value,
		previous_published_revision: None,
	};
	if let Some(existing) = snap.releases[idx]
		.changes
		.iter_mut()
		.find(|c| c.key == key && c.locale == locale)
	{
		*existing = change;
	} else {
		snap.releases[idx].changes.push(change);
	}
	let updated = snap.releases[idx].clone();
	save_store(&store_path, &snap)?;
	Ok(updated)
}

/// Schedules a draft Content Release for a validated RFC 3339 timestamp.
pub fn release_schedule(
	start_dir: &Path,
	store_override: Option<&Path>,
	selector: &str,
	at_rfc3339: &str,
) -> Result<CmsReleaseRecord> {
	chrono::DateTime::parse_from_rfc3339(at_rfc3339)
		.with_context(|| format!("invalid RFC 3339 schedule timestamp `{at_rfc3339}`"))?;
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	let idx = find_release_idx(&snap, selector)?;
	ensure!(
		matches!(
			snap.releases[idx].status,
			CmsReleaseStatus::Draft | CmsReleaseStatus::Scheduled
		),
		"cannot schedule release `{selector}` in status {:?}",
		snap.releases[idx].status
	);
	snap.releases[idx].scheduled_at = Some(at_rfc3339.to_owned());
	snap.releases[idx].status = CmsReleaseStatus::Scheduled;
	let updated = snap.releases[idx].clone();
	save_store(&store_path, &snap)?;
	Ok(updated)
}

/// Atomically publishes every entry in a Content Release, checking workflow gates
/// across ALL staged entries BEFORE mutating any live revision.
pub fn release_publish(
	start_dir: &Path,
	store_override: Option<&Path>,
	selector: &str,
	actor: &CmsActor,
	review_approved: bool,
) -> Result<CmsReleaseRecord> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	let idx = find_release_idx(&snap, selector)?;
	ensure!(
		matches!(
			snap.releases[idx].status,
			CmsReleaseStatus::Draft | CmsReleaseStatus::Scheduled
		),
		"release `{selector}` is not publishable (status: {:?})",
		snap.releases[idx].status
	);
	ensure!(
		!snap.releases[idx].changes.is_empty(),
		"release `{selector}` has no staged changes to publish"
	);
	if actor.is_agent() && !snap.allow_agent_publish {
		bail!(
			"agent release publishing is disabled (`[cms.workflow].allow_agent_publish = false`)"
		);
	}
	if !review_approved {
		for change in &snap.releases[idx].changes {
			if let Some(prefix) = snap.review_prefix_for(&change.key) {
				bail!(
					"release `{selector}` includes `{}` matching `require_review_for` prefix \
					 `{prefix}`; pass `--review-approved` after editorial sign-off",
					change.key
				);
			}
		}
	}

	let now = now_unix_ms();
	let release_name = snap.releases[idx].name.clone();
	let mut staged = snap.releases[idx].changes.clone();
	for change in &mut staged {
		let item = snap.find_or_insert_item_mut(&change.key, &change.locale);
		change.previous_published_revision = item.published_revision;
		let next_rev = item.revisions.last().map_or(0, |r| r.revision) + 1;
		item.revisions.push(CmsRevisionRecord {
			revision: next_rev,
			status: CmsEntryStatus::Published,
			author: actor.clone(),
			created_at_ms: now,
			note: Some(format!("Content Release `{release_name}`")),
			value: change.value.clone(),
			etag: change.etag.clone(),
		});
		item.published_revision = Some(next_rev);
		item.draft = None;
	}
	snap.releases[idx].changes = staged;
	snap.releases[idx].status = CmsReleaseStatus::Published;
	snap.releases[idx].published_at_ms = Some(now);
	let updated = snap.releases[idx].clone();
	save_store(&store_path, &snap)?;
	Ok(updated)
}

/// Atomically rolls back every entry published by a Content Release.
pub fn release_rollback(
	start_dir: &Path,
	store_override: Option<&Path>,
	selector: &str,
	actor: &CmsActor,
) -> Result<CmsReleaseRecord> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	let idx = find_release_idx(&snap, selector)?;
	ensure!(
		snap.releases[idx].status == CmsReleaseStatus::Published,
		"release `{selector}` is not published (status: {:?})",
		snap.releases[idx].status
	);
	let now = now_unix_ms();
	let release_name = snap.releases[idx].name.clone();
	let changes = snap.releases[idx].changes.clone();
	for change in &changes {
		if let Some(row) = snap
			.items
			.iter_mut()
			.find(|r| r.key == change.key && r.locale == change.locale)
		{
			if let Some(prev_rev) = change.previous_published_revision {
				if let Some(prev) = row
					.item
					.revisions
					.iter()
					.find(|r| r.revision == prev_rev)
					.cloned()
				{
					let next_rev = row.item.revisions.last().map_or(0, |r| r.revision) + 1;
					row.item.revisions.push(CmsRevisionRecord {
						revision: next_rev,
						status: CmsEntryStatus::Published,
						author: actor.clone(),
						created_at_ms: now,
						note: Some(format!(
							"Rollback Content Release `{release_name}` -> r{prev_rev}"
						)),
						value: prev.value,
						etag: prev.etag,
					});
					row.item.published_revision = Some(next_rev);
				}
			} else {
				row.item.published_revision = None;
			}
		}
	}
	snap.releases[idx].status = CmsReleaseStatus::RolledBack;
	let updated = snap.releases[idx].clone();
	save_store(&store_path, &snap)?;
	Ok(updated)
}

/// Adds a validated, cycle-free `301` redirect to the CMS store.
pub fn redirect_add(
	start_dir: &Path,
	store_override: Option<&Path>,
	from: &str,
	to: &str,
) -> Result<std::collections::BTreeMap<String, String>> {
	ensure!(
		from.starts_with('/') && to.starts_with('/'),
		"redirect paths must start with `/` (got `{from}` -> `{to}`)"
	);
	ensure!(from != to, "redirect cannot point `{from}` to itself");
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	// Cycle detection across existing redirect chain.
	let mut cursor = to;
	let mut seen = BTreeSet::new();
	seen.insert(from);
	while let Some(next) = snap.redirects.routes.get(cursor) {
		if !seen.insert(next.as_str()) {
			bail!("redirect `{from}` -> `{to}` creates a redirect cycle");
		}
		cursor = next.as_str();
	}
	snap.redirects.routes.insert(from.to_owned(), to.to_owned());
	let table = snap.redirects.routes.clone();
	save_store(&store_path, &snap)?;
	Ok(table)
}

/// Removes a `301` redirect from the CMS store.
pub fn redirect_remove(
	start_dir: &Path,
	store_override: Option<&Path>,
	from: &str,
) -> Result<bool> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	let removed = snap.redirects.routes.remove(from).is_some();
	save_store(&store_path, &snap)?;
	Ok(removed)
}

/// Registers a media asset, rejecting SVG XSS vectors.
pub fn media_register(
	start_dir: &Path,
	store_override: Option<&Path>,
	id: &str,
	url: &str,
	alt: &str,
	mime_type: &str,
	byte_len: u64,
) -> Result<CmsMediaAsset> {
	let mime_lower = mime_type.trim().to_ascii_lowercase();
	let url_lower = url.trim().to_ascii_lowercase();
	ensure!(!id.trim().is_empty(), "media asset id must not be empty");
	ensure!(!url.trim().is_empty(), "media asset URL must not be empty");
	ensure!(
		mime_lower != "image/svg+xml"
			&& !Path::new(&url_lower)
				.extension()
				.is_some_and(|ext| ext.eq_ignore_ascii_case("svg")),
		"SVG uploads (`image/svg+xml`) are rejected for XSS safety; use avif, webp, png, or jpeg"
	);
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	let asset = CmsMediaAsset {
		id: id.trim().to_owned(),
		url: url.trim().to_owned(),
		alt: alt.to_owned(),
		mime_type: mime_lower,
		byte_len,
		sha256: None,
		created_at_ms: now_unix_ms(),
	};
	snap.media.retain(|m| m.id != asset.id);
	snap.media.push(asset.clone());
	save_store(&store_path, &snap)?;
	Ok(asset)
}

/// Removes a media asset only when no live, draft, or historical revision references its URL.
pub fn media_remove(
	start_dir: &Path,
	store_override: Option<&Path>,
	id: &str,
) -> Result<CmsMediaAsset> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	let idx = snap
		.media
		.iter()
		.position(|m| m.id == id)
		.with_context(|| format!("media asset `{id}` not found"))?;
	let target_url = snap.media[idx].url.clone();
	for row in &snap.items {
		let draft_refs = row
			.item
			.draft
			.as_ref()
			.is_some_and(|d| value_references_url(&d.value, &target_url));
		let history_refs = row
			.item
			.revisions
			.iter()
			.any(|r| value_references_url(&r.value, &target_url));
		if draft_refs || history_refs {
			bail!(
				"refusing to delete media `{id}` ({target_url}): still referenced by revision \
				 history of `{}` ({})",
				row.key,
				row.locale
			);
		}
	}
	let removed = snap.media.remove(idx);
	save_store(&store_path, &snap)?;
	Ok(removed)
}

fn value_references_url(value: &CmsSlotValue, url: &str) -> bool {
	match value {
		CmsSlotValue::Image(img) => img.url == url || img.variants.values().any(|v| v == url),
		CmsSlotValue::Text(s) | CmsSlotValue::Json(s) => s.contains(url),
		CmsSlotValue::RichText(rt) => serde_json::to_string(rt).is_ok_and(|s| s.contains(url)),
		CmsSlotValue::Canvas(c) => serde_json::to_string(c).is_ok_and(|s| s.contains(url)),
	}
}

/// Promotes published entries from `from_store` to `to_store` with optional key filtering and `--dry-run`.
pub fn promote_stores(
	from_store: &Path,
	to_store: &Path,
	keys: &[String],
	actor: &CmsActor,
	dry_run: bool,
) -> Result<Vec<CmsPromoteDiffItem>> {
	let src = load_store(from_store, None)?;
	let mut dst = load_store(to_store, None)?;
	let now = now_unix_ms();
	let mut diff = Vec::new();

	for row in &src.items {
		if !keys.is_empty() && !keys.iter().any(|k| k == &row.key) {
			continue;
		}
		let Some(pub_rev) = row.item.published_revision else {
			continue;
		};
		let Some(published) = row.item.revisions.iter().find(|r| r.revision == pub_rev) else {
			continue;
		};
		let target_prev = dst
			.items
			.iter()
			.find(|r| r.key == row.key && r.locale == row.locale)
			.and_then(|r| r.item.published_revision);

		if !dry_run {
			let dst_item = dst.find_or_insert_item_mut(&row.key, &row.locale);
			let next_rev = dst_item.revisions.last().map_or(0, |r| r.revision) + 1;
			dst_item.revisions.push(CmsRevisionRecord {
				revision: next_rev,
				status: CmsEntryStatus::Published,
				author: actor.clone(),
				created_at_ms: now,
				note: Some(format!("Promoted from {}", from_store.display())),
				value: published.value.clone(),
				etag: published.etag.clone(),
			});
			dst_item.published_revision = Some(next_rev);
			dst_item.draft = None;
		}

		diff.push(CmsPromoteDiffItem {
			key: row.key.clone(),
			locale: row.locale.clone(),
			source_revision: published.revision,
			source_etag: published.etag.clone(),
			target_previous_revision: target_prev,
			applied: !dry_run,
		});
	}

	if !dry_run {
		save_store(to_store, &dst)?;
	}
	Ok(diff)
}

/// Adds a CMS site or legal-pages starter to `leptoskit.toml`, initializes the
/// local store with a starter entry, and writes typed `src/cms_slots.rs`.
#[allow(clippy::too_many_arguments)]
pub fn add_cms_starter(
	start_dir: &Path,
	kind: CmsStarterKind,
	mount: Option<&str>,
	subdomain: Option<&str>,
	domain: Option<&str>,
	force: bool,
) -> Result<CmsAddOutcome> {
	let placements = usize::from(mount.is_some())
		+ usize::from(subdomain.is_some())
		+ usize::from(domain.is_some());
	ensure!(
		placements <= 1,
		"specify at most one of `--mount`, `--subdomain`, or `--domain`"
	);

	let config_path = start_dir.join(leptoskit_config::CONFIG_FILE);
	ensure!(
		config_path.is_file(),
		"no `{}` found in {} (run `lk new` first)",
		leptoskit_config::CONFIG_FILE,
		start_dir.display()
	);

	let existing = std::fs::read_to_string(&config_path)?;
	let mut updated = existing.clone();
	if !updated.contains("[cms]") {
		updated.push_str(
			"\n[cms]\nenabled = true\nmode = \"auto\"\nlocales = [\"en\"]\ndefault_locale = \
			 \"en\"\nstrict_keys = true\n\n[cms.workflow]\nrequire_review_for = \
			 [\"privacy-policy\", \"terms-of-use\"]\nallow_agent_publish = false\n",
		);
	}

	if kind != CmsStarterKind::Legal {
		let slug = kind.slug();
		let header = format!("[cms.sites.{slug}]");
		if !updated.contains(&header) {
			use std::fmt::Write as _;

			let placement_line = if let Some(d) = domain {
				format!("domain = \"{d}\"")
			} else if let Some(sub) = subdomain {
				format!("subdomain = \"{sub}\"")
			} else {
				let path = mount.unwrap_or(match kind {
					CmsStarterKind::Blog => "/blog",
					CmsStarterKind::Docs => "/docs",
					CmsStarterKind::Changelog => "/changelog",
					CmsStarterKind::Landing => "/landing",
					CmsStarterKind::Portfolio => "/portfolio",
					CmsStarterKind::Legal => "/legal",
				});
				format!("mount = \"{path}\"")
			};
			let _ = write!(
				updated,
				"\n{header}\n{placement_line}\ntemplate = \"{slug}\"\ntheme = \
				 \"inherit\"\nog_cards = true\nrss = true\nsitemap = true\nllms_txt = true\n"
			);
		}
	}

	// Validate resulting leptoskit.toml BEFORE writing it to disk!
	LeptoskitConfig::from_toml(&updated, start_dir)
		.context("generated `[cms]` configuration failed leptoskit.toml validation")?;
	std::fs::write(&config_path, &updated)?;

	let starter_key = match kind {
		CmsStarterKind::Legal => "legal.privacy-policy",
		other => match other {
			CmsStarterKind::Blog => "blog.welcome",
			CmsStarterKind::Docs => "docs.getting-started",
			CmsStarterKind::Changelog => "changelog.latest",
			CmsStarterKind::Landing => "landing.hero",
			CmsStarterKind::Portfolio => "portfolio.intro",
			CmsStarterKind::Legal => "legal.privacy-policy",
		},
	};
	let _ = set_slot(
		start_dir,
		None,
		&SetSlotRequest {
			key: starter_key.to_owned(),
			locale: None,
			value: CmsSlotValue::Text(format!("Welcome to {}", kind.slug())),
			draft_only: true,
			actor: CmsActor::System,
			review_approved: false,
			note: Some(format!("Scaffolded by `lk cms add {}`", kind.slug())),
		},
	)?;

	let slots_path = start_dir.join("src").join("cms_slots.rs");
	let wrote_slots = if !slots_path.exists() || force {
		if let Some(parent) = slots_path.parent() {
			std::fs::create_dir_all(parent)?;
		}
		std::fs::write(&slots_path, starter_slots_rs(kind))?;
		Some(slots_path.display().to_string())
	} else {
		None
	};

	let (_root, store_path, _, _) = resolve_context(start_dir, None);
	Ok(CmsAddOutcome {
		kind: kind.slug().to_owned(),
		config_path: config_path.display().to_string(),
		store_path: store_path.display().to_string(),
		slots_file: wrote_slots,
	})
}

fn starter_slots_rs(kind: CmsStarterKind) -> String {
	match kind {
		CmsStarterKind::Legal => r#"//! Typed CMS slots scaffolded by `lk cms add legal`.

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
pub enum LegalSlots {
	#[cms(key = "legal.privacy-policy", fallback = "Privacy policy coming soon.")]
	PrivacyPolicy,
	#[cms(key = "legal.terms-of-use", fallback = "Terms of use coming soon.")]
	TermsOfUse,
}
"#
		.to_owned(),
		other => format!(
			r#"//! Typed CMS slots scaffolded by `lk cms add {slug}`.

#[derive(Clone, Copy, Debug, PartialEq, Eq, cms::Slots)]
pub enum SiteSlots {{
	#[cms(key = "{slug}.hero-title", fallback = "Welcome to {slug}")]
	HeroTitle,
	#[cms(key = "{slug}.hero-image", fallback = "/assets/hero.webp")]
	HeroImage,
}}
"#,
			slug = other.slug()
		),
	}
}

/// Computes the local or remote CMS Studio URL from `leptoskit.toml`.
#[must_use]
pub fn studio_url(start_dir: &Path, origin_override: Option<&str>) -> String {
	let (_root, _store, cms_cfg, _errs) = resolve_context(start_dir, None);
	let studio_path = cms_cfg
		.as_ref()
		.map_or("/_leptoskit/cms", |c| c.studio_path.as_str());
	let base = origin_override
		.unwrap_or("http://127.0.0.1:3000")
		.trim_end_matches('/');
	format!("{base}{studio_path}")
}

/// Dispatches `lk cms release <subcommand>`.
pub fn run_release_cmd(cwd: &Path, command: CmsReleaseCommand) -> Result<()> {
	match command {
		CmsReleaseCommand::List { store, json } => {
			let releases = release_list(cwd, store.as_deref())?;
			if json {
				println!("{}", serde_json::to_string_pretty(&releases)?);
			} else if releases.is_empty() {
				println!("No CMS releases created yet.");
			} else {
				for rel in releases {
					println!(
						"{}\t{}\t{:?}\tchanges={}\tscheduled={}",
						rel.id,
						rel.name,
						rel.status,
						rel.changes.len(),
						rel.scheduled_at.as_deref().unwrap_or("-")
					);
				}
			}
			Ok(())
		}
		CmsReleaseCommand::Create {
			name,
			scheduled_at,
			store,
			json,
		} => {
			let rel = release_create(cwd, store.as_deref(), &name, scheduled_at.as_deref())?;
			if json {
				println!("{}", serde_json::to_string_pretty(&rel)?);
			} else {
				println!(
					"Created release `{}` ({}) [{:?}]",
					rel.name, rel.id, rel.status
				);
			}
			Ok(())
		}
		CmsReleaseCommand::Add {
			release,
			key,
			value,
			kind,
			alt,
			locale,
			store,
			json,
		} => {
			let parsed = CmsSlotValue::from_input(kind, &value, alt.as_deref())?;
			let rel = release_add(
				cwd,
				store.as_deref(),
				&release,
				&key,
				locale.as_deref(),
				parsed,
			)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&rel)?);
			} else {
				println!(
					"Staged `{key}` in release `{}` ({} change(s))",
					rel.name,
					rel.changes.len()
				);
			}
			Ok(())
		}
		CmsReleaseCommand::Schedule {
			release,
			at,
			store,
			json,
		} => {
			let rel = release_schedule(cwd, store.as_deref(), &release, &at)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&rel)?);
			} else {
				println!("Scheduled release `{}` for `{at}`", rel.name);
			}
			Ok(())
		}
		CmsReleaseCommand::Publish {
			release,
			agent,
			review_approved,
			store,
			json,
		} => {
			let actor = super::actor_from_flag(agent);
			let rel = release_publish(cwd, store.as_deref(), &release, &actor, review_approved)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&rel)?);
			} else {
				println!(
					"Published release `{}` atomically ({} change(s))",
					rel.name,
					rel.changes.len()
				);
			}
			Ok(())
		}
		CmsReleaseCommand::Rollback {
			release,
			store,
			json,
		} => {
			let actor = super::actor_from_flag(None);
			let rel = release_rollback(cwd, store.as_deref(), &release, &actor)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&rel)?);
			} else {
				println!("Rolled back release `{}` atomically", rel.name);
			}
			Ok(())
		}
	}
}

/// Dispatches `lk cms redirect <subcommand>`.
pub fn run_redirect_cmd(cwd: &Path, command: CmsRedirectCommand) -> Result<()> {
	match command {
		CmsRedirectCommand::List { store, json } => {
			let (_root, store_path, cms_cfg, _) = resolve_context(cwd, store.as_deref());
			let snap = load_store(&store_path, cms_cfg.as_ref())?;
			if json {
				println!("{}", serde_json::to_string_pretty(&snap.redirects.routes)?);
			} else if snap.redirects.routes.is_empty() {
				println!("No CMS redirects configured.");
			} else {
				for (from, to) in snap.redirects.routes {
					println!("{from} -> {to} (301)");
				}
			}
			Ok(())
		}
		CmsRedirectCommand::Add {
			from,
			to,
			store,
			json,
		} => {
			let table = redirect_add(cwd, store.as_deref(), &from, &to)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&table)?);
			} else {
				println!("Added 301 redirect: {from} -> {to}");
			}
			Ok(())
		}
		CmsRedirectCommand::Remove { from, store, json } => {
			let removed = redirect_remove(cwd, store.as_deref(), &from)?;
			if json {
				println!(
					"{}",
					serde_json::json!({ "from": from, "removed": removed })
				);
			} else if removed {
				println!("Removed redirect for {from}");
			} else {
				println!("No redirect found for {from}");
			}
			Ok(())
		}
	}
}

/// Dispatches `lk cms media <subcommand>`.
pub fn run_media_cmd(cwd: &Path, command: CmsMediaCommand) -> Result<()> {
	match command {
		CmsMediaCommand::List { store, json } => {
			let (_root, store_path, cms_cfg, _) = resolve_context(cwd, store.as_deref());
			let snap = load_store(&store_path, cms_cfg.as_ref())?;
			if json {
				println!("{}", serde_json::to_string_pretty(&snap.media)?);
			} else if snap.media.is_empty() {
				println!("No CMS media assets registered.");
			} else {
				for asset in snap.media {
					println!(
						"{}\t{}\t{}\t{}B",
						asset.id, asset.mime_type, asset.url, asset.byte_len
					);
				}
			}
			Ok(())
		}
		CmsMediaCommand::Register {
			id,
			url,
			alt,
			mime_type,
			bytes,
			store,
			json,
		} => {
			let asset = media_register(cwd, store.as_deref(), &id, &url, &alt, &mime_type, bytes)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&asset)?);
			} else {
				println!("Registered media asset `{}` -> {}", asset.id, asset.url);
			}
			Ok(())
		}
		CmsMediaCommand::Remove { id, store, json } => {
			let removed = media_remove(cwd, store.as_deref(), &id)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&removed)?);
			} else {
				println!("Removed unreferenced media asset `{}`", removed.id);
			}
			Ok(())
		}
	}
}

/// Dispatches `lk cms schema <subcommand>`.
pub fn run_schema_cmd(cwd: &Path, command: CmsSchemaCommand) -> Result<()> {
	match command {
		CmsSchemaCommand::Check { path, store, json } => {
			let target = path.as_deref().unwrap_or(cwd);
			super::cmd_audit(target, store.as_deref(), json, false)
		}
		CmsSchemaCommand::Export { path, out } => {
			let target = path.as_deref().unwrap_or(cwd);
			let report = audit_project_cms(target, None)?;
			let json = serde_json::to_string_pretty(&report.slots)?;
			match out {
				Some(dest) => {
					if let Some(parent) = dest.parent()
						&& !parent.as_os_str().is_empty()
					{
						std::fs::create_dir_all(parent)?;
					}
					std::fs::write(&dest, format!("{json}\n"))?;
					println!(
						"Exported {} CMS slot schema(s) to {}",
						report.slots.len(),
						dest.display()
					);
				}
				None => println!("{json}"),
			}
			Ok(())
		}
	}
}
