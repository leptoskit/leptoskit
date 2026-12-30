//! Instant-first, type-safe CMS runtime for LeptosKit.
//!
//! - Declare CMS slots with `#[derive(cms::Slots)]`, singleton documents with
//!   `#[derive(cms::Document)]`, and collections with `#[derive(cms::Collection)]`.
//! - Default [`FreshnessPolicy::StaleWhileRevalidate`] + L0/L1 snapshots
//!   (`leptoskit_wire` LKW v1 + LZ4) render real content in `< 1 ms` even on
//!   terrible or offline connections while refreshing silently via singleflight
//!   revalidation.
//! - Opt out per slot with `#[cms(freshness = "live-only")]` or
//!   `[cms.cache].live_only_slots` for live prices/inventory that must never
//!   display stale cached data, paired with anti-flash `DelayedLoading`.

#![deny(unsafe_code)]

pub mod cache;
pub mod freshness;
pub mod model;
pub mod store;
pub mod view;

pub use cache::CachedEntry;
pub use cache::CmsCacheStats;
pub use cache::CmsClient;
pub use cache::CmsSnapshotEnvelope;
pub use cache::FileSnapshotStore;
pub use cache::InstantRead;
pub use cache::LiveRead;
pub use cache::MemorySnapshotStore;
pub use cache::SnapshotStore;
pub use cache::decode_snapshot_wire;
pub use cache::encode_snapshot_wire;
pub use freshness::CacheDecision;
pub use freshness::FreshnessPolicy;
pub use freshness::entry_cache_tags;
pub use freshness::slot_cache_tags;
pub use leptoskit_cms_macros::Collection;
pub use leptoskit_cms_macros::Document;
pub use leptoskit_cms_macros::Slots;
pub use model::Actor;
pub use model::CanvasLayer;
pub use model::CanvasScene;
pub use model::CmsCollection;
pub use model::CmsDocument;
pub use model::CmsSlotKey;
pub use model::ContentEntry;
pub use model::Date;
pub use model::EntryStatus;
pub use model::MediaRef;
pub use model::RedirectTable;
pub use model::RevisionRecord;
pub use model::RichBlock;
pub use model::RichText;
pub use model::SiteFeedItem;
pub use model::SlotDescriptor;
pub use model::SlotKind;
pub use model::SlotValue;
pub use model::Slug;
pub use model::TextRun;
pub use model::is_safe_url;
pub use model::render_llms_txt;
pub use model::render_rss_xml;
pub use model::render_sitemap_xml;
pub use store::CmsError;
pub use store::CmsOrigin;
pub use store::FileCmsOrigin;
pub use store::InvalidationEvent;
pub use store::MemoryCmsOrigin;
pub use store::OriginFetch;
pub use store::OriginFuture;
pub use store::SimulatedNetworkOrigin;
pub use view::DocumentView;
pub use view::ImageSlot;
pub use view::ImageSlotBuilder;
pub use view::Region;
pub use view::RegionBuilder;
pub use view::RichTextView;
pub use view::Slot;
pub use view::SlotBuilder;

/// Convenient re-exports for apps using `leptoskit_cms`.
pub mod prelude {
	pub use crate::Actor;
	pub use crate::CmsClient;
	pub use crate::CmsCollection;
	pub use crate::CmsDocument;
	pub use crate::CmsSlotKey;
	pub use crate::Collection;
	pub use crate::Date;
	pub use crate::Document;
	pub use crate::DocumentView;
	pub use crate::FreshnessPolicy;
	pub use crate::ImageSlot;
	pub use crate::InstantRead;
	pub use crate::LiveRead;
	pub use crate::MediaRef;
	pub use crate::Region;
	pub use crate::RichText;
	pub use crate::RichTextView;
	pub use crate::Slot;
	pub use crate::SlotValue;
	pub use crate::Slots;
	pub use crate::Slug;
}
