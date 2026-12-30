//! Reactive-friendly state model for the lazy-loaded LeptosKit CMS Studio.
//!
//! Pure Rust with zero platform-specific dependencies — compiles cleanly for
//! `wasm32-unknown-unknown`, desktop/mobile native previews, and SSR tests.

use std::collections::BTreeMap;

use leptoskit_canvist::AnchoredComment;
use leptoskit_canvist::CanvasArtboard;
use leptoskit_canvist::CollabActorKind;
use leptoskit_canvist::CollabPresence;
use leptoskit_canvist::CollabRoom;
use leptoskit_cms::BlockDescriptor;
use leptoskit_cms::ContentRelease;
use leptoskit_cms::EntryStatus;
use leptoskit_cms::FreshnessPolicy;
use leptoskit_cms::MediaAssetRecord;
use leptoskit_cms::ZoneDocument;
use leptoskit_cms::slot_cache_tags;
use leptoskit_config::CmsCacheConfig;
use serde::Deserialize;
use serde::Serialize;

/// Top-level workspace tab in the CMS Studio shell.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StudioTab {
	/// Slot/collection browser + collaborative Canvist rich-text editor.
	#[default]
	Content,
	/// Drag-and-drop `cms::Zone` structured page builder + click-to-edit inspector.
	VisualBuilder,
	/// Canvist Canvas visual artboard & `OpenGraph` card designer.
	Canvas,
	/// Media library with accessible alt text, focal points, and GC refcounts.
	Media,
	/// Atomic Content Releases, scheduled publishes, diffs, and rollback.
	Releases,
	/// "Workings" developer drawer exposing Rust slot metadata, cache tags, CLI & MCP.
	Workings,
}

impl StudioTab {
	/// Every Studio tab in navigation order.
	pub const ALL: [Self; 6] = [
		Self::Content,
		Self::VisualBuilder,
		Self::Canvas,
		Self::Media,
		Self::Releases,
		Self::Workings,
	];

	/// Human-readable navigation label.
	#[must_use]
	pub const fn label(self) -> &'static str {
		match self {
			Self::Content => "Content",
			Self::VisualBuilder => "Visual Builder",
			Self::Canvas => "Canvas & OG",
			Self::Media => "Media",
			Self::Releases => "Releases",
			Self::Workings => "Workings",
		}
	}
}

/// Summary row displayed in the Studio slot/document browser.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotSummary {
	pub key: String,
	pub locale: String,
	pub rust_enum_hint: Option<String>,
	pub published_revision: u64,
	pub has_draft: bool,
	pub status: EntryStatus,
	pub freshness: FreshnessPolicy,
	pub published_preview: String,
	pub draft_preview: Option<String>,
}

/// Translation freshness indicator for one locale relative to `default_locale`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocaleHealth {
	pub locale: String,
	pub revision: Option<u64>,
	pub default_revision: u64,
	pub missing: bool,
	pub stale: bool,
}

/// Parsed preview-only click-to-edit source map (`cms:<slot>:block:<index>:<block_id>`
/// or `cms:<slot>`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClickToEditSelection {
	pub slot_key: String,
	pub block_index: Option<usize>,
	pub block_id: Option<String>,
}

impl ClickToEditSelection {
	/// Parses a `data-lk-cms-path` source-map string emitted in preview mode.
	#[must_use]
	pub fn parse(path: &str) -> Option<Self> {
		let rest = path.trim().strip_prefix("cms:")?;
		let parts: Vec<&str> = rest.split(':').collect();
		match parts.as_slice() {
			[slot] if !slot.is_empty() => Some(Self {
				slot_key: (*slot).to_owned(),
				block_index: None,
				block_id: None,
			}),
			[slot, "block", index_str, block_id] if !slot.is_empty() && !block_id.is_empty() => {
				let block_index = index_str.parse::<usize>().ok()?;
				Some(Self {
					slot_key: (*slot).to_owned(),
					block_index: Some(block_index),
					block_id: Some((*block_id).to_owned()),
				})
			}
			_ => None,
		}
	}
}

/// Media item view enriched with reference-counted GC safety data.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StudioMediaItem {
	pub record: MediaAssetRecord,
	pub reference_count: usize,
}

/// Transparent developer/agent diagnostics displayed inside the Workings drawer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkingsInspection {
	pub slot_key: String,
	pub locale: String,
	pub rust_enum_hint: String,
	pub effective_freshness: FreshnessPolicy,
	pub http_cache_control: String,
	pub cache_tags: Vec<String>,
	pub crdt_vector_clock: BTreeMap<String, u64>,
	pub cli_set_command: String,
	pub cli_publish_command: String,
	pub mcp_upsert_payload: String,
}

/// Complete serializable state snapshot rendered by [`crate::studio_app`].
#[derive(Clone, Debug)]
pub struct StudioState {
	pub space: String,
	pub environment: String,
	pub active_tab: StudioTab,
	pub default_locale: String,
	pub locales: Vec<String>,
	pub active_locale: String,
	pub slots: Vec<SlotSummary>,
	pub selected_slot: Option<String>,
	pub search_query: String,
	pub collab_room: Option<CollabRoom>,
	pub presence: Vec<CollabPresence>,
	pub comments: Vec<AnchoredComment>,
	pub block_palette: Vec<BlockDescriptor>,
	pub active_zone: ZoneDocument,
	pub selected_block_id: Option<String>,
	pub canvas_artboard: CanvasArtboard,
	pub canvas_bindings: BTreeMap<String, String>,
	pub media_items: Vec<StudioMediaItem>,
	pub releases: Vec<ContentRelease>,
	pub cache_config: CmsCacheConfig,
}

impl StudioState {
	/// Constructs a ready-to-use Studio state for `space` and `environment`.
	#[must_use]
	pub fn new(space: impl Into<String>, environment: impl Into<String>) -> Self {
		Self {
			space: space.into(),
			environment: environment.into(),
			active_tab: StudioTab::Content,
			default_locale: "en".to_owned(),
			locales: vec!["en".to_owned()],
			active_locale: "en".to_owned(),
			slots: Vec::new(),
			selected_slot: None,
			search_query: String::new(),
			collab_room: None,
			presence: Vec::new(),
			comments: Vec::new(),
			block_palette: Vec::new(),
			active_zone: ZoneDocument::default(),
			selected_block_id: None,
			canvas_artboard: CanvasArtboard::default(),
			canvas_bindings: BTreeMap::new(),
			media_items: Vec::new(),
			releases: Vec::new(),
			cache_config: CmsCacheConfig::default(),
		}
	}

	/// Returns slots matching `search_query` and `active_locale`.
	#[must_use]
	pub fn filtered_slots(&self) -> Vec<&SlotSummary> {
		let query = self.search_query.trim().to_ascii_lowercase();
		self.slots
			.iter()
			.filter(|slot| slot.locale == self.active_locale)
			.filter(|slot| {
				query.is_empty()
					|| slot.key.to_ascii_lowercase().contains(&query)
					|| slot.published_preview.to_ascii_lowercase().contains(&query)
					|| slot
						.rust_enum_hint
						.as_deref()
						.is_some_and(|hint| hint.to_ascii_lowercase().contains(&query))
			})
			.collect()
	}

	/// Returns the currently selected slot summary (or the first visible slot).
	#[must_use]
	pub fn active_slot(&self) -> Option<&SlotSummary> {
		if let Some(key) = &self.selected_slot
			&& let Some(found) = self
				.slots
				.iter()
				.find(|s| s.key == *key && s.locale == self.active_locale)
		{
			return Some(found);
		}
		self.slots.iter().find(|s| s.locale == self.active_locale)
	}

	/// Focuses the exact slot (and block, if present) referenced by a preview
	/// click-to-edit `data-lk-cms-path` source map.
	pub fn select_from_preview_path(&mut self, source_map: &str) -> Option<ClickToEditSelection> {
		let parsed = ClickToEditSelection::parse(source_map)?;
		self.selected_slot = Some(parsed.slot_key.clone());
		if let Some(block_id) = &parsed.block_id {
			self.selected_block_id = Some(block_id.clone());
			self.active_tab = StudioTab::VisualBuilder;
		} else {
			self.active_tab = StudioTab::Content;
		}
		Some(parsed)
	}

	/// Drag-and-drop reorders a block inside `active_zone`.
	pub fn move_zone_block(&mut self, block_id: &str, to_index: usize) -> bool {
		let Some(from_index) = self
			.active_zone
			.blocks
			.iter()
			.position(|b| b.id == block_id)
		else {
			return false;
		};
		self.active_zone.move_block(from_index, to_index)
	}

	/// Toggles desktop & mobile visibility of a block in `active_zone` without
	/// deleting its props.
	pub fn toggle_zone_block_visibility(&mut self, block_id: &str) -> bool {
		if let Some(block) = self
			.active_zone
			.blocks
			.iter_mut()
			.find(|b| b.id == block_id)
		{
			let next = !(block.visible_desktop || block.visible_mobile);
			block.visible_desktop = next;
			block.visible_mobile = next;
			return true;
		}
		false
	}

	/// Computes per-locale translation health for `slot_key` compared to `default_locale`.
	#[must_use]
	pub fn compute_locale_health(&self, slot_key: &str) -> Vec<LocaleHealth> {
		let default_rev = self
			.slots
			.iter()
			.find(|s| s.key == slot_key && s.locale == self.default_locale)
			.map_or(0, |s| s.published_revision);

		self.locales
			.iter()
			.map(|locale| {
				let rev = self
					.slots
					.iter()
					.find(|s| s.key == slot_key && s.locale == *locale)
					.map(|s| s.published_revision);
				let missing = rev.is_none();
				let stale = rev.is_some_and(|r| r < default_rev);
				LocaleHealth {
					locale: locale.clone(),
					revision: rev,
					default_revision: default_rev,
					missing,
					stale,
				}
			})
			.collect()
	}

	/// Counts connected human editors and AI agents currently in the draft room.
	#[must_use]
	pub fn presence_counts(&self) -> (usize, usize) {
		let humans = self
			.presence
			.iter()
			.filter(|p| p.actor_kind == CollabActorKind::Human)
			.count();
		let agents = self
			.presence
			.iter()
			.filter(|p| p.actor_kind == CollabActorKind::Agent)
			.count();
		(humans, agents)
	}

	/// Builds the transparent Workings drawer inspection for the active slot.
	#[must_use]
	pub fn inspect_workings(&self) -> Option<WorkingsInspection> {
		let slot = self.active_slot()?;
		let effective_freshness = slot.freshness.resolve(&self.cache_config, &slot.key);
		let http_cache_control = effective_freshness.http_cache_control();
		let cache_tags = if effective_freshness.forbids_stale() {
			Vec::new()
		} else {
			slot_cache_tags(&self.space, &self.environment, &slot.locale, &slot.key)
		};
		let crdt_vector_clock = self
			.collab_room
			.as_ref()
			.map(|room| room.snapshot().state_vector)
			.unwrap_or_default();
		let rust_enum_hint = slot
			.rust_enum_hint
			.clone()
			.unwrap_or_else(|| format!("CmsSlotKey(\"{}\")", slot.key));
		let cli_set_command = format!(
			"lk cms set {} \"<updated content>\" --locale {} --draft",
			slot.key, slot.locale
		);
		let cli_publish_command = format!("lk cms publish {} --locale {}", slot.key, slot.locale);
		let mcp_upsert_payload = serde_json::json!({
			"tool": "cms_upsert_draft",
			"arguments": {
				"key": slot.key,
				"locale": slot.locale,
				"markdown": "<updated markdown>"
			}
		})
		.to_string();

		Some(WorkingsInspection {
			slot_key: slot.key.clone(),
			locale: slot.locale.clone(),
			rust_enum_hint,
			effective_freshness,
			http_cache_control,
			cache_tags,
			crdt_vector_clock,
			cli_set_command,
			cli_publish_command,
			mcp_upsert_payload,
		})
	}
}
