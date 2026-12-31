//! Local CMS CLI operations (`lk cms`) and portable file-store engine.
//!
//! Operates on the same atomic JSON store schema (`.leptoskit/cms-store.json`)
//! consumed by `leptoskit_cms::FileCmsOrigin`, enforcing `[cms.workflow]`
//! editorial gates (`allow_agent_publish`, `require_review_for`), immutable
//! revisions, instant rollback, locale fallback, and static `leptoskit_lint`
//! slot audits (`cms_no_raw_key`, `cms_unused_slot`, `cms_deprecated_slot`,
//! `cms_missing_fallback`, plus orphaned store key detection).

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use anyhow::Context;
use anyhow::Result;
use anyhow::bail;
use clap::Subcommand;
use clap::ValueEnum;
use leptoskit_config::CmsConfig;
use leptoskit_config::LeptoskitConfig;
use leptoskit_config::LintLevel;
use leptoskit_lint::CmsSlotInventory;
use leptoskit_lint::Rule;
use leptoskit_lint::discover_cms_slots;
use leptoskit_lint::lint_paths;
use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;

mod advanced;
pub use advanced::*;

/// Default relative path to the local CMS content store inside a project.
pub const DEFAULT_STORE_REL_PATH: &str = ".leptoskit/cms-store.json";

/// `leptoskit cms` subcommands.
#[derive(Debug, Subcommand)]
pub enum CmsCommand {
	/// Initializes the local CMS store (`.leptoskit/cms-store.json`) using
	/// `[cms]` settings from `leptoskit.toml`.
	Init {
		/// Override the CMS store file path.
		#[arg(long)]
		store: Option<PathBuf>,
		/// Override the space identifier stored in the file.
		#[arg(long)]
		space: Option<String>,
		/// Overwrite an existing store file.
		#[arg(long)]
		force: bool,
	},
	/// Audits `[cms]` config, typed `#[derive(cms::Slots)]` declarations,
	/// static CMS lint rules, and orphaned store keys before deploy.
	Audit {
		/// Project directory or source path to audit (defaults to current directory).
		#[arg(long)]
		path: Option<PathBuf>,
		/// Override the CMS store file path checked for orphaned keys.
		#[arg(long)]
		store: Option<PathBuf>,
		/// Emit a machine-readable JSON audit report.
		#[arg(long)]
		json: bool,
		/// Exit non-zero when any CMS warning is reported.
		#[arg(long)]
		deny_warnings: bool,
	},
	/// Lists published entries and pending drafts in the CMS store.
	List {
		/// Override the CMS store file path.
		#[arg(long)]
		store: Option<PathBuf>,
		/// Filter entries by locale (for example `en`).
		#[arg(long)]
		locale: Option<String>,
		/// Emit JSON instead of a table.
		#[arg(long)]
		json: bool,
	},
	/// Reads one CMS entry (with default-locale fallback and revision history).
	Get {
		/// Stable slot or entry key (for example `about.office-photo`).
		key: String,
		/// Locale to read (defaults to `[cms].default_locale` or `en`).
		#[arg(long)]
		locale: Option<String>,
		/// Override the CMS store file path.
		#[arg(long)]
		store: Option<PathBuf>,
		/// Emit JSON output.
		#[arg(long)]
		json: bool,
	},
	/// Sets a CMS slot value as a live published revision or a draft, enforcing
	/// `[cms.workflow]` review and agent-publish gates.
	Set {
		/// Stable slot or entry key.
		key: String,
		/// Content payload (plain text, Markdown for `rich-text`, URL for `image`,
		/// or JSON object/value for `json`).
		value: String,
		/// Payload kind.
		#[arg(long, value_enum, default_value_t = SlotValueKind::Text)]
		kind: SlotValueKind,
		/// Accessible alt text when `--kind image` is used.
		#[arg(long)]
		alt: Option<String>,
		/// Locale to write (defaults to `[cms].default_locale` or `en`).
		#[arg(long)]
		locale: Option<String>,
		/// Save as a draft without modifying the live published revision.
		#[arg(long)]
		draft: bool,
		/// Act as an AI agent token (enforces `[cms.workflow].allow_agent_publish`).
		#[arg(long, value_name = "TOKEN_ID")]
		agent: Option<String>,
		/// Record explicit human reviewer approval for `require_review_for` keys.
		#[arg(long)]
		review_approved: bool,
		/// Optional editorial revision note.
		#[arg(long)]
		note: Option<String>,
		/// Override the CMS store file path.
		#[arg(long)]
		store: Option<PathBuf>,
		/// Emit JSON output.
		#[arg(long)]
		json: bool,
	},
	/// Promotes an existing draft for `<key>` to live published status,
	/// enforcing `[cms.workflow]` review and agent-publish gates.
	Publish {
		/// Stable slot or entry key.
		key: String,
		/// Locale to publish (defaults to `[cms].default_locale` or `en`).
		#[arg(long)]
		locale: Option<String>,
		/// Act as an AI agent token (refused when `allow_agent_publish = false`).
		#[arg(long, value_name = "TOKEN_ID")]
		agent: Option<String>,
		/// Record explicit human reviewer approval for `require_review_for` keys.
		#[arg(long)]
		review_approved: bool,
		/// Optional publish note.
		#[arg(long)]
		note: Option<String>,
		/// Override the CMS store file path.
		#[arg(long)]
		store: Option<PathBuf>,
		/// Emit JSON output.
		#[arg(long)]
		json: bool,
	},
	/// Atomically rolls `<key>` back to an earlier immutable revision number.
	Rollback {
		/// Stable slot or entry key.
		key: String,
		/// Target revision number (`1`, `2`, ...).
		#[arg(long)]
		revision: u64,
		/// Locale to roll back (defaults to `[cms].default_locale` or `en`).
		#[arg(long)]
		locale: Option<String>,
		/// Override the CMS store file path.
		#[arg(long)]
		store: Option<PathBuf>,
		/// Emit JSON output.
		#[arg(long)]
		json: bool,
	},
	/// Exports the CMS store snapshot JSON to stdout or `--out <path>`.
	Export {
		/// Output file path (prints to stdout when omitted).
		#[arg(long)]
		out: Option<PathBuf>,
		/// Override the CMS store file path.
		#[arg(long)]
		store: Option<PathBuf>,
	},
	/// Imports a portable CMS store snapshot JSON atomically.
	Import {
		/// Source JSON file to import.
		file: PathBuf,
		/// Override the target CMS store file path.
		#[arg(long)]
		store: Option<PathBuf>,
	},
	/// Adds a CMS site (`blog`, `docs`, `changelog`, `landing`, `portfolio`) or
	/// `legal` starter to `leptoskit.toml` and scaffolds typed slot enums.
	Add {
		/// Starter kind to add.
		#[arg(value_enum)]
		kind: CmsStarterKind,
		/// Mount the site on a subpath of the app origin (for example `/blog`).
		#[arg(long)]
		mount: Option<String>,
		/// Serve the site on a subdomain (for example `blog`).
		#[arg(long)]
		subdomain: Option<String>,
		/// Serve the site on a dedicated domain (for example `blog.example.com`).
		#[arg(long)]
		domain: Option<String>,
		/// Overwrite existing `src/cms_slots.rs`.
		#[arg(long)]
		force: bool,
		/// Emit JSON output.
		#[arg(long)]
		json: bool,
	},
	/// Creates a structured collection document (`<collection>.<slug>`).
	Create {
		/// Collection slug (for example `posts`).
		collection: String,
		/// Entry slug (for example `launch-day`).
		slug: String,
		/// Document title.
		#[arg(long)]
		title: String,
		/// Document body (Markdown or plain text).
		#[arg(long, default_value = "")]
		body: String,
		/// Locale to write.
		#[arg(long)]
		locale: Option<String>,
		/// Save as a draft without publishing live.
		#[arg(long)]
		draft: bool,
		/// Act as an AI agent token.
		#[arg(long, value_name = "TOKEN_ID")]
		agent: Option<String>,
		/// Confirm editorial review approval.
		#[arg(long)]
		review_approved: bool,
		/// Optional editorial note.
		#[arg(long)]
		note: Option<String>,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Updates an existing CMS entry (fails if the key does not exist yet).
	Update {
		/// Existing slot or collection entry key.
		key: String,
		/// Updated content payload.
		value: String,
		#[arg(long, value_enum, default_value_t = SlotValueKind::Text)]
		kind: SlotValueKind,
		#[arg(long)]
		alt: Option<String>,
		#[arg(long)]
		locale: Option<String>,
		#[arg(long)]
		draft: bool,
		#[arg(long, value_name = "TOKEN_ID")]
		agent: Option<String>,
		#[arg(long)]
		review_approved: bool,
		#[arg(long)]
		note: Option<String>,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Unpublishes an entry while retaining its immutable revision history.
	Unpublish {
		/// Entry key to unpublish.
		key: String,
		#[arg(long)]
		locale: Option<String>,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Prints immutable revision history for one CMS entry.
	History {
		/// Entry key to inspect.
		key: String,
		#[arg(long)]
		locale: Option<String>,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Shows the diff between live content and a pending draft (or two revisions).
	Diff {
		/// Entry key to diff.
		key: String,
		#[arg(long)]
		locale: Option<String>,
		/// Base revision number (defaults to current live revision).
		#[arg(long)]
		from_revision: Option<u64>,
		/// Target revision number (defaults to pending draft).
		#[arg(long)]
		to_revision: Option<u64>,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Mints a time-limited HMAC-SHA256 signed preview URL (`no-store`, `noindex`).
	Preview {
		/// Entry key to preview.
		key: String,
		#[arg(long)]
		locale: Option<String>,
		/// Optional Content Release name or ID.
		#[arg(long)]
		release: Option<String>,
		/// Target site origin (defaults to `http://127.0.0.1:3000`).
		#[arg(long, default_value = "http://127.0.0.1:3000")]
		origin: String,
		/// Link TTL in seconds (`60..=86400`).
		#[arg(long, default_value_t = 3600)]
		ttl_seconds: u64,
		#[arg(long)]
		store: Option<PathBuf>,
		#[arg(long)]
		json: bool,
	},
	/// Manages atomic multi-entry Content Releases and scheduled publishing.
	Release {
		#[command(subcommand)]
		command: CmsReleaseCommand,
	},
	/// Manages `301` slug-rename redirects with cycle detection.
	Redirect {
		#[command(subcommand)]
		command: CmsRedirectCommand,
	},
	/// Manages CMS media assets (SVG XSS rejection and revision-safe GC).
	Media {
		#[command(subcommand)]
		command: CmsMediaCommand,
	},
	/// Promotes published entries from one CMS store/environment snapshot to another.
	Promote {
		/// Source store JSON file (for example staging snapshot).
		#[arg(long)]
		from: PathBuf,
		/// Target store JSON file (defaults to current project store).
		#[arg(long)]
		to: Option<PathBuf>,
		/// Limit promotion to specific key(s); repeatable.
		#[arg(long = "key")]
		keys: Vec<String>,
		/// Preview changes without writing to the target store.
		#[arg(long)]
		dry_run: bool,
		#[arg(long)]
		json: bool,
	},
	/// Checks or exports discovered typed `#[derive(cms::Slots)]` schemas.
	Schema {
		#[command(subcommand)]
		command: CmsSchemaCommand,
	},
	/// Prints the configured CMS Studio URL (`[cms].studio_path`).
	Studio {
		/// Base app origin (defaults to `http://127.0.0.1:3000`).
		#[arg(long)]
		url: Option<String>,
		/// Print the URL without attempting to launch a browser.
		#[arg(long)]
		print: bool,
	},
}

/// CLI payload kind selector for `lk cms set`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum SlotValueKind {
	/// Plain text string.
	Text,
	/// Canvist-compatible rich text parsed from Markdown.
	RichText,
	/// Responsive media image URL + alt text.
	Image,
	/// Structured JSON payload.
	Json,
}

/// Media reference matching `leptoskit_cms::MediaRef`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsMediaRef {
	pub url: String,
	pub alt: String,
	pub width: Option<u32>,
	pub height: Option<u32>,
	#[serde(default)]
	pub variants: BTreeMap<String, String>,
	#[serde(default)]
	pub sha256: Option<String>,
}

/// Inline text run matching `leptoskit_cms::TextRun`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsTextRun {
	pub text: String,
	#[serde(default)]
	pub bold: bool,
	#[serde(default)]
	pub italic: bool,
	#[serde(default)]
	pub code: bool,
	#[serde(default)]
	pub href: Option<String>,
}

/// Rich-text block matching `leptoskit_cms::RichBlock`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmsRichBlock {
	Heading { level: u8, text: String },
	Paragraph { runs: Vec<CmsTextRun> },
	List { ordered: bool, items: Vec<String> },
	Callout { tone: String, body: String },
	Image(CmsMediaRef),
	CodeBlock { language: String, code: String },
	Unknown { kind: String, payload_json: String },
}

/// Rich-text document matching `leptoskit_cms::RichText`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsRichText {
	#[serde(default = "default_schema_version")]
	pub schema_version: u32,
	pub blocks: Vec<CmsRichBlock>,
}

const fn default_schema_version() -> u32 {
	1
}

/// Canvas layer matching `leptoskit_cms::CanvasLayer`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmsCanvasLayer {
	Text {
		x: i32,
		y: i32,
		content: String,
		font_size: u16,
		color: String,
	},
	Image {
		x: i32,
		y: i32,
		width: u32,
		height: u32,
		media: CmsMediaRef,
	},
	Rect {
		x: i32,
		y: i32,
		width: u32,
		height: u32,
		fill: String,
		radius: u16,
	},
}

/// Visual canvas scene matching `leptoskit_cms::CanvasScene`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsCanvasScene {
	pub width: u32,
	pub height: u32,
	pub background: String,
	pub layers: Vec<CmsCanvasLayer>,
}

/// Slot payload matching `leptoskit_cms::SlotValue`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmsSlotValue {
	Text(String),
	RichText(CmsRichText),
	Image(CmsMediaRef),
	Json(String),
	Canvas(CmsCanvasScene),
}

impl CmsSlotValue {
	/// Builds a deterministic SHA-256 `ETag` matching `leptoskit_cms::SlotValue::content_etag`.
	#[must_use]
	pub fn content_etag(&self) -> String {
		let bytes = serde_json::to_vec(self).unwrap_or_default();
		let digest = Sha256::digest(&bytes);
		format!("\"{}\"", hex::encode(&digest[..16]))
	}

	/// Builds a typed slot value from raw CLI / MCP text inputs.
	///
	/// # Errors
	///
	/// Returns an error if `kind` is `Json` and `raw` is not valid JSON, or if
	/// `kind` is `Image` and `raw` is empty.
	pub fn from_input(kind: SlotValueKind, raw: &str, alt: Option<&str>) -> Result<Self> {
		match kind {
			SlotValueKind::Text => Ok(Self::Text(raw.to_owned())),
			SlotValueKind::RichText => Ok(Self::RichText(markdown_to_rich_text(raw))),
			SlotValueKind::Image => {
				if raw.trim().is_empty() {
					bail!("image slot URL must not be empty");
				}
				Ok(Self::Image(CmsMediaRef {
					url: raw.trim().to_owned(),
					alt: alt.unwrap_or_default().to_owned(),
					width: None,
					height: None,
					variants: BTreeMap::new(),
					sha256: None,
				}))
			}
			SlotValueKind::Json => {
				let parsed: serde_json::Value =
					serde_json::from_str(raw).context("invalid JSON payload for `--kind json`")?;
				Ok(Self::Json(serde_json::to_string(&parsed)?))
			}
		}
	}
}

/// Editorial status matching `leptoskit_cms::EntryStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmsEntryStatus {
	Draft,
	InReview,
	Published,
	Archived,
}

/// Actor principal matching `leptoskit_cms::Actor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CmsActor {
	Human { id: String },
	Agent { token_id: String },
	System,
}

impl CmsActor {
	#[must_use]
	pub const fn is_agent(&self) -> bool {
		matches!(self, Self::Agent { .. })
	}
}

/// Immutable audit revision matching `leptoskit_cms::RevisionRecord`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsRevisionRecord {
	pub revision: u64,
	pub status: CmsEntryStatus,
	pub author: CmsActor,
	pub created_at_ms: u64,
	pub note: Option<String>,
	pub value: CmsSlotValue,
	pub etag: String,
}

/// Stored item matching `leptoskit_cms`'s persisted `StoredItem`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsStoredItem {
	pub published_revision: Option<u64>,
	pub draft: Option<CmsRevisionRecord>,
	pub revisions: Vec<CmsRevisionRecord>,
	pub schema_version: u32,
}

/// Persisted `(key, locale)` row matching `leptoskit_cms::PersistedItem`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsPersistedItem {
	pub key: String,
	pub locale: String,
	pub item: CmsStoredItem,
}

/// Redirect table matching `leptoskit_cms::RedirectTable`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsRedirectTable {
	#[serde(default)]
	pub routes: BTreeMap<String, String>,
}

/// Portable store snapshot matching `leptoskit_cms::FileCmsOrigin`'s exact JSON schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsStoreSnapshot {
	pub space: String,
	pub env: String,
	pub default_locale: String,
	pub require_review_for: Vec<String>,
	pub allow_agent_publish: bool,
	pub items: Vec<CmsPersistedItem>,
	#[serde(default)]
	pub redirects: CmsRedirectTable,
	#[serde(default)]
	pub releases: Vec<CmsReleaseRecord>,
	#[serde(default)]
	pub media: Vec<CmsMediaAsset>,
}

impl CmsStoreSnapshot {
	/// Builds an empty store seeded from `[cms]` in `leptoskit.toml`.
	#[must_use]
	pub fn from_config(config: &CmsConfig) -> Self {
		Self {
			space: config
				.space
				.as_ref()
				.map_or_else(|| "default".to_owned(), ToString::to_string),
			env: "production".to_owned(),
			default_locale: config.default_locale.clone(),
			require_review_for: config.workflow.require_review_for.clone(),
			allow_agent_publish: config.workflow.allow_agent_publish,
			items: Vec::new(),
			redirects: CmsRedirectTable::default(),
			releases: Vec::new(),
			media: Vec::new(),
		}
	}

	fn apply_config_workflow(&mut self, config: &CmsConfig) {
		self.default_locale.clone_from(&config.default_locale);
		self.require_review_for
			.clone_from(&config.workflow.require_review_for);
		self.allow_agent_publish = config.workflow.allow_agent_publish;
		if let Some(space) = &config.space {
			self.space = space.to_string();
		}
	}

	fn find_item(&self, key: &str, locale: &str) -> Option<&CmsPersistedItem> {
		self.items
			.iter()
			.find(|row| row.key == key && row.locale == locale)
	}

	pub(crate) fn find_or_insert_item_mut(
		&mut self,
		key: &str,
		locale: &str,
	) -> &mut CmsStoredItem {
		if let Some(idx) = self
			.items
			.iter()
			.position(|row| row.key == key && row.locale == locale)
		{
			return &mut self.items[idx].item;
		}
		self.items.push(CmsPersistedItem {
			key: key.to_owned(),
			locale: locale.to_owned(),
			item: CmsStoredItem {
				published_revision: None,
				draft: None,
				revisions: Vec::new(),
				schema_version: 1,
			},
		});
		let last = self.items.len() - 1;
		&mut self.items[last].item
	}

	pub(crate) fn review_prefix_for<'a>(&'a self, key: &str) -> Option<&'a str> {
		self.require_review_for.iter().find_map(|prefix| {
			let matches = key == prefix
				|| key.starts_with(&format!("{prefix}."))
				|| key.starts_with(&format!("{prefix}:"))
				|| key.starts_with(&format!("{prefix}/"));
			matches.then_some(prefix.as_str())
		})
	}
}

/// Summary of one stored entry returned by `list_entries`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsListEntry {
	pub key: String,
	pub locale: String,
	pub published_revision: Option<u64>,
	pub has_draft: bool,
	pub draft_status: Option<CmsEntryStatus>,
	pub total_revisions: usize,
	pub etag: Option<String>,
}

/// Detailed view of one entry returned by `get_entry`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsEntryView {
	pub key: String,
	pub requested_locale: String,
	pub resolved_locale: String,
	pub published: Option<CmsRevisionRecord>,
	pub draft: Option<CmsRevisionRecord>,
	pub revision_count: usize,
}

/// Outcome of a `set` or `publish` mutation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsMutationOutcome {
	pub key: String,
	pub locale: String,
	pub status: CmsEntryStatus,
	pub revision: u64,
	pub etag: String,
	pub published: bool,
	pub review_required_reason: Option<String>,
}

/// One CMS lint diagnostic serialized in `lk cms audit --json` / MCP `cms_audit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CmsAuditDiagnostic {
	pub rule: String,
	pub level: String,
	pub path: String,
	pub line: usize,
	pub column: usize,
	pub message: String,
}

/// Complete static + store audit report returned by `audit_project_cms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CmsAuditReport {
	pub root: String,
	pub config_present: bool,
	pub config_errors: Vec<String>,
	pub strict_keys: bool,
	pub allow_agent_publish: bool,
	pub require_review_for: Vec<String>,
	pub slots: Vec<CmsSlotInventory>,
	pub diagnostics: Vec<CmsAuditDiagnostic>,
	pub orphaned_store_keys: Vec<String>,
	pub error_count: usize,
	pub warning_count: usize,
}

/// Inputs for writing a slot via CLI or MCP.
#[derive(Debug, Clone)]
pub struct SetSlotRequest {
	pub key: String,
	pub locale: Option<String>,
	pub value: CmsSlotValue,
	pub draft_only: bool,
	pub actor: CmsActor,
	pub review_approved: bool,
	pub note: Option<String>,
}

/// Dispatches `lk cms <subcommand>`.
///
/// # Errors
///
/// Returns an error when configuration, linting, workflow policy, or store I/O
/// fails.
pub fn run(command: CmsCommand) -> Result<()> {
	let cwd = std::env::current_dir().context("could not determine current working directory")?;
	match command {
		CmsCommand::Init {
			store,
			space,
			force,
		} => cmd_init(&cwd, store.as_deref(), space.as_deref(), force),
		CmsCommand::Audit {
			path,
			store,
			json,
			deny_warnings,
		} => cmd_audit(
			path.as_deref().unwrap_or(&cwd),
			store.as_deref(),
			json,
			deny_warnings,
		),
		CmsCommand::List {
			store,
			locale,
			json,
		} => cmd_list(&cwd, store.as_deref(), locale.as_deref(), json),
		CmsCommand::Get {
			key,
			locale,
			store,
			json,
		} => cmd_get(&cwd, store.as_deref(), &key, locale.as_deref(), json),
		CmsCommand::Set {
			key,
			value,
			kind,
			alt,
			locale,
			draft,
			agent,
			review_approved,
			note,
			store,
			json,
		} => {
			let parsed = CmsSlotValue::from_input(kind, &value, alt.as_deref())?;
			let actor = actor_from_flag(agent);
			let req = SetSlotRequest {
				key,
				locale,
				value: parsed,
				draft_only: draft,
				actor,
				review_approved,
				note,
			};
			cmd_set(&cwd, store.as_deref(), &req, json)
		}
		CmsCommand::Publish {
			key,
			locale,
			agent,
			review_approved,
			note,
			store,
			json,
		} => cmd_publish(
			&cwd,
			store.as_deref(),
			&key,
			locale.as_deref(),
			actor_from_flag(agent),
			review_approved,
			note,
			json,
		),
		CmsCommand::Rollback {
			key,
			revision,
			locale,
			store,
			json,
		} => cmd_rollback(
			&cwd,
			store.as_deref(),
			&key,
			locale.as_deref(),
			revision,
			json,
		),
		CmsCommand::Export { out, store } => cmd_export(&cwd, store.as_deref(), out.as_deref()),
		CmsCommand::Import { file, store } => cmd_import(&cwd, store.as_deref(), &file),
		other => run_extended(&cwd, other),
	}
}

#[allow(clippy::too_many_lines)]
fn run_extended(cwd: &Path, command: CmsCommand) -> Result<()> {
	match command {
		CmsCommand::Add {
			kind,
			mount,
			subdomain,
			domain,
			force,
			json,
		} => {
			let outcome = add_cms_starter(
				cwd,
				kind,
				mount.as_deref(),
				subdomain.as_deref(),
				domain.as_deref(),
				force,
			)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&outcome)?);
			} else {
				println!(
					"Added CMS `{}` starter to {} (store: {})",
					outcome.kind, outcome.config_path, outcome.store_path
				);
			}
			Ok(())
		}
		CmsCommand::Create {
			collection,
			slug,
			title,
			body,
			locale,
			draft,
			agent,
			review_approved,
			note,
			store,
			json,
		} => {
			let payload = serde_json::json!({
				"collection": collection,
				"slug": slug,
				"title": title,
				"body": body,
			});
			let req = SetSlotRequest {
				key: format!("{collection}.{slug}"),
				locale,
				value: CmsSlotValue::Json(serde_json::to_string(&payload)?),
				draft_only: draft,
				actor: actor_from_flag(agent),
				review_approved,
				note,
			};
			cmd_set(cwd, store.as_deref(), &req, json)
		}
		CmsCommand::Update {
			key,
			value,
			kind,
			alt,
			locale,
			draft,
			agent,
			review_approved,
			note,
			store,
			json,
		} => {
			// Verify key already exists before updating.
			let _ = get_entry(cwd, store.as_deref(), &key, locale.as_deref())?;
			let parsed = CmsSlotValue::from_input(kind, &value, alt.as_deref())?;
			let req = SetSlotRequest {
				key,
				locale,
				value: parsed,
				draft_only: draft,
				actor: actor_from_flag(agent),
				review_approved,
				note,
			};
			cmd_set(cwd, store.as_deref(), &req, json)
		}
		CmsCommand::Unpublish {
			key,
			locale,
			store,
			json,
		} => {
			let outcome = unpublish_slot(cwd, store.as_deref(), &key, locale.as_deref())?;
			if json {
				println!("{}", serde_json::to_string_pretty(&outcome)?);
			} else {
				println!("Unpublished {} ({})", outcome.key, outcome.locale);
			}
			Ok(())
		}
		CmsCommand::History {
			key,
			locale,
			store,
			json,
		} => {
			let history = slot_history(cwd, store.as_deref(), &key, locale.as_deref())?;
			if json {
				println!("{}", serde_json::to_string_pretty(&history)?);
			} else {
				for rec in history {
					println!(
						"r{}\t{:?}\t{}\t{}",
						rec.revision,
						rec.status,
						rec.etag,
						rec.note.as_deref().unwrap_or("-")
					);
				}
			}
			Ok(())
		}
		CmsCommand::Diff {
			key,
			locale,
			from_revision,
			to_revision,
			store,
			json,
		} => {
			let diff = diff_slot(
				cwd,
				store.as_deref(),
				&key,
				locale.as_deref(),
				from_revision,
				to_revision,
			)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&diff)?);
			} else if !diff.changed {
				println!(
					"{} ({}): no difference between {} and {}",
					diff.key, diff.locale, diff.from_label, diff.to_label
				);
			} else {
				println!(
					"{} ({}): {} -> {}",
					diff.key, diff.locale, diff.from_label, diff.to_label
				);
				if let Some(from) = &diff.from_json {
					println!("--- {}\n{from}", diff.from_label);
				}
				if let Some(to) = &diff.to_json {
					println!("+++ {}\n{to}", diff.to_label);
				}
			}
			Ok(())
		}
		CmsCommand::Preview {
			key,
			locale,
			release,
			origin,
			ttl_seconds,
			store,
			json,
		} => {
			let link = mint_preview_url(
				cwd,
				store.as_deref(),
				&key,
				locale.as_deref(),
				release.as_deref(),
				&origin,
				ttl_seconds,
				None,
			)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&link)?);
			} else {
				println!("{}", link.url);
			}
			Ok(())
		}
		CmsCommand::Release { command } => run_release_cmd(cwd, command),
		CmsCommand::Redirect { command } => run_redirect_cmd(cwd, command),
		CmsCommand::Media { command } => run_media_cmd(cwd, command),
		CmsCommand::Promote {
			from,
			to,
			keys,
			dry_run,
			json,
		} => {
			let (_root, default_store, _, _) = resolve_context(cwd, None);
			let target = to.as_deref().unwrap_or(&default_store);
			let actor = actor_from_flag(None);
			let diff = promote_stores(&from, target, &keys, &actor, dry_run)?;
			if json {
				println!("{}", serde_json::to_string_pretty(&diff)?);
			} else if diff.is_empty() {
				println!("No published CMS entries matched for promotion.");
			} else {
				for item in diff {
					let action = if item.applied {
						"promoted"
					} else {
						"would promote"
					};
					println!(
						"{action} {} ({}) r{} [{}]",
						item.key, item.locale, item.source_revision, item.source_etag
					);
				}
			}
			Ok(())
		}
		CmsCommand::Schema { command } => run_schema_cmd(cwd, command),
		CmsCommand::Studio { url, print: _ } => {
			println!("{}", studio_url(cwd, url.as_deref()));
			Ok(())
		}
		_ => unreachable!("base CmsCommand variants handled in run()"),
	}
}

pub(crate) fn actor_from_flag(agent: Option<String>) -> CmsActor {
	match agent {
		Some(token_id) => CmsActor::Agent { token_id },
		None => CmsActor::Human {
			id: std::env::var("USER").unwrap_or_else(|_| "local".to_owned()),
		},
	}
}

pub(crate) fn now_unix_ms() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn markdown_to_rich_text(markdown: &str) -> CmsRichText {
	let mut blocks = Vec::new();
	let mut pending_list: Vec<String> = Vec::new();

	let flush_list = |list: &mut Vec<String>, out: &mut Vec<CmsRichBlock>| {
		if !list.is_empty() {
			out.push(CmsRichBlock::List {
				ordered: false,
				items: std::mem::take(list),
			});
		}
	};

	for raw_line in markdown.lines() {
		let line = raw_line.trim();
		if line.is_empty() {
			flush_list(&mut pending_list, &mut blocks);
			continue;
		}
		if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
			pending_list.push(item.trim().to_owned());
			continue;
		}
		flush_list(&mut pending_list, &mut blocks);

		let hashes = line.bytes().take_while(|&b| b == b'#').count();
		if (1..=6).contains(&hashes) && line.as_bytes().get(hashes) == Some(&b' ') {
			blocks.push(CmsRichBlock::Heading {
				level: u8::try_from(hashes).unwrap_or(6),
				text: line[hashes + 1..].trim().to_owned(),
			});
		} else {
			blocks.push(CmsRichBlock::Paragraph {
				runs: vec![CmsTextRun {
					text: line.to_owned(),
					bold: false,
					italic: false,
					code: false,
					href: None,
				}],
			});
		}
	}
	flush_list(&mut pending_list, &mut blocks);

	CmsRichText {
		schema_version: 1,
		blocks,
	}
}

/// Resolves `(project_root, store_path, cms_config)` from `start_dir` and an
/// optional `--store` override.
#[must_use]
pub fn resolve_context(
	start_dir: &Path,
	store_override: Option<&Path>,
) -> (PathBuf, PathBuf, Option<CmsConfig>, Vec<String>) {
	let mut config_errors = Vec::new();
	let config_dir = start_dir
		.ancestors()
		.find(|dir| dir.join(leptoskit_config::CONFIG_FILE).is_file())
		.map(Path::to_path_buf);

	let root = config_dir
		.clone()
		.unwrap_or_else(|| start_dir.to_path_buf());
	let cms_config = config_dir.and_then(|dir| match LeptoskitConfig::load_from(&dir) {
		Ok(cfg) => cfg.cms,
		Err(err) => {
			config_errors.push(err.to_string());
			None
		}
	});

	let store_path = match store_override {
		Some(explicit) if explicit.is_absolute() => explicit.to_path_buf(),
		Some(explicit) => start_dir.join(explicit),
		None => root.join(DEFAULT_STORE_REL_PATH),
	};

	(root, store_path, cms_config, config_errors)
}

/// Loads the CMS store from disk (or creates a default snapshot in memory if
/// absent), keeping workflow rules synced with `[cms]` in `leptoskit.toml`.
///
/// # Errors
///
/// Returns an error when an existing store file cannot be read or parsed.
pub fn load_store(store_path: &Path, cms_config: Option<&CmsConfig>) -> Result<CmsStoreSnapshot> {
	let effective_cfg = cms_config.cloned().unwrap_or_default();
	if !store_path.exists() {
		return Ok(CmsStoreSnapshot::from_config(&effective_cfg));
	}
	let bytes = std::fs::read(store_path)
		.with_context(|| format!("could not read CMS store {}", store_path.display()))?;
	let mut snap: CmsStoreSnapshot = serde_json::from_slice(&bytes)
		.with_context(|| format!("invalid CMS store JSON in {}", store_path.display()))?;
	if let Some(cfg) = cms_config {
		snap.apply_config_workflow(cfg);
	}
	Ok(snap)
}

/// Persists `snapshot` atomically via write-to-temp + rename.
///
/// # Errors
///
/// Returns an error when parent directories or the store file cannot be written.
pub fn save_store(store_path: &Path, snapshot: &CmsStoreSnapshot) -> Result<()> {
	if let Some(parent) = store_path.parent() {
		std::fs::create_dir_all(parent)
			.with_context(|| format!("could not create directory {}", parent.display()))?;
	}
	let bytes = serde_json::to_vec_pretty(snapshot)?;
	let tmp = store_path.with_extension("json.tmp");
	std::fs::write(&tmp, &bytes)
		.with_context(|| format!("could not write temporary store {}", tmp.display()))?;
	std::fs::rename(&tmp, store_path)
		.with_context(|| format!("could not persist CMS store {}", store_path.display()))?;
	Ok(())
}

/// Initializes a new store file on disk.
///
/// # Errors
///
/// Returns an error if the store already exists and `force` is false, or on I/O failure.
pub fn init_store(
	start_dir: &Path,
	store_override: Option<&Path>,
	space_override: Option<&str>,
	force: bool,
) -> Result<PathBuf> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	if store_path.exists() && !force {
		bail!(
			"CMS store already exists at {} (pass `--force` to reinitialize)",
			store_path.display()
		);
	}
	let mut snap = CmsStoreSnapshot::from_config(&cms_config.unwrap_or_default());
	if let Some(space) = space_override {
		space.clone_into(&mut snap.space);
	}
	save_store(&store_path, &snap)?;
	Ok(store_path)
}

/// Runs a full static + store CMS audit for `target_dir`.
///
/// # Errors
///
/// Returns an error when source files cannot be walked or an existing CMS store
/// file is malformed.
pub fn audit_project_cms(
	target_dir: &Path,
	store_override: Option<&Path>,
) -> Result<CmsAuditReport> {
	let (root, store_path, cms_config, config_errors) = resolve_context(target_dir, store_override);
	let config_present = cms_config.is_some();
	let effective_cfg = cms_config.unwrap_or_default();

	let paths = vec![target_dir.to_path_buf()];
	let slots = discover_cms_slots(&paths)?;
	let lint_report = lint_paths(&paths)?;

	let mut diagnostics = Vec::new();
	let mut error_count = config_errors.len();
	let mut warning_count = 0usize;

	for diag in lint_report.diagnostics {
		if !is_cms_rule(diag.finding.rule) {
			continue;
		}
		match diag.level {
			LintLevel::Deny => error_count += 1,
			LintLevel::Warn => warning_count += 1,
			LintLevel::Allow => continue,
		}
		let rel_path = diag
			.path
			.strip_prefix(&root)
			.unwrap_or(&diag.path)
			.display()
			.to_string();
		diagnostics.push(CmsAuditDiagnostic {
			rule: diag.finding.rule.name().to_owned(),
			level: format!("{:?}", diag.level).to_ascii_lowercase(),
			path: rel_path,
			line: diag.finding.start.line,
			column: diag.finding.start.column,
			message: diag.finding.message,
		});
	}

	let declared_keys: BTreeSet<String> = slots.iter().filter_map(|s| s.key.clone()).collect();
	let mut orphaned_store_keys = Vec::new();
	if store_path.exists() && !declared_keys.is_empty() {
		let snap = load_store(&store_path, Some(&effective_cfg))?;
		let mut seen = BTreeSet::new();
		for row in &snap.items {
			if !declared_keys.contains(&row.key) && seen.insert(row.key.clone()) {
				orphaned_store_keys.push(row.key.clone());
			}
		}
		orphaned_store_keys.sort();
	}

	Ok(CmsAuditReport {
		root: root.display().to_string(),
		config_present,
		config_errors,
		strict_keys: effective_cfg.strict_keys,
		allow_agent_publish: effective_cfg.workflow.allow_agent_publish,
		require_review_for: effective_cfg.workflow.require_review_for,
		slots,
		diagnostics,
		orphaned_store_keys,
		error_count,
		warning_count,
	})
}

const fn is_cms_rule(rule: Rule) -> bool {
	matches!(
		rule,
		Rule::CmsNoRawKey
			| Rule::CmsUnusedSlot
			| Rule::CmsDeprecatedSlot
			| Rule::CmsMissingFallback
	)
}

/// Lists stored CMS entries filtered by optional locale.
///
/// # Errors
///
/// Returns an error if the store file exists and cannot be read.
pub fn list_entries(
	start_dir: &Path,
	store_override: Option<&Path>,
	locale_filter: Option<&str>,
) -> Result<Vec<CmsListEntry>> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let snap = load_store(&store_path, cms_config.as_ref())?;
	let mut rows: Vec<CmsListEntry> = snap
		.items
		.iter()
		.filter(|row| locale_filter.is_none_or(|loc| row.locale == loc))
		.map(|row| {
			let etag = row.item.published_revision.and_then(|rev| {
				row.item
					.revisions
					.iter()
					.find(|r| r.revision == rev)
					.map(|r| r.etag.clone())
			});
			CmsListEntry {
				key: row.key.clone(),
				locale: row.locale.clone(),
				published_revision: row.item.published_revision,
				has_draft: row.item.draft.is_some(),
				draft_status: row.item.draft.as_ref().map(|d| d.status),
				total_revisions: row.item.revisions.len(),
				etag,
			}
		})
		.collect();
	rows.sort_by(|a, b| (&a.key, &a.locale).cmp(&(&b.key, &b.locale)));
	Ok(rows)
}

/// Reads one CMS entry with `default_locale` fallback.
///
/// # Errors
///
/// Returns an error if the store file cannot be parsed or the key is not found.
pub fn get_entry(
	start_dir: &Path,
	store_override: Option<&Path>,
	key: &str,
	locale: Option<&str>,
) -> Result<CmsEntryView> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let snap = load_store(&store_path, cms_config.as_ref())?;
	let requested = locale.unwrap_or(&snap.default_locale);

	let (resolved_locale, row) = if let Some(exact) = snap.find_item(key, requested) {
		(requested.to_owned(), exact)
	} else if requested != snap.default_locale
		&& let Some(fallback) = snap.find_item(key, &snap.default_locale)
	{
		(snap.default_locale.clone(), fallback)
	} else {
		bail!("CMS entry `{key}` (locale `{requested}`) not found");
	};

	let published = row.item.published_revision.and_then(|rev| {
		row.item
			.revisions
			.iter()
			.find(|r| r.revision == rev)
			.cloned()
	});
	Ok(CmsEntryView {
		key: row.key.clone(),
		requested_locale: requested.to_owned(),
		resolved_locale,
		published,
		draft: row.item.draft.clone(),
		revision_count: row.item.revisions.len(),
	})
}

/// Writes a slot draft or published revision to the local store while enforcing
/// `[cms.workflow]` gates (`allow_agent_publish`, `require_review_for`).
///
/// When a publish gate triggers, the proposed content is preserved safely as an
/// `InReview` draft on disk before returning `published = false` and an
/// explanatory `review_required_reason`.
///
/// # Errors
///
/// Returns an error on store I/O or codec failure.
pub fn set_slot(
	start_dir: &Path,
	store_override: Option<&Path>,
	request: &SetSlotRequest,
) -> Result<CmsMutationOutcome> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	let locale = request
		.locale
		.as_deref()
		.unwrap_or(&snap.default_locale)
		.to_owned();
	let now = now_unix_ms();
	let etag = request.value.content_etag();

	let review_reason = if request.draft_only {
		None
	} else if request.actor.is_agent() && !snap.allow_agent_publish {
		Some(
			"agent direct publishing is disabled (`[cms.workflow].allow_agent_publish = false`); \
			 saved as an InReview draft for human approval"
				.to_owned(),
		)
	} else if !request.review_approved
		&& let Some(prefix) = snap.review_prefix_for(&request.key)
	{
		Some(format!(
			"slot `{}` matches `[cms.workflow].require_review_for` prefix `{prefix}`; saved as \
			 an InReview draft (pass `--review-approved` after editorial sign-off)",
			request.key
		))
	} else {
		None
	};

	let item = snap.find_or_insert_item_mut(&request.key, &locale);
	let next_rev = item.revisions.last().map_or(0, |r| r.revision) + 1;

	let outcome = if request.draft_only || review_reason.is_some() {
		let status = if review_reason.is_some() {
			CmsEntryStatus::InReview
		} else {
			CmsEntryStatus::Draft
		};
		item.draft = Some(CmsRevisionRecord {
			revision: next_rev,
			status,
			author: request.actor.clone(),
			created_at_ms: now,
			note: request.note.clone(),
			value: request.value.clone(),
			etag: etag.clone(),
		});
		CmsMutationOutcome {
			key: request.key.clone(),
			locale,
			status,
			revision: next_rev,
			etag,
			published: false,
			review_required_reason: review_reason,
		}
	} else {
		item.revisions.push(CmsRevisionRecord {
			revision: next_rev,
			status: CmsEntryStatus::Published,
			author: request.actor.clone(),
			created_at_ms: now,
			note: request.note.clone(),
			value: request.value.clone(),
			etag: etag.clone(),
		});
		item.published_revision = Some(next_rev);
		item.draft = None;
		CmsMutationOutcome {
			key: request.key.clone(),
			locale,
			status: CmsEntryStatus::Published,
			revision: next_rev,
			etag,
			published: true,
			review_required_reason: None,
		}
	};

	save_store(&store_path, &snap)?;
	Ok(outcome)
}

/// Promotes a pending draft to live published status, enforcing workflow gates.
///
/// # Errors
///
/// Returns an error when no draft exists for `(key, locale)`, or on I/O failure.
pub fn publish_draft(
	start_dir: &Path,
	store_override: Option<&Path>,
	key: &str,
	locale_opt: Option<&str>,
	actor: CmsActor,
	review_approved: bool,
	note: Option<String>,
) -> Result<CmsMutationOutcome> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let snap = load_store(&store_path, cms_config.as_ref())?;
	let locale = locale_opt.unwrap_or(&snap.default_locale).to_owned();
	let draft = snap
		.find_item(key, &locale)
		.and_then(|row| row.item.draft.clone())
		.with_context(|| format!("no pending draft found for `{key}` (locale `{locale}`)"))?;

	let req = SetSlotRequest {
		key: key.to_owned(),
		locale: Some(locale),
		value: draft.value,
		draft_only: false,
		actor,
		review_approved,
		note: note.or(draft.note),
	};
	set_slot(start_dir, store_override, &req)
}

/// Atomically rolls back `(key, locale)` to `target_revision` by appending a
/// new published revision with the historical snapshot payload.
///
/// # Errors
///
/// Returns an error when the key or revision does not exist, or on I/O failure.
pub fn rollback_slot(
	start_dir: &Path,
	store_override: Option<&Path>,
	key: &str,
	locale_opt: Option<&str>,
	target_revision: u64,
	actor: CmsActor,
) -> Result<CmsMutationOutcome> {
	let (_root, store_path, cms_config, _errors) = resolve_context(start_dir, store_override);
	let mut snap = load_store(&store_path, cms_config.as_ref())?;
	let locale = locale_opt.unwrap_or(&snap.default_locale).to_owned();
	let now = now_unix_ms();

	let idx = snap
		.items
		.iter()
		.position(|row| row.key == key && row.locale == locale)
		.with_context(|| format!("CMS entry `{key}` (locale `{locale}`) not found"))?;

	let item = &mut snap.items[idx].item;
	let target = item
		.revisions
		.iter()
		.find(|r| r.revision == target_revision)
		.cloned()
		.with_context(|| {
			format!("revision {target_revision} not found for `{key}` (locale `{locale}`)")
		})?;

	let next_rev = item.revisions.last().map_or(0, |r| r.revision) + 1;
	item.revisions.push(CmsRevisionRecord {
		revision: next_rev,
		status: CmsEntryStatus::Published,
		author: actor,
		created_at_ms: now,
		note: Some(format!("Rollback to revision {target_revision}")),
		value: target.value,
		etag: target.etag.clone(),
	});
	item.published_revision = Some(next_rev);
	save_store(&store_path, &snap)?;

	Ok(CmsMutationOutcome {
		key: key.to_owned(),
		locale,
		status: CmsEntryStatus::Published,
		revision: next_rev,
		etag: target.etag,
		published: true,
		review_required_reason: None,
	})
}

fn cmd_init(
	cwd: &Path,
	store_override: Option<&Path>,
	space_override: Option<&str>,
	force: bool,
) -> Result<()> {
	let path = init_store(cwd, store_override, space_override, force)?;
	println!("Initialized CMS store at {}", path.display());
	Ok(())
}

pub(crate) fn cmd_audit(
	target_dir: &Path,
	store_override: Option<&Path>,
	as_json: bool,
	deny_warnings: bool,
) -> Result<()> {
	let report = audit_project_cms(target_dir, store_override)?;
	if as_json {
		println!("{}", serde_json::to_string_pretty(&report)?);
	} else {
		println!("CMS audit for {}", report.root);
		println!(
			"  config: {} | strict_keys: {} | allow_agent_publish: {}",
			if report.config_present {
				"configured"
			} else {
				"defaults"
			},
			report.strict_keys,
			report.allow_agent_publish
		);
		println!(
			"  slots: {} declared ({} live-only, {} unreferenced)",
			report.slots.len(),
			report.slots.iter().filter(|s| s.is_live_only).count(),
			report.slots.iter().filter(|s| !s.referenced).count()
		);
		for err in &report.config_errors {
			eprintln!("  error[cms_config]: {err}");
		}
		for diag in &report.diagnostics {
			eprintln!(
				"  {}[{}]: {}:{}:{} {}",
				diag.level, diag.rule, diag.path, diag.line, diag.column, diag.message
			);
		}
		for orphan in &report.orphaned_store_keys {
			eprintln!(
				"  warning[cms_orphan_store_key]: `{orphan}` exists in store but is not declared in any `#[derive(cms::Slots)]` enum"
			);
		}
	}

	let failed = report.error_count > 0 || (deny_warnings && report.warning_count > 0);
	if failed {
		bail!(
			"CMS audit failed with {} error(s) and {} warning(s)",
			report.error_count,
			report.warning_count
		);
	}
	Ok(())
}

fn cmd_list(
	cwd: &Path,
	store_override: Option<&Path>,
	locale: Option<&str>,
	as_json: bool,
) -> Result<()> {
	let entries = list_entries(cwd, store_override, locale)?;
	if as_json {
		println!("{}", serde_json::to_string_pretty(&entries)?);
		return Ok(());
	}
	if entries.is_empty() {
		println!("No CMS entries stored yet. Run `lk cms set <key> <value>` to create one.");
		return Ok(());
	}
	for entry in entries {
		let pub_rev = entry
			.published_revision
			.map_or_else(|| "-".to_owned(), |r| format!("r{r}"));
		let draft = if entry.has_draft {
			format!(
				"draft({:?})",
				entry.draft_status.unwrap_or(CmsEntryStatus::Draft)
			)
		} else {
			"-".to_owned()
		};
		println!(
			"{}\t{}\t{}\t{}\trevs={}",
			entry.key, entry.locale, pub_rev, draft, entry.total_revisions
		);
	}
	Ok(())
}

fn cmd_get(
	cwd: &Path,
	store_override: Option<&Path>,
	key: &str,
	locale: Option<&str>,
	as_json: bool,
) -> Result<()> {
	let view = get_entry(cwd, store_override, key, locale)?;
	if as_json {
		println!("{}", serde_json::to_string_pretty(&view)?);
		return Ok(());
	}
	println!(
		"{} (locale: {}, revisions: {})",
		view.key, view.resolved_locale, view.revision_count
	);
	if let Some(published) = &view.published {
		println!(
			"  published r{} [{}]: {}",
			published.revision,
			published.etag,
			serde_json::to_string(&published.value)?
		);
	} else {
		println!("  published: <none>");
	}
	if let Some(draft) = &view.draft {
		println!(
			"  draft ({:?}) r{}: {}",
			draft.status,
			draft.revision,
			serde_json::to_string(&draft.value)?
		);
	}
	Ok(())
}

fn cmd_set(
	cwd: &Path,
	store_override: Option<&Path>,
	request: &SetSlotRequest,
	as_json: bool,
) -> Result<()> {
	let outcome = set_slot(cwd, store_override, request)?;
	if as_json {
		println!("{}", serde_json::to_string_pretty(&outcome)?);
	} else if let Some(reason) = &outcome.review_required_reason {
		eprintln!("Blocked live publish ({reason})");
	} else if outcome.published {
		println!(
			"Published {} ({}) r{} [{}]",
			outcome.key, outcome.locale, outcome.revision, outcome.etag
		);
	} else {
		println!(
			"Saved draft {} ({}) r{} [{}]",
			outcome.key, outcome.locale, outcome.revision, outcome.etag
		);
	}

	if let Some(reason) = outcome.review_required_reason {
		bail!("{reason}");
	}
	Ok(())
}

#[allow(clippy::too_many_arguments)]
fn cmd_publish(
	cwd: &Path,
	store_override: Option<&Path>,
	key: &str,
	locale: Option<&str>,
	actor: CmsActor,
	review_approved: bool,
	note: Option<String>,
	as_json: bool,
) -> Result<()> {
	let outcome = publish_draft(
		cwd,
		store_override,
		key,
		locale,
		actor,
		review_approved,
		note,
	)?;
	if as_json {
		println!("{}", serde_json::to_string_pretty(&outcome)?);
	} else if let Some(reason) = &outcome.review_required_reason {
		eprintln!("Blocked live publish ({reason})");
	} else {
		println!(
			"Published {} ({}) r{} [{}]",
			outcome.key, outcome.locale, outcome.revision, outcome.etag
		);
	}
	if let Some(reason) = outcome.review_required_reason {
		bail!("{reason}");
	}
	Ok(())
}

fn cmd_rollback(
	cwd: &Path,
	store_override: Option<&Path>,
	key: &str,
	locale: Option<&str>,
	revision: u64,
	as_json: bool,
) -> Result<()> {
	let actor = actor_from_flag(None);
	let outcome = rollback_slot(cwd, store_override, key, locale, revision, actor)?;
	if as_json {
		println!("{}", serde_json::to_string_pretty(&outcome)?);
	} else {
		println!(
			"Rolled back {} ({}) -> new live r{} [{}]",
			outcome.key, outcome.locale, outcome.revision, outcome.etag
		);
	}
	Ok(())
}

fn cmd_export(cwd: &Path, store_override: Option<&Path>, out: Option<&Path>) -> Result<()> {
	let (_root, store_path, cms_config, _errors) = resolve_context(cwd, store_override);
	let snap = load_store(&store_path, cms_config.as_ref())?;
	let json = serde_json::to_string_pretty(&snap)?;
	match out {
		Some(dest) => {
			if let Some(parent) = dest.parent()
				&& !parent.as_os_str().is_empty()
			{
				std::fs::create_dir_all(parent)?;
			}
			std::fs::write(dest, format!("{json}\n"))?;
			println!("Exported CMS store to {}", dest.display());
		}
		None => println!("{json}"),
	}
	Ok(())
}

fn cmd_import(cwd: &Path, store_override: Option<&Path>, file: &Path) -> Result<()> {
	let (_root, store_path, _cms_config, _errors) = resolve_context(cwd, store_override);
	let bytes = std::fs::read(file)
		.with_context(|| format!("could not read import file {}", file.display()))?;
	let snap: CmsStoreSnapshot = serde_json::from_slice(&bytes)
		.with_context(|| format!("invalid CMS snapshot JSON in {}", file.display()))?;
	save_store(&store_path, &snap)?;
	println!(
		"Imported {} CMS entry row(s) into {}",
		snap.items.len(),
		store_path.display()
	);
	Ok(())
}
