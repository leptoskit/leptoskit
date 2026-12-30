//! Hardened CMS media pipeline: magic-byte sniffing, EXIF metadata stripping,
//! XSS upload blocking, content-addressed SHA-256 storage, responsive format
//! metadata (`avif`/`webp`), and revision-safe reference-counted GC.

use std::collections::BTreeMap;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::RwLock;

use serde::Deserialize;
use serde::Serialize;
use sha2::Digest;
use sha2::Sha256;

use crate::MediaRef;
use crate::MemoryCmsOrigin;
use crate::SlotValue;

/// Default retention grace period before soft-deleted unreferenced media is
/// permanently reclaimed (30 days in milliseconds).
pub const DEFAULT_GC_GRACE_MS: u64 = 30 * 24 * 60 * 60 * 1_000;

/// Verified image format detected strictly from binary magic bytes (never from
/// trusting the filename extension or client `Content-Type`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DetectedMediaFormat {
	Png,
	Jpeg,
	Webp,
	Avif,
	Gif,
}

impl DetectedMediaFormat {
	/// Canonical MIME type emitted in HTTP responses.
	#[must_use]
	pub const fn mime_type(self) -> &'static str {
		match self {
			Self::Png => "image/png",
			Self::Jpeg => "image/jpeg",
			Self::Webp => "image/webp",
			Self::Avif => "image/avif",
			Self::Gif => "image/gif",
		}
	}

	/// Canonical file extension.
	#[must_use]
	pub const fn ext(self) -> &'static str {
		match self {
			Self::Png => "png",
			Self::Jpeg => "jpg",
			Self::Webp => "webp",
			Self::Avif => "avif",
			Self::Gif => "gif",
		}
	}
}

/// Errors returned by [`MediaPipeline`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MediaError {
	#[error("upload exceeds max size ({bytes} B > {limit} B)")]
	TooLarge { bytes: usize, limit: usize },
	#[error("rejected unsupported or disguised upload (failed magic-byte image verification)")]
	UnsupportedOrDisguised,
	#[error("SVG/HTML/script uploads are rejected to prevent origin XSS")]
	UnsafeMarkupRejected,
	#[error("accessible `alt` text is required for uploaded CMS media")]
	MissingAltText,
	#[error("media asset `{0}` is still referenced by {1} live/historical revision(s)")]
	StillReferenced(String, usize),
	#[error("media asset `{0}` not found")]
	NotFound(String),
}

/// Stored content-addressed media asset metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaAssetRecord {
	pub sha256: String,
	pub format: DetectedMediaFormat,
	pub byte_len: usize,
	pub alt: String,
	pub exif_stripped: bool,
	/// Focal point percentage (`0..=100`, default `(50, 50)`).
	pub focal_x: u8,
	pub focal_y: u8,
	pub uploaded_at_ms: u64,
	pub soft_deleted_at_ms: Option<u64>,
	pub media_ref: MediaRef,
}

#[derive(Debug, Clone)]
struct StoredBlob {
	record: MediaAssetRecord,
	bytes: Vec<u8>,
}

/// Hardened in-process media registry with magic-byte validation, EXIF
/// stripping, security headers, and revision-safe reference-counted GC.
#[derive(Debug, Clone)]
pub struct MediaPipeline {
	max_upload_bytes: usize,
	strip_exif: bool,
	require_alt: bool,
	public_base_path: String,
	blobs: Arc<RwLock<BTreeMap<String, StoredBlob>>>,
}

impl Default for MediaPipeline {
	fn default() -> Self {
		Self::new(25 * 1024 * 1024, true, "/_leptoskit/cms/media")
	}
}

impl MediaPipeline {
	/// Creates a media pipeline with explicit byte limit, EXIF stripping flag,
	/// and public URL prefix.
	#[must_use]
	pub fn new(
		max_upload_bytes: usize,
		strip_exif: bool,
		public_base_path: impl Into<String>,
	) -> Self {
		Self {
			max_upload_bytes,
			strip_exif,
			require_alt: true,
			public_base_path: public_base_path.into().trim_end_matches('/').to_owned(),
			blobs: Arc::new(RwLock::new(BTreeMap::new())),
		}
	}

	/// Hardened HTTP response headers emitted whenever serving uploaded media.
	#[must_use]
	pub const fn security_headers() -> [(&'static str, &'static str); 3] {
		[
			("X-Content-Type-Options", "nosniff"),
			("Content-Security-Policy", "default-src 'none'; sandbox"),
			("Cache-Control", "public, max-age=31536000, immutable"),
		]
	}

	/// Validates magic bytes, rejects HTML/SVG/script payloads, strips EXIF
	/// segments on JPEG when configured, and stores the content-addressed blob.
	pub fn upload(
		&self,
		raw_bytes: &[u8],
		alt: impl Into<String>,
		now_ms: u64,
	) -> Result<MediaAssetRecord, MediaError> {
		let alt = alt.into();
		if self.require_alt && alt.trim().is_empty() {
			return Err(MediaError::MissingAltText);
		}
		if raw_bytes.len() > self.max_upload_bytes {
			return Err(MediaError::TooLarge {
				bytes: raw_bytes.len(),
				limit: self.max_upload_bytes,
			});
		}
		if looks_like_markup_or_svg(raw_bytes) {
			return Err(MediaError::UnsafeMarkupRejected);
		}

		let format = sniff_image_format(raw_bytes).ok_or(MediaError::UnsupportedOrDisguised)?;
		let (bytes, exif_stripped) = if self.strip_exif && format == DetectedMediaFormat::Jpeg {
			strip_jpeg_exif(raw_bytes)
		} else {
			(raw_bytes.to_vec(), false)
		};

		let sha256 = hex::encode(Sha256::digest(&bytes));
		let canonical_url = format!("{}/{}.{}", self.public_base_path, sha256, format.ext());
		let mut variants = BTreeMap::new();
		variants.insert(
			"avif".to_owned(),
			format!("{}/{}.avif", self.public_base_path, sha256),
		);
		variants.insert(
			"webp".to_owned(),
			format!("{}/{}.webp", self.public_base_path, sha256),
		);

		let media_ref = MediaRef {
			url: canonical_url,
			alt: alt.clone(),
			width: None,
			height: None,
			variants,
			sha256: Some(sha256.clone()),
		};

		let record = MediaAssetRecord {
			sha256: sha256.clone(),
			format,
			byte_len: bytes.len(),
			alt,
			exif_stripped,
			focal_x: 50,
			focal_y: 50,
			uploaded_at_ms: now_ms,
			soft_deleted_at_ms: None,
			media_ref,
		};

		let mut guard = self.blobs.write().expect("media lock");
		guard.insert(
			sha256,
			StoredBlob {
				record: record.clone(),
				bytes,
			},
		);
		Ok(record)
	}

	/// Updates focal point (`0..=100`, clamped) for responsive art direction.
	pub fn set_focal_point(
		&self,
		sha256: &str,
		x: u8,
		y: u8,
	) -> Result<MediaAssetRecord, MediaError> {
		let mut guard = self.blobs.write().expect("media lock");
		let blob = guard
			.get_mut(sha256)
			.ok_or_else(|| MediaError::NotFound(sha256.to_owned()))?;
		blob.record.focal_x = x.min(100);
		blob.record.focal_y = y.min(100);
		Ok(blob.record.clone())
	}

	/// Fetches stored bytes and metadata by SHA-256 hash (strips optional `.ext`).
	#[must_use]
	pub fn get_blob(&self, id_or_filename: &str) -> Option<(MediaAssetRecord, Vec<u8>)> {
		let sha = id_or_filename.split('.').next().unwrap_or(id_or_filename);
		let guard = self.blobs.read().expect("media lock");
		guard.get(sha).map(|b| (b.record.clone(), b.bytes.clone()))
	}

	/// Lists all stored media records.
	#[must_use]
	pub fn list(&self) -> Vec<MediaAssetRecord> {
		self.blobs
			.read()
			.expect("media lock")
			.values()
			.map(|b| b.record.clone())
			.collect()
	}

	/// Soft-deletes a media asset ONLY when zero live revisions, historical
	/// revisions, or drafts reference its `sha256` (so rollbacks never produce
	/// broken images!).
	pub fn soft_delete_if_unreferenced(
		&self,
		sha256: &str,
		origin: &MemoryCmsOrigin,
		now_ms: u64,
	) -> Result<(), MediaError> {
		let refs = count_references_across_history(sha256, origin);
		if refs > 0 {
			return Err(MediaError::StillReferenced(sha256.to_owned(), refs));
		}
		let mut guard = self.blobs.write().expect("media lock");
		let blob = guard
			.get_mut(sha256)
			.ok_or_else(|| MediaError::NotFound(sha256.to_owned()))?;
		blob.record.soft_deleted_at_ms = Some(now_ms);
		Ok(())
	}

	/// Permanently collects soft-deleted unreferenced assets whose grace period
	/// (`grace_ms`) has elapsed. Returns the SHA-256 hashes removed.
	pub fn collect_garbage(
		&self,
		origin: &MemoryCmsOrigin,
		now_ms: u64,
		grace_ms: u64,
	) -> Vec<String> {
		let referenced = all_referenced_shas(origin);
		let mut guard = self.blobs.write().expect("media lock");
		let victims: Vec<String> = guard
			.iter()
			.filter_map(|(sha, blob)| {
				let deleted_at = blob.record.soft_deleted_at_ms?;
				if !referenced.contains(sha) && now_ms.saturating_sub(deleted_at) >= grace_ms {
					Some(sha.clone())
				} else {
					None
				}
			})
			.collect();
		for sha in &victims {
			guard.remove(sha);
		}
		victims
	}
}

fn sniff_image_format(bytes: &[u8]) -> Option<DetectedMediaFormat> {
	if bytes.len() >= 8 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
		return Some(DetectedMediaFormat::Png);
	}
	if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
		return Some(DetectedMediaFormat::Jpeg);
	}
	if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
		return Some(DetectedMediaFormat::Webp);
	}
	if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
		let brand = &bytes[8..12];
		if brand == b"avif" || brand == b"avis" || brand == b"mif1" {
			return Some(DetectedMediaFormat::Avif);
		}
	}
	if bytes.len() >= 6 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
		return Some(DetectedMediaFormat::Gif);
	}
	None
}

fn looks_like_markup_or_svg(bytes: &[u8]) -> bool {
	let prefix_len = bytes.len().min(256);
	let Ok(head) = std::str::from_utf8(&bytes[..prefix_len]) else {
		return false;
	};
	let lower = head.trim_start().to_ascii_lowercase();
	lower.starts_with("<svg")
		|| lower.starts_with("<?xml")
		|| lower.starts_with("<!doctype html")
		|| lower.starts_with("<html")
		|| lower.starts_with("<script")
		|| lower.contains("<script")
}

/// Removes JPEG `APP1` (`0xFFE1`, EXIF/XMP) metadata segments while keeping
/// image data intact.
fn strip_jpeg_exif(raw: &[u8]) -> (Vec<u8>, bool) {
	if raw.len() < 4 || raw[0] != 0xFF || raw[1] != 0xD8 {
		return (raw.to_vec(), false);
	}
	let mut out = Vec::with_capacity(raw.len());
	out.extend_from_slice(&raw[0..2]);
	let mut i = 2usize;
	let mut stripped = false;

	while i + 1 < raw.len() {
		if raw[i] != 0xFF {
			out.extend_from_slice(&raw[i..]);
			break;
		}
		let marker = raw[i + 1];
		// Start of Scan (0xDA) or End of Image (0xD9): copy remainder verbatim.
		if marker == 0xDA || marker == 0xD9 {
			out.extend_from_slice(&raw[i..]);
			break;
		}
		if i + 3 >= raw.len() {
			out.extend_from_slice(&raw[i..]);
			break;
		}
		let seg_len = u16::from_be_bytes([raw[i + 2], raw[i + 3]]) as usize;
		if seg_len < 2 || i + 2 + seg_len > raw.len() {
			out.extend_from_slice(&raw[i..]);
			break;
		}
		if marker == 0xE1 {
			stripped = true;
		} else {
			out.extend_from_slice(&raw[i..i + 2 + seg_len]);
		}
		i += 2 + seg_len;
	}
	(out, stripped)
}

fn collect_shas_in_value(val: &SlotValue, out: &mut Vec<String>) {
	match val {
		SlotValue::Image(img) => {
			if let Some(sha) = &img.sha256 {
				out.push(sha.clone());
			}
		}
		SlotValue::RichText(rt) => {
			for block in &rt.blocks {
				if let crate::RichBlock::Image(img) = block
					&& let Some(sha) = &img.sha256
				{
					out.push(sha.clone());
				}
			}
		}
		SlotValue::Canvas(scene) => {
			for layer in &scene.layers {
				if let crate::CanvasLayer::Image { media, .. } = layer
					&& let Some(sha) = &media.sha256
				{
					out.push(sha.clone());
				}
			}
		}
		SlotValue::Text(_) | SlotValue::Json(_) => {}
	}
}

fn all_referenced_shas(origin: &MemoryCmsOrigin) -> BTreeSet<String> {
	let mut set = BTreeSet::new();
	for val in origin.all_referenced_values() {
		let mut found = Vec::new();
		collect_shas_in_value(&val, &mut found);
		set.extend(found);
	}
	set
}

fn count_references_across_history(sha256: &str, origin: &MemoryCmsOrigin) -> usize {
	let mut count = 0usize;
	for val in origin.all_referenced_values() {
		let mut found = Vec::new();
		collect_shas_in_value(&val, &mut found);
		count += found.iter().filter(|s| s.as_str() == sha256).count();
	}
	count
}
