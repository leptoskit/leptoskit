//! Structured visual page-builder blocks (`CmsBlock`, `BlockRegistry`,
//! `ZoneDocument`, and `cms::Zone`) with allowlisted Rust components and
//! preview-only click-to-edit visual source maps.

use std::collections::BTreeMap;
use std::sync::Arc;

use leptoskit_native::Element;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use serde::Deserialize;
use serde::Serialize;

use crate::CmsClient;
use crate::CmsOrigin;
use crate::CmsSlotKey;
use crate::InstantRead;
use crate::SlotValue;

/// Trait implemented by `#[derive(cms::Block)]` for typed visual page-builder
/// sections registered into a [`BlockRegistry`].
pub trait CmsBlock: Sized {
	/// Stable machine identifier (for example `"hero-banner"`).
	const KIND: &'static str;
	/// Human-readable title displayed in the CMS Studio block palette.
	const TITLE: &'static str;
	/// Studio palette category (for example `"Marketing"`, `"Content"`, `"Social Proof"`).
	const CATEGORY: &'static str;
	/// Lightweight JSON schema description of the block's fields.
	const SCHEMA_JSON: &'static str;
}

/// Runtime descriptor exported in `cms://schema` and Studio block palettes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockDescriptor {
	pub kind: String,
	pub title: String,
	pub category: String,
	pub schema_json: String,
}

/// One placed section inside a structured [`ZoneDocument`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneBlockInstance {
	/// Unique instance ID within the zone (for reordering and click-to-edit paths).
	pub id: String,
	/// Registered block kind matching [`CmsBlock::KIND`].
	pub kind: String,
	/// Optional named layout variant (e.g. `"split"`, `"centered"`).
	#[serde(default)]
	pub variant: Option<String>,
	/// Responsive visibility toggle for desktop viewports.
	#[serde(default = "default_true")]
	pub visible_desktop: bool,
	/// Responsive visibility toggle for mobile viewports.
	#[serde(default = "default_true")]
	pub visible_mobile: bool,
	/// Serialized JSON props decoded into the compiled Rust block struct.
	pub props_json: String,
}

const fn default_true() -> bool {
	true
}

/// Ordered list of allowlisted sections edited in the Studio drag-and-drop Zone
/// builder and rendered by [`Zone`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ZoneDocument {
	#[serde(default = "default_schema_version")]
	pub schema_version: u32,
	#[serde(default)]
	pub blocks: Vec<ZoneBlockInstance>,
}

const fn default_schema_version() -> u32 {
	1
}

impl ZoneDocument {
	/// Moves block at `from_index` to `to_index` (bounds-safe drag-and-drop reorder).
	pub fn move_block(&mut self, from_index: usize, to_index: usize) -> bool {
		if from_index >= self.blocks.len() || to_index >= self.blocks.len() {
			return false;
		}
		let block = self.blocks.remove(from_index);
		self.blocks.insert(to_index, block);
		true
	}

	/// Encodes this zone document as a [`SlotValue::Json`].
	///
	/// # Errors
	///
	/// Returns a JSON serialization error if encoding fails.
	pub fn to_slot_value(&self) -> Result<SlotValue, serde_json::Error> {
		SlotValue::from_json(self)
	}
}

type BlockRenderer = Arc<dyn Fn(&str) -> Result<Element, String> + Send + Sync>;

/// Strict compile-time allowlist of Rust sections renderable inside [`Zone`].
///
/// Unregistered or unknown block kinds are safely skipped during public render
/// (preserving forward compatibility during rolling deploys and blocking
/// arbitrary widget injection).
#[derive(Default, Clone)]
pub struct BlockRegistry {
	descriptors: BTreeMap<String, BlockDescriptor>,
	renderers: BTreeMap<String, BlockRenderer>,
}

impl std::fmt::Debug for BlockRegistry {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("BlockRegistry")
			.field("kinds", &self.descriptors.keys().collect::<Vec<_>>())
			.finish_non_exhaustive()
	}
}

impl BlockRegistry {
	/// Creates an empty block allowlist registry.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Registers a typed `#[derive(cms::Block)]` struct and its pure builder renderer.
	pub fn register<B, F>(&mut self, render: F) -> &mut Self
	where
		B: CmsBlock + for<'de> Deserialize<'de> + 'static,
		F: Fn(B) -> Element + Send + Sync + 'static,
	{
		let kind = B::KIND.to_owned();
		self.descriptors.insert(
			kind.clone(),
			BlockDescriptor {
				kind: kind.clone(),
				title: B::TITLE.to_owned(),
				category: B::CATEGORY.to_owned(),
				schema_json: B::SCHEMA_JSON.to_owned(),
			},
		);
		self.renderers.insert(
			kind,
			Arc::new(move |raw_json: &str| {
				let parsed: B = serde_json::from_str(raw_json).map_err(|e| e.to_string())?;
				Ok(render(parsed))
			}),
		);
		self
	}

	/// Returns all registered block descriptors for `cms://schema` and Studio.
	#[must_use]
	pub fn descriptors(&self) -> Vec<BlockDescriptor> {
		self.descriptors.values().cloned().collect()
	}

	/// Renders a single [`ZoneBlockInstance`] if its kind is allowlisted.
	#[must_use]
	pub fn render_instance(&self, instance: &ZoneBlockInstance) -> Option<Element> {
		let renderer = self.renderers.get(&instance.kind)?;
		renderer(&instance.props_json).ok()
	}
}

/// Builder for a structured drag-and-drop visual `cms::Zone(LandingZones::Main)`.
pub struct ZoneBuilder<K: CmsSlotKey> {
	slot: K,
	class: Option<String>,
	preview_mode: bool,
	empty_if_unpublished: bool,
	fallback: Option<Box<dyn FnOnce() -> Element>>,
}

/// Creates a structured visual zone builder bound to typed slot enum `K`.
#[allow(non_snake_case)]
#[must_use]
pub fn Zone<K: CmsSlotKey>(slot: K) -> ZoneBuilder<K> {
	ZoneBuilder {
		slot,
		class: None,
		preview_mode: false,
		empty_if_unpublished: false,
		fallback: None,
	}
}

impl<K: CmsSlotKey> ZoneBuilder<K> {
	/// Applies Tailwind classes to the outer zone container.
	#[must_use]
	pub fn class(mut self, classes: impl Into<String>) -> Self {
		self.class = Some(classes.into());
		self
	}

	/// Enables click-to-edit visual source maps (`data-lk-cms-path` markers)
	/// strictly for signed preview sessions; NEVER enable on cached public traffic.
	#[must_use]
	pub const fn preview_mode(mut self, enabled: bool) -> Self {
		self.preview_mode = enabled;
		self
	}

	/// Renders an empty container when no published zone document exists.
	#[must_use]
	pub const fn empty_if_unpublished(mut self) -> Self {
		self.empty_if_unpublished = true;
		self
	}

	/// Provides a compiled fallback view when the zone is not yet published.
	#[must_use]
	pub fn fallback<F: FnOnce() -> Element + 'static>(mut self, fallback: F) -> Self {
		self.fallback = Some(Box::new(fallback));
		self
	}

	/// Renders the zone synchronously from `client`'s L0 instant cache using
	/// allowlisted components in `registry`.
	#[must_use]
	pub fn render_instant<O: CmsOrigin + 'static>(
		mut self,
		client: &CmsClient<O>,
		locale: &str,
		registry: &BlockRegistry,
	) -> Element {
		let class = self.class.take().unwrap_or_else(|| "gap-8".to_owned());
		let key = self.slot.key();
		if let InstantRead::Ready { entry, .. } = client.read_slot_instant(self.slot, locale)
			&& let Ok(doc) = entry.entry.value.decode_json::<ZoneDocument>()
		{
			let mut container = View().class(class);
			for (idx, instance) in doc.blocks.iter().enumerate() {
				if let Some(el) = registry.render_instance(instance) {
					if self.preview_mode {
						let marker = format!("cms:{key}:block:{idx}:{}", instance.id);
						container = container.child(
							View()
								.class("gap-1")
								.child(Text(marker).class("text-xs text-slate-400"))
								.child(el),
						);
					} else {
						container = container.child(el);
					}
				}
			}
			return container;
		}

		if let Some(fb) = self.fallback.take() {
			return fb();
		}
		if self.empty_if_unpublished {
			return View();
		}
		View().class(class)
	}
}
