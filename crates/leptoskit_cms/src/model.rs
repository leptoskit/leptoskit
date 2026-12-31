//! Core CMS data types: typed slot traits, Canvist-compatible rich-text and
//! canvas scene ASTs, revisions, media references, redirect flattening, and
//! site feed generators (RSS, sitemap, `llms.txt`).

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::fmt;

use serde::Deserialize;
use serde::Serialize;
use sha2::Digest as _;
use sha2::Sha256;

use crate::freshness::FreshnessPolicy;

/// Kind of content stored in a CMS slot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SlotKind {
	/// Plain localized string.
	#[default]
	Text,
	/// Canvist rich-text AST ([`RichText`]).
	RichText,
	/// Responsive media image ([`MediaRef`]).
	Image,
	/// Typed JSON payload deserialized into a Rust struct.
	Json,
	/// Canvist visual canvas scene ([`CanvasScene`]).
	Canvas,
	/// Arbitrary rich-text or component region.
	Region,
	/// Visual list of ordered content blocks.
	Zone,
}

/// Static descriptor emitted for every variant of a `#[derive(cms::Slots)]` enum.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlotDescriptor {
	/// Stable CMS key (e.g. `"about.office-photo"`).
	pub key: &'static str,
	/// Rust enum variant identifier (e.g. `"AboutOfficePhoto"`).
	pub variant: &'static str,
	/// Content kind stored in this slot.
	pub kind: SlotKind,
	/// Per-slot cache freshness policy.
	pub freshness: FreshnessPolicy,
	/// Optional static fallback declared on the enum variant.
	pub fallback: Option<&'static str>,
	/// Optional deprecation notice (`Some("")` when deprecated without a note).
	pub deprecated: Option<&'static str>,
}

/// Trait implemented automatically by `#[derive(cms::Slots)]`.
///
/// Using typed enum variants instead of raw string keys guarantees typos,
/// orphaned slots, and deprecated references are caught at compile/lint time.
pub trait CmsSlotKey: Copy + Eq + 'static {
	/// Descriptors for every variant declared on this slot enum.
	const ALL_SLOTS: &'static [SlotDescriptor];

	/// Returns the stable CMS key string for this variant.
	fn key(self) -> &'static str;

	/// Returns the freshness policy declared on this variant.
	fn freshness(self) -> FreshnessPolicy;

	/// Returns the variant-level static fallback, if any.
	fn fallback(self) -> Option<&'static str>;

	/// Returns the deprecation notice, if this slot is deprecated.
	fn deprecated(self) -> Option<&'static str>;

	/// Returns the full [`SlotDescriptor`] for this variant.
	fn descriptor(self) -> SlotDescriptor;
}

/// Trait implemented automatically by `#[derive(cms::Document)]`.
pub trait CmsDocument: Sized {
	/// Stable document slug (e.g. `"privacy-policy"`).
	const SLUG: &'static str;
	/// Human-readable title shown in Studio and Cloud Console.
	const TITLE: &'static str;
	/// Whether only one published instance exists per locale.
	const SINGLETON: bool;
}

/// Trait implemented automatically by `#[derive(cms::Collection)]`.
pub trait CmsCollection: Sized {
	/// Collection slug (e.g. `"posts"`).
	const SLUG: &'static str;
	/// Human-readable collection name.
	const TITLE: &'static str;
	/// Optional route pattern (e.g. `Some("/posts/{slug}")`).
	const ROUTE: Option<&'static str>;
	/// Whether entries support per-locale translations.
	const LOCALIZED: bool;
}

/// Calendar date (`YYYY-MM-DD`) used by CMS documents and blog posts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Date {
	/// Full 4-digit year (e.g. `2026`).
	pub year: i32,
	/// Month (`1..=12`).
	pub month: u8,
	/// Day of month (`1..=31`).
	pub day: u8,
}

impl Default for Date {
	fn default() -> Self {
		Self {
			year: 2026,
			month: 1,
			day: 1,
		}
	}
}

impl Date {
	/// Constructs a calendar date.
	#[must_use]
	pub const fn from_ymd(year: i32, month: u8, day: u8) -> Self {
		Self { year, month, day }
	}
}

impl fmt::Display for Date {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
	}
}

/// Validated URL-safe slug for collection entries.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Slug(String);

impl Slug {
	/// Normalizes an arbitrary title or raw slug into a clean lowercase URL slug.
	#[must_use]
	pub fn from_title(title: &str) -> Self {
		let mut out = String::with_capacity(title.len());
		let mut last_dash = true;
		for ch in title.chars() {
			if ch.is_ascii_alphanumeric() {
				out.push(ch.to_ascii_lowercase());
				last_dash = false;
			} else if !last_dash {
				out.push('-');
				last_dash = true;
			}
		}
		while out.ends_with('-') {
			out.pop();
		}
		if out.is_empty() {
			out.push_str("untitled");
		}
		Self(out)
	}

	/// Creates a slug directly from an already normalized string.
	#[must_use]
	pub fn new(raw: impl Into<String>) -> Self {
		Self::from_title(&raw.into())
	}

	/// Returns the underlying slug string slice.
	#[must_use]
	pub fn as_str(&self) -> &str {
		&self.0
	}
}

impl fmt::Display for Slug {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.write_str(&self.0)
	}
}

/// Reference to a CMS-managed responsive media asset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaRef {
	/// Canonical URL or asset path (e.g. `https://cdn.example.com/cms/office.webp`).
	pub url: String,
	/// Accessible alternative text.
	pub alt: String,
	/// Intrinsic width in pixels when known.
	pub width: Option<u32>,
	/// Intrinsic height in pixels when known.
	pub height: Option<u32>,
	/// Optional responsive format variants (`"avif"`, `"webp"` -> URL).
	#[serde(default)]
	pub variants: BTreeMap<String, String>,
	/// SHA-256 content digest for immutable caching and reference-counted GC.
	#[serde(default)]
	pub sha256: Option<String>,
}

impl MediaRef {
	/// Creates a minimal media reference with URL and alt text.
	#[must_use]
	pub fn new(url: impl Into<String>, alt: impl Into<String>) -> Self {
		Self {
			url: url.into(),
			alt: alt.into(),
			width: None,
			height: None,
			variants: BTreeMap::new(),
			sha256: None,
		}
	}
}

/// Inline text run inside a Canvist-compatible [`RichText`] block.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextRun {
	/// Plain text content (always escaped on render; never raw HTML).
	pub text: String,
	/// Bold formatting mark.
	#[serde(default)]
	pub bold: bool,
	/// Italic formatting mark.
	#[serde(default)]
	pub italic: bool,
	/// Inline code mark.
	#[serde(default)]
	pub code: bool,
	/// Optional hyperlink target (validated against [`is_safe_url`] on render).
	#[serde(default)]
	pub href: Option<String>,
}

impl TextRun {
	/// Creates a plain unstyled text run.
	#[must_use]
	pub fn plain(text: impl Into<String>) -> Self {
		Self {
			text: text.into(),
			bold: false,
			italic: false,
			code: false,
			href: None,
		}
	}

	/// Creates a hyperlinked text run.
	#[must_use]
	pub fn link(text: impl Into<String>, href: impl Into<String>) -> Self {
		Self {
			text: text.into(),
			bold: false,
			italic: false,
			code: false,
			href: Some(href.into()),
		}
	}
}

/// Structural block node in a Canvist-compatible [`RichText`] document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum RichBlock {
	/// Heading level (`1..=6`) with text.
	Heading { level: u8, text: String },
	/// Paragraph composed of styled [`TextRun`]s.
	Paragraph { runs: Vec<TextRun> },
	/// Unordered or ordered list of items.
	List { ordered: bool, items: Vec<String> },
	/// Highlighted callout box (`info`, `warning`, `note`).
	Callout { tone: String, body: String },
	/// Embedded responsive media image.
	Image(MediaRef),
	/// Fenced code block.
	CodeBlock { language: String, code: String },
	/// Unknown future block type preserved losslessly for forward compatibility.
	Unknown { kind: String, payload_json: String },
}

/// Portable Canvist-compatible rich-text document rendered with zero editor Wasm.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RichText {
	/// Document schema version for forward-compatible decoding.
	#[serde(default = "default_schema_version")]
	pub schema_version: u32,
	/// Ordered rich-text blocks.
	pub blocks: Vec<RichBlock>,
}

const fn default_schema_version() -> u32 {
	1
}

impl RichText {
	/// Builds a single-paragraph rich-text document from plain text.
	#[must_use]
	pub fn from_plain_text(text: impl Into<String>) -> Self {
		Self {
			schema_version: 1,
			blocks: vec![RichBlock::Paragraph {
				runs: vec![TextRun::plain(text)],
			}],
		}
	}

	/// Parses simple Markdown (`# ` headings, `- ` list items, paragraphs) into
	/// safe [`RichBlock`]s without allowing raw HTML injection.
	#[must_use]
	pub fn from_markdown(markdown: &str) -> Self {
		let mut blocks = Vec::new();
		let mut pending_list: Vec<String> = Vec::new();

		let flush_list = |list: &mut Vec<String>, out: &mut Vec<RichBlock>| {
			if !list.is_empty() {
				out.push(RichBlock::List {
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
				blocks.push(RichBlock::Heading {
					level: hashes as u8,
					text: line[hashes + 1..].trim().to_owned(),
				});
			} else {
				blocks.push(RichBlock::Paragraph {
					runs: vec![TextRun::plain(line)],
				});
			}
		}
		flush_list(&mut pending_list, &mut blocks);

		Self {
			schema_version: 1,
			blocks,
		}
	}

	/// Extracts plain text for search indexing, `llms.txt`, and summaries.
	#[must_use]
	pub fn to_plain_text(&self) -> String {
		let mut out = Vec::new();
		for block in &self.blocks {
			match block {
				RichBlock::Heading { text, .. } => out.push(text.clone()),
				RichBlock::Paragraph { runs } => {
					let joined: String = runs.iter().map(|r| r.text.as_str()).collect();
					out.push(joined);
				}
				RichBlock::List { items, .. } => out.extend(items.iter().cloned()),
				RichBlock::Callout { body, .. } => out.push(body.clone()),
				RichBlock::Image(img) => {
					if !img.alt.is_empty() {
						out.push(img.alt.clone());
					}
				}
				RichBlock::CodeBlock { code, .. } => out.push(code.clone()),
				RichBlock::Unknown { .. } => {}
			}
		}
		out.join("\n")
	}
}

/// Portable Canvist visual canvas scene (used for OG cards, hero diagrams, and
/// interactive canvas slots).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasScene {
	/// Scene width in logical pixels (e.g. `1200` for `OpenGraph` cards).
	pub width: u32,
	/// Scene height in logical pixels (e.g. `630` for `OpenGraph` cards).
	pub height: u32,
	/// Background color token or hex string.
	pub background: String,
	/// Ordered scene layers.
	pub layers: Vec<CanvasLayer>,
}

/// A single layer inside a [`CanvasScene`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CanvasLayer {
	/// Positioned text element.
	Text {
		x: i32,
		y: i32,
		content: String,
		font_size: u16,
	},
	/// Positioned media asset.
	Image {
		x: i32,
		y: i32,
		width: u32,
		height: u32,
		media: MediaRef,
	},
	/// Rounded rectangle shape.
	Rect {
		x: i32,
		y: i32,
		width: u32,
		height: u32,
		fill: String,
		radius: u16,
	},
}

/// Strict URL allowlist enforced on every rendered CMS link to prevent XSS
/// (`javascript:`, `data:`, `vbscript:` are rejected).
#[must_use]
pub fn is_safe_url(url: &str) -> bool {
	let trimmed = url.trim();
	if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
		return false;
	}
	if trimmed.starts_with('/') && !trimmed.starts_with("//") {
		return true;
	}
	if trimmed.starts_with('#') {
		return true;
	}
	let lower = trimmed.to_ascii_lowercase();
	lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
}

/// Typed value stored in a CMS slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotValue {
	/// Plain text string.
	Text(String),
	/// Canvist-compatible rich-text document.
	RichText(RichText),
	/// Responsive media image reference.
	Image(MediaRef),
	/// Structured JSON encoded as a compact string for `leptoskit_wire` and
	/// deterministic hashing.
	Json(String),
	/// Canvist visual canvas scene.
	Canvas(CanvasScene),
}

impl SlotValue {
	/// Serializes any typed Rust payload into a [`SlotValue::Json`].
	pub fn from_json<T: Serialize>(value: &T) -> Result<Self, serde_json::Error> {
		Ok(Self::Json(serde_json::to_string(value)?))
	}

	/// Deserializes a typed Rust value out of [`SlotValue::Json`] or
	/// [`SlotValue::Text`].
	pub fn decode_json<T: for<'de> Deserialize<'de>>(&self) -> Result<T, serde_json::Error> {
		match self {
			Self::Json(raw) => serde_json::from_str(raw),
			Self::Text(raw) => serde_json::from_value(serde_json::Value::String(raw.clone())),
			Self::RichText(doc) => serde_json::from_value(serde_json::to_value(doc)?),
			Self::Image(img) => serde_json::from_value(serde_json::to_value(img)?),
			Self::Canvas(scene) => serde_json::from_value(serde_json::to_value(scene)?),
		}
	}

	/// Computes a deterministic SHA-256 hex digest (`ETag`) for this value.
	#[must_use]
	pub fn content_etag(&self) -> String {
		let bytes = serde_json::to_vec(self).unwrap_or_default();
		let digest = Sha256::digest(&bytes);
		format!("\"{}\"", hex::encode(&digest[..16]))
	}
}

/// Editorial workflow state of a CMS revision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EntryStatus {
	/// Work in progress, invisible to public readers.
	Draft,
	/// Awaiting human editorial review (`require_review_for` / agent draft).
	InReview,
	/// Active live revision served to public traffic.
	Published,
	/// Retired revision kept in immutable audit history.
	Archived,
}

/// Principal performing a CMS edit or publish action.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Actor {
	/// Human editor or reviewer signed into Studio or Cloud Console.
	Human { id: String },
	/// AI agent authenticating with a scoped CLI/MCP token.
	Agent { token_id: String },
	/// Automated system migration or scheduled publish job.
	System,
}

impl Actor {
	/// Returns `true` when this actor is an AI agent token.
	#[must_use]
	pub const fn is_agent(&self) -> bool {
		matches!(self, Self::Agent { .. })
	}
}

/// One published or draft CMS entry returned by stores and caches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentEntry {
	/// Stable slot key or collection entry key (`"about.office-photo"` or `"posts:hello-world"`).
	pub key: String,
	/// Content locale (`"en"`, `"fr"`, etc.).
	pub locale: String,
	/// Monotonic revision number starting at `1`.
	pub revision: u64,
	/// Schema version for forward-compatible evolution.
	pub schema_version: u32,
	/// Current editorial status.
	pub status: EntryStatus,
	/// Deterministic content `ETag` for `304 Not Modified` revalidation.
	pub etag: String,
	/// Cache tags invalidated when this entry changes.
	pub cache_tags: Vec<String>,
	/// Unix timestamp in milliseconds when this revision was updated.
	pub updated_at_ms: u64,
	/// Optional actor who authored this revision.
	pub author: Actor,
	/// Entry payload.
	pub value: SlotValue,
}

/// Immutable audit record stored for revision history and instant rollback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionRecord {
	/// Revision number (`1`, `2`, ...).
	pub revision: u64,
	/// Editorial status at the time this record was captured.
	pub status: EntryStatus,
	/// Authoring actor.
	pub author: Actor,
	/// Timestamp in Unix milliseconds.
	pub created_at_ms: u64,
	/// Optional human/agent commit message.
	pub note: Option<String>,
	/// Snapshot payload.
	pub value: SlotValue,
	/// Content `ETag` for this revision.
	pub etag: String,
}

/// Slug-rename `301` redirect table with chain flattening and cycle rejection.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedirectTable {
	/// Maps `old_path` -> `canonical_target_path`.
	routes: BTreeMap<String, String>,
}

impl RedirectTable {
	/// Registers a `301` redirect from `from` to `to`, flattening any chains
	/// (`a -> b`, then `b -> c` becomes `a -> c` and `b -> c`) and rejecting
	/// cycles (`a -> b -> a`).
	pub fn add_redirect(
		&mut self,
		from: impl Into<String>,
		to: impl Into<String>,
	) -> Result<(), String> {
		let from = from.into();
		let mut target = to.into();

		if from == target {
			return Err(format!(
				"redirect cycle detected: `{from}` cannot redirect to itself"
			));
		}

		// Follow existing chain from `target` to its canonical destination.
		let mut visited = BTreeSet::new();
		visited.insert(from.clone());
		while let Some(next) = self.routes.get(&target) {
			if !visited.insert(target.clone()) || next == &from {
				return Err(format!(
					"redirect cycle detected when linking `{from}` -> `{target}`"
				));
			}
			target.clone_from(next);
		}

		// If `target` itself previously redirected somewhere else we already resolved
		// it above; now flatten any existing entries that pointed to `from`.
		for dest in self.routes.values_mut() {
			if *dest == from {
				dest.clone_from(&target);
			}
		}

		// Remove any stale reverse entry if `target` used to be a source.
		self.routes.remove(&target);
		self.routes.insert(from, target);
		Ok(())
	}

	/// Resolves `path` to its canonical redirect target if renamed.
	#[must_use]
	pub fn resolve(&self, path: &str) -> Option<&str> {
		self.routes.get(path).map(String::as_str)
	}

	/// Returns all active redirects in sorted order.
	#[must_use]
	pub fn entries(&self) -> &BTreeMap<String, String> {
		&self.routes
	}
}

/// Summary metadata for a published site page/post used to generate RSS,
/// sitemaps, and `/llms.txt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SiteFeedItem {
	/// Article or page title.
	pub title: String,
	/// Path relative to the site origin (e.g. `"/posts/hello-world"`).
	pub path: String,
	/// Short summary/excerpt.
	pub summary: String,
	/// Publication date.
	pub published_on: Date,
	/// Locale tag (e.g. `"en"`).
	pub locale: String,
}

fn xml_escape(input: &str) -> String {
	let mut out = String::with_capacity(input.len());
	for ch in input.chars() {
		match ch {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			'"' => out.push_str("&quot;"),
			'\'' => out.push_str("&apos;"),
			other => out.push(other),
		}
	}
	out
}

/// Renders an RSS 2.0 XML feed for an attached CMS blog/site.
#[must_use]
pub fn render_rss_xml(
	site_title: &str,
	canonical_origin: &str,
	description: &str,
	items: &[SiteFeedItem],
) -> String {
	use std::fmt::Write as _;

	let origin = canonical_origin.trim_end_matches('/');
	let mut xml = format!(
		"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
		 <rss version=\"2.0\">\n\
		   <channel>\n\
		     <title>{}</title>\n\
		     <link>{}</link>\n\
		     <description>{}</description>\n",
		xml_escape(site_title),
		xml_escape(origin),
		xml_escape(description),
	);
	for item in items {
		let link = format!("{origin}{}", item.path);
		let _ = writeln!(
			xml,
			"    <item>\n\
			       <title>{}</title>\n\
			       <link>{}</link>\n\
			       <guid>{}</guid>\n\
			       <description>{}</description>\n\
			       <pubDate>{}</pubDate>\n\
			     </item>",
			xml_escape(&item.title),
			xml_escape(&link),
			xml_escape(&link),
			xml_escape(&item.summary),
			item.published_on,
		);
	}
	xml.push_str("  </channel>\n</rss>\n");
	xml
}

/// Renders a canonical `sitemap.xml` for an attached CMS site.
#[must_use]
pub fn render_sitemap_xml(canonical_origin: &str, items: &[SiteFeedItem]) -> String {
	use std::fmt::Write as _;

	let origin = canonical_origin.trim_end_matches('/');
	let mut xml = String::from(
		"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
		 <urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
	);
	for item in items {
		let loc = format!("{origin}{}", item.path);
		let _ = writeln!(
			xml,
			"  <url><loc>{}</loc><lastmod>{}</lastmod></url>",
			xml_escape(&loc),
			item.published_on,
		);
	}
	xml.push_str("</urlset>\n");
	xml
}

/// Renders an `/llms.txt` Markdown index of published content for AI agents.
#[must_use]
pub fn render_llms_txt(
	site_title: &str,
	canonical_origin: &str,
	description: &str,
	items: &[SiteFeedItem],
) -> String {
	use std::fmt::Write as _;

	let origin = canonical_origin.trim_end_matches('/');
	let mut md = format!("# {site_title}\n\n> {description}\n\n## Published Pages\n\n");
	for item in items {
		let _ = writeln!(
			md,
			"- [{}]({}{}): {}",
			item.title, origin, item.path, item.summary
		);
	}
	md
}
