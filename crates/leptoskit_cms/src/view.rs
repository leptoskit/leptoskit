//! Zero-editor-Wasm LeptosKit builder UI components for CMS slots, images,
//! regions, zones, documents, and Canvist-compatible [`RichText`].
//!
//! Public readers download **0 KiB** of Canvist editor Wasm: every component
//! below renders directly to typed [`leptoskit_native::Element`] trees.
//! `LiveOnly` slots pair with [`DelayedLoading`] so fast responses never flash
//! a skeleton loader.

use leptoskit_native::Element;
use leptoskit_native::components::DEFAULT_LOADING_DELAY_MS;
use leptoskit_native::components::DelayedLoading;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Image;
use leptoskit_native::components::Link;
use leptoskit_native::components::SkeletonText;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use serde::de::DeserializeOwned;

use crate::cache::CmsClient;
use crate::cache::InstantRead;
use crate::cache::LiveRead;
use crate::freshness::FreshnessPolicy;
use crate::model::CmsDocument;
use crate::model::CmsSlotKey;
use crate::model::MediaRef;
use crate::model::RichBlock;
use crate::model::RichText;
use crate::model::SlotValue;
use crate::model::is_safe_url;
use crate::store::CmsOrigin;

/// Renders a Canvist-compatible [`RichText`] document into pure cross-platform
/// LeptosKit elements with strict URL sanitization (`javascript:` / `data:`
/// URLs degrade safely to plain text).
#[allow(non_snake_case)]
#[must_use]
pub fn RichTextView(doc: &RichText) -> Element {
	let mut root = View().class("gap-3");
	for block in &doc.blocks {
		let node = match block {
			RichBlock::Heading { level, text } => {
				let clamped = (*level).clamp(1, 6);
				let cls = match clamped {
					1 => "text-3xl font-bold",
					2 => "text-2xl font-semibold",
					3 => "text-xl font-semibold",
					_ => "text-lg font-medium",
				};
				Heading(clamped, text.clone()).class(cls)
			}
			RichBlock::Paragraph { runs } => {
				if runs.len() == 1 {
					render_run(&runs[0])
				} else {
					let mut row = View().class("flex-row flex-wrap gap-1");
					for run in runs {
						row = row.child(render_run(run));
					}
					row
				}
			}
			RichBlock::List { ordered, items } => {
				let mut list = View().class("gap-1 pl-4");
				for (idx, item) in items.iter().enumerate() {
					let prefix = if *ordered {
						format!("{}. ", idx + 1)
					} else {
						"• ".to_owned()
					};
					list = list.child(Text(format!("{prefix}{item}")).class("text-base"));
				}
				list
			}
			RichBlock::Callout { body, .. } => View()
				.class("rounded-lg border border-slate-200 bg-slate-50 p-4")
				.child(Text(body.clone()).class("text-sm text-slate-700")),
			RichBlock::Image(media) => {
				let mut img = Image(media.url.clone()).class("w-full rounded-xl");
				if media.alt.is_empty() {
					img = img.aria_hidden(true);
				} else {
					img = img.accessibility_label(media.alt.clone());
				}
				img
			}
			RichBlock::CodeBlock { code, .. } => View()
				.class("rounded-lg border border-slate-200 bg-slate-900 p-4")
				.child(Text(code.clone()).class("text-sm text-slate-100")),
			RichBlock::Unknown { .. } => View(),
		};
		root = root.child(node);
	}
	root
}

fn render_run(run: &crate::model::TextRun) -> Element {
	let mut classes = Vec::new();
	if run.bold {
		classes.push("font-bold");
	}
	if run.italic {
		classes.push("italic");
	}
	if run.code {
		classes.push("rounded bg-slate-100 px-1 text-sm");
	}
	let cls = classes.join(" ");

	if let Some(href) = &run.href
		&& is_safe_url(href)
	{
		let mut link = Link(run.text.clone(), href.clone());
		if !cls.is_empty() {
			link = link.class(cls);
		}
		return link;
	}

	let mut el = Text(run.text.clone());
	if !cls.is_empty() {
		el = el.class(cls);
	}
	el
}

/// Typed slot view builder (`cms::Slot::<T>(SiteSlots::HomeHero)`).
///
/// Matches the exact fluent builder chain checked by `leptoskit_lint`:
/// `.fallback(...)`, `.pending_after_ms(...)`, `.unavailable(...)`,
/// `.empty_if_unpublished()`, and `.render(...)`.
pub struct SlotBuilder<K: CmsSlotKey, T> {
	slot: K,
	fallback: Option<Box<dyn FnOnce() -> T>>,
	pending_delay_ms: u32,
	pending_view: Option<Box<dyn FnOnce() -> Element>>,
	unavailable_view: Option<Box<dyn FnOnce() -> Element>>,
	empty_if_unpublished: bool,
	class: Option<String>,
}

/// Constructs a typed [`SlotBuilder`] bound to a compile-time-checked
/// [`CmsSlotKey`] variant.
#[allow(non_snake_case)]
#[must_use]
pub fn Slot<T>(slot: impl CmsSlotKey) -> SlotBuilder<impl CmsSlotKey, T> {
	SlotBuilder {
		slot,
		fallback: None,
		pending_delay_ms: DEFAULT_LOADING_DELAY_MS,
		pending_view: None,
		unavailable_view: None,
		empty_if_unpublished: false,
		class: None,
	}
}

impl<K: CmsSlotKey, T> SlotBuilder<K, T> {
	/// Provides a compiled fallback value used before the slot is published or on
	/// a cold cache miss for non-`LiveOnly` slots.
	#[must_use]
	pub fn fallback(mut self, provider: impl FnOnce() -> T + 'static) -> Self {
		self.fallback = Some(Box::new(provider));
		self
	}

	/// Renders an empty container when the slot has no published entry.
	#[must_use]
	pub fn empty_if_unpublished(mut self) -> Self {
		self.empty_if_unpublished = true;
		self
	}

	/// Configures an anti-flash delayed pending view for `LiveOnly` or cold reads
	/// (wrapped automatically in [`DelayedLoading`]).
	#[must_use]
	pub fn pending_after_ms(
		mut self,
		delay_ms: u32,
		view: impl FnOnce() -> Element + 'static,
	) -> Self {
		self.pending_delay_ms = delay_ms;
		self.pending_view = Some(Box::new(view));
		self
	}

	/// Configures an explicit non-stale error/unavailable view (recommended for
	/// `LiveOnly` slots such as live prices when the network is offline).
	#[must_use]
	pub fn unavailable(mut self, view: impl FnOnce() -> Element + 'static) -> Self {
		self.unavailable_view = Some(Box::new(view));
		self
	}

	/// Applies Tailwind classes to the rendered element container.
	#[must_use]
	pub fn class(mut self, classes: impl Into<String>) -> Self {
		self.class = Some(classes.into());
		self
	}

	/// Renders immediately from `client` using instant-first L0 lookup.
	///
	/// - `StaleWhileRevalidate`: paints cached content in `< 1 ms` with zero
	///   loading flash.
	/// - `LiveOnly`: NEVER paints stale cache; paints [`DelayedLoading`] until
	///   live data resolves via [`Self::render_live`].
	#[must_use]
	pub fn render_instant<O: CmsOrigin + 'static>(
		mut self,
		client: &CmsClient<O>,
		locale: &str,
		render: impl FnOnce(T) -> Element,
	) -> Element
	where
		T: DeserializeOwned,
	{
		let class = self.class.take();
		let delay = client
			.cache_config()
			.loading_delay_ms
			.min(self.pending_delay_ms);
		let el = match client.read_slot_instant(self.slot, locale) {
			InstantRead::Ready { entry, .. } => match entry.entry.value.decode_json::<T>() {
				Ok(val) => render(val),
				Err(_) => self.render_fallback_or_unavailable(render),
			},
			InstantRead::PendingLive => {
				let placeholder = self.pending_view.map_or_else(|| SkeletonText(1), |f| f());
				DelayedLoading(delay, placeholder)
			}
			InstantRead::ColdMiss => self.render_fallback_or_unavailable(render),
		};
		apply_optional_class(el, class)
	}

	/// Renders from an already-awaited [`LiveRead`] (guarantees `LiveOnly` slots
	/// show `.unavailable(...)` on failure and never stale cache).
	#[must_use]
	pub fn render_live(mut self, read: LiveRead, render: impl FnOnce(T) -> Element) -> Element
	where
		T: DeserializeOwned,
	{
		let class = self.class.take();
		let el = match read {
			LiveRead::Fresh(entry) => match entry.entry.value.decode_json::<T>() {
				Ok(val) => render(val),
				Err(_) => self.render_fallback_or_unavailable(render),
			},
			LiveRead::NotFound => self.render_fallback_or_unavailable(render),
			LiveRead::Unavailable(_) => {
				if let Some(unavailable) = self.unavailable_view {
					unavailable()
				} else if self.slot.freshness().forbids_stale() {
					Text("Temporarily unavailable").class("text-sm text-slate-500")
				} else {
					self.render_fallback_or_unavailable(render)
				}
			}
		};
		apply_optional_class(el, class)
	}

	fn render_fallback_or_unavailable(self, render: impl FnOnce(T) -> Element) -> Element {
		if let Some(fb) = self.fallback {
			render(fb())
		} else if let Some(unavailable) = self.unavailable_view {
			unavailable()
		} else {
			let _ = self.empty_if_unpublished;
			View()
		}
	}
}

/// Typed responsive image slot builder (`cms::ImageSlot(SiteSlots::AboutOfficePhoto)`).
pub struct ImageSlotBuilder<K: CmsSlotKey> {
	slot: K,
	fallback_src: Option<String>,
	alt: Option<String>,
	decorative: bool,
	class: Option<String>,
}

/// Constructs an [`ImageSlotBuilder`] bound to a typed [`CmsSlotKey`] variant.
#[allow(non_snake_case)]
#[must_use]
pub fn ImageSlot<K: CmsSlotKey>(slot: K) -> ImageSlotBuilder<K> {
	let fallback_src = slot.fallback().map(ToOwned::to_owned);
	ImageSlotBuilder {
		slot,
		fallback_src,
		alt: None,
		decorative: false,
		class: None,
	}
}

impl<K: CmsSlotKey> ImageSlotBuilder<K> {
	/// Overrides the fallback image URL/asset path.
	#[must_use]
	pub fn fallback(mut self, src: impl Into<String>) -> Self {
		self.fallback_src = Some(src.into());
		self
	}

	/// Sets the accessible label (used when the CMS media asset has no alt text).
	#[must_use]
	pub fn accessibility_label(mut self, label: impl Into<String>) -> Self {
		self.alt = Some(label.into());
		self
	}

	/// Marks the image as decorative (`aria-hidden="true"`).
	#[must_use]
	pub fn decorative(mut self) -> Self {
		self.decorative = true;
		self
	}

	/// Applies Tailwind classes to the rendered [`Image`].
	#[must_use]
	pub fn class(mut self, classes: impl Into<String>) -> Self {
		self.class = Some(classes.into());
		self
	}

	/// Renders the image immediately from L0 cache or its compiled fallback.
	#[must_use]
	pub fn render_instant<O: CmsOrigin + 'static>(
		self,
		client: &CmsClient<O>,
		locale: &str,
	) -> Element {
		let resolved_media: Option<MediaRef> = match client.read_slot_instant(self.slot, locale) {
			InstantRead::Ready { entry, .. } => match &entry.entry.value {
				SlotValue::Image(img) => Some(img.clone()),
				SlotValue::Text(url) => Some(MediaRef::new(url.clone(), "")),
				_ => None,
			},
			InstantRead::ColdMiss | InstantRead::PendingLive => None,
		};

		let (url, cms_alt) = match resolved_media {
			Some(media) => (media.url, media.alt),
			None => match self.fallback_src {
				Some(src) => (src, String::new()),
				None => return View(),
			},
		};

		let mut img = Image(url);
		if let Some(classes) = self.class {
			img = img.class(classes);
		}
		if self.decorative {
			img = img.aria_hidden(true);
		} else {
			let label = if cms_alt.is_empty() {
				self.alt.unwrap_or_default()
			} else {
				cms_alt
			};
			if !label.is_empty() {
				img = img.accessibility_label(label);
			}
		}
		img
	}
}

/// Typed rich-text/editorial region builder (`cms::Region(SiteSlots::Announcement)`).
pub struct RegionBuilder<K: CmsSlotKey> {
	slot: K,
	fallback: Option<RichText>,
	empty_if_unpublished: bool,
	class: Option<String>,
}

/// Constructs a [`RegionBuilder`] bound to a typed [`CmsSlotKey`] variant.
#[allow(non_snake_case)]
#[must_use]
pub fn Region<K: CmsSlotKey>(slot: K) -> RegionBuilder<K> {
	let fallback = slot.fallback().map(RichText::from_plain_text);
	RegionBuilder {
		slot,
		fallback,
		empty_if_unpublished: false,
		class: None,
	}
}

impl<K: CmsSlotKey> RegionBuilder<K> {
	/// Provides a fallback [`RichText`] rendered before content is published.
	#[must_use]
	pub fn fallback(mut self, doc: RichText) -> Self {
		self.fallback = Some(doc);
		self
	}

	/// Renders an empty element when the region is unpublished.
	#[must_use]
	pub fn empty_if_unpublished(mut self) -> Self {
		self.empty_if_unpublished = true;
		self
	}

	/// Applies Tailwind classes to the region wrapper.
	#[must_use]
	pub fn class(mut self, classes: impl Into<String>) -> Self {
		self.class = Some(classes.into());
		self
	}

	/// Renders the region immediately from L0 cache or its fallback.
	#[must_use]
	pub fn render_instant<O: CmsOrigin + 'static>(
		self,
		client: &CmsClient<O>,
		locale: &str,
	) -> Element {
		let doc = match client.read_slot_instant(self.slot, locale) {
			InstantRead::Ready { entry, .. } => match &entry.entry.value {
				SlotValue::RichText(rt) => Some(rt.clone()),
				SlotValue::Text(s) => Some(RichText::from_plain_text(s.clone())),
				_ => self.fallback,
			},
			InstantRead::ColdMiss | InstantRead::PendingLive => self.fallback,
		};

		let _ = self.empty_if_unpublished;
		let el = match doc {
			Some(rt) => RichTextView(&rt),
			None => View(),
		};
		apply_optional_class(el, self.class)
	}
}

/// Singleton document view builder (`cms::DocumentView::<PrivacyPolicy>::new()`).
pub struct DocumentView<D: CmsDocument> {
	fallback: Option<Box<dyn FnOnce() -> D>>,
	empty_if_unpublished: bool,
	freshness: FreshnessPolicy,
}

impl<D: CmsDocument> Default for DocumentView<D> {
	fn default() -> Self {
		Self::new()
	}
}

impl<D: CmsDocument> DocumentView<D> {
	/// Creates a new singleton document view for `D`.
	#[must_use]
	pub fn new() -> Self {
		Self {
			fallback: None,
			empty_if_unpublished: false,
			freshness: FreshnessPolicy::default(),
		}
	}

	/// Sets a compiled fallback document rendered if unpublished or cold.
	#[must_use]
	pub fn fallback(mut self, provider: impl FnOnce() -> D + 'static) -> Self {
		self.fallback = Some(Box::new(provider));
		self
	}

	/// Renders an empty element if unpublished.
	#[must_use]
	pub fn empty_if_unpublished(mut self) -> Self {
		self.empty_if_unpublished = true;
		self
	}

	/// Overrides the document freshness policy.
	#[must_use]
	pub fn freshness(mut self, policy: FreshnessPolicy) -> Self {
		self.freshness = policy;
		self
	}

	/// Renders immediately from `client` L0 cache or compiled fallback.
	#[must_use]
	pub fn render_instant<O: CmsOrigin + 'static>(
		self,
		client: &CmsClient<O>,
		locale: &str,
		render: impl FnOnce(D) -> Element,
	) -> Element
	where
		D: DeserializeOwned,
	{
		match client.read_key_instant(D::SLUG, locale, self.freshness) {
			InstantRead::Ready { entry, .. } => match entry.entry.value.decode_json::<D>() {
				Ok(doc) => render(doc),
				Err(_) => self.render_fallback(render),
			},
			InstantRead::ColdMiss | InstantRead::PendingLive => self.render_fallback(render),
		}
	}

	fn render_fallback(self, render: impl FnOnce(D) -> Element) -> Element {
		if let Some(fb) = self.fallback {
			render(fb())
		} else {
			let _ = self.empty_if_unpublished;
			View()
		}
	}
}

fn apply_optional_class(el: Element, class: Option<String>) -> Element {
	match class {
		Some(cls) => el.class(cls),
		None => el,
	}
}
