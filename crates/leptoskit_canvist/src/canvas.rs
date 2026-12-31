//! Visual canvas artboards (`CanvistCanvasState`), auto-layout frames,
//! template `{{binding}}` interpolation, and deterministic SVG + RGBA PNG
//! export (for interactive artboards and server-side `OpenGraph` social cards).
//!
//! Pure Rust with zero platform-specific dependencies — runs identically on
//! Linux/macOS/Windows servers and `wasm32`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use serde::Deserialize;
use serde::Serialize;

static CANVASES: Mutex<BTreeMap<u32, CanvasArtboard>> = Mutex::new(BTreeMap::new());
static NEXT_CANVAS_ID: AtomicU32 = AtomicU32::new(1);

/// Auto-layout axis for structured canvas frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutDirection {
	Row,
	Column,
}

/// Auto-layout spacing rules for a frame layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AutoLayout {
	pub direction: LayoutDirection,
	pub gap: u32,
	pub padding: u32,
}

/// One layer inside a [`CanvasArtboard`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ArtboardLayer {
	/// Rounded rectangle or accent panel.
	Rect {
		id: String,
		x: i32,
		y: i32,
		width: u32,
		height: u32,
		fill: String,
		#[serde(default)]
		radius: u16,
	},
	/// Text element supporting `{{variable}}` bindings (e.g. `{{post.title}}`).
	Text {
		id: String,
		x: i32,
		y: i32,
		content: String,
		font_size: u16,
		color: String,
		#[serde(default)]
		bold: bool,
	},
	/// Pill badge element (e.g. category tag or site hostname).
	Badge {
		id: String,
		x: i32,
		y: i32,
		label: String,
		background: String,
		color: String,
	},
	/// Image reference with alt text and focal point (`0..=100`).
	Image {
		id: String,
		x: i32,
		y: i32,
		width: u32,
		height: u32,
		url: String,
		alt: String,
	},
}

/// Portable Canvist visual canvas artboard (default `1200×630` `OpenGraph` card).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CanvasArtboard {
	pub title: String,
	pub width: u32,
	pub height: u32,
	pub background: String,
	#[serde(default)]
	pub auto_layout: Option<AutoLayout>,
	#[serde(default)]
	pub layers: Vec<ArtboardLayer>,
}

impl Default for CanvasArtboard {
	fn default() -> Self {
		Self::og_card_template("LeptosKit", "#0f172a", "#2563eb")
	}
}

impl CanvasArtboard {
	/// Builds the default `1200×630` `OpenGraph` social card artboard with
	/// `{{post.title}}`, `{{post.excerpt}}`, `{{post.author}}`, and `{{site.domain}}`
	/// template bindings.
	#[must_use]
	pub fn og_card_template(site_name: &str, background: &str, accent: &str) -> Self {
		Self {
			title: format!("{site_name} OpenGraph Card"),
			width: 1200,
			height: 630,
			background: background.to_owned(),
			auto_layout: Some(AutoLayout {
				direction: LayoutDirection::Column,
				gap: 24,
				padding: 64,
			}),
			layers: vec![
				ArtboardLayer::Rect {
					id: "accent-bar".to_owned(),
					x: 0,
					y: 0,
					width: 1200,
					height: 14,
					fill: accent.to_owned(),
					radius: 0,
				},
				ArtboardLayer::Badge {
					id: "site-badge".to_owned(),
					x: 64,
					y: 72,
					label: site_name.to_owned(),
					background: accent.to_owned(),
					color: "#ffffff".to_owned(),
				},
				ArtboardLayer::Text {
					id: "title".to_owned(),
					x: 64,
					y: 230,
					content: "{{post.title}}".to_owned(),
					font_size: 56,
					color: "#f8fafc".to_owned(),
					bold: true,
				},
				ArtboardLayer::Text {
					id: "excerpt".to_owned(),
					x: 64,
					y: 330,
					content: "{{post.excerpt}}".to_owned(),
					font_size: 28,
					color: "#cbd5e1".to_owned(),
					bold: false,
				},
				ArtboardLayer::Text {
					id: "footer".to_owned(),
					x: 64,
					y: 540,
					content: "{{post.author}} · {{site.domain}}".to_owned(),
					font_size: 24,
					color: "#94a3b8".to_owned(),
					bold: false,
				},
			],
		}
	}

	/// Renders a deterministic, XML-escaped SVG with `{{key}}` template bindings
	/// substituted from `bindings`.
	#[must_use]
	pub fn render_svg(&self, bindings: &BTreeMap<String, String>) -> String {
		let mut svg = format!(
			"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{}\" height=\"{}\" viewBox=\"0 0 {} {}\">",
			self.width, self.height, self.width, self.height
		);
		let _ = write!(
			svg,
			"<rect width=\"{}\" height=\"{}\" fill=\"{}\"/>",
			self.width,
			self.height,
			escape_xml(&self.background)
		);

		for layer in &self.layers {
			match layer {
				ArtboardLayer::Rect {
					x,
					y,
					width,
					height,
					fill,
					radius,
					..
				} => {
					let _ = write!(
						svg,
						"<rect x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" rx=\"{radius}\" fill=\"{}\"/>",
						escape_xml(fill)
					);
				}
				ArtboardLayer::Text {
					x,
					y,
					content,
					font_size,
					color,
					bold,
					..
				} => {
					let resolved = interpolate_bindings(content, bindings);
					let weight = if *bold { "700" } else { "400" };
					let _ = write!(
						svg,
						"<text x=\"{x}\" y=\"{y}\" font-family=\"system-ui, -apple-system, sans-serif\" font-size=\"{font_size}\" font-weight=\"{weight}\" fill=\"{}\">{}</text>",
						escape_xml(color),
						escape_xml(&resolved)
					);
				}
				ArtboardLayer::Badge {
					x,
					y,
					label,
					background,
					color,
					..
				} => {
					let resolved = interpolate_bindings(label, bindings);
					let pill_w = (resolved.chars().count() as u32 * 13 + 36).max(110);
					let _ = write!(
						svg,
						"<rect x=\"{x}\" y=\"{y}\" width=\"{pill_w}\" height=\"42\" rx=\"21\" fill=\"{}\"/>",
						escape_xml(background)
					);
					let _ = write!(
						svg,
						"<text x=\"{}\" y=\"{}\" font-family=\"system-ui, -apple-system, sans-serif\" font-size=\"20\" font-weight=\"600\" fill=\"{}\">{}</text>",
						x + 18,
						y + 28,
						escape_xml(color),
						escape_xml(&resolved)
					);
				}
				ArtboardLayer::Image {
					x,
					y,
					width,
					height,
					url,
					alt,
					..
				} => {
					let resolved_url = interpolate_bindings(url, bindings);
					if is_safe_svg_image_url(&resolved_url) {
						let _ = write!(
							svg,
							"<image x=\"{x}\" y=\"{y}\" width=\"{width}\" height=\"{height}\" href=\"{}\" aria-label=\"{}\"/>",
							escape_xml(&resolved_url),
							escape_xml(alt)
						);
					}
				}
			}
		}

		svg.push_str("</svg>");
		svg
	}

	/// Renders a valid, spec-compliant RGBA PNG image of the artboard's
	/// background and geometric layers (zero external dependencies, works on
	/// native servers and `wasm32`, suitable for `OpenGraph` `og:image` endpoints).
	#[must_use]
	pub fn render_og_png(&self, max_width: u32, max_height: u32) -> Vec<u8> {
		let w = self.width.clamp(1, max_width.max(1)) as usize;
		let h = self.height.clamp(1, max_height.max(1)) as usize;
		let bg = parse_hex_rgba(&self.background).unwrap_or([15, 23, 42, 255]);
		let mut pixels = vec![0u8; w * h * 4];
		for chunk in pixels.as_chunks_mut::<4>().0 {
			chunk.copy_from_slice(&bg);
		}

		let sx = (w as f64) / f64::from(self.width.max(1));
		let sy = (h as f64) / f64::from(self.height.max(1));

		for layer in &self.layers {
			if let ArtboardLayer::Rect {
				x,
				y,
				width,
				height,
				fill,
				..
			} = layer
			{
				let color = parse_hex_rgba(fill).unwrap_or([37, 99, 235, 255]);
				let x0 = ((f64::from(*x) * sx).round().max(0.0) as usize).min(w);
				let y0 = ((f64::from(*y) * sy).round().max(0.0) as usize).min(h);
				let x1 = ((f64::from(*x + *width as i32) * sx).round().max(0.0) as usize).min(w);
				let y1 = ((f64::from(*y + *height as i32) * sy).round().max(0.0) as usize).min(h);
				for py in y0..y1 {
					for px in x0..x1 {
						let idx = (py * w + px) * 4;
						pixels[idx..idx + 4].copy_from_slice(&color);
					}
				}
			}
		}

		encode_rgba_png(w as u32, h as u32, &pixels)
	}
}

/// Handle to a live Canvist visual canvas artboard (same `Copy` `u32` pattern as
/// [`crate::CanvistState`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CanvistCanvasState(u32);

impl CanvistCanvasState {
	/// Allocates a new canvas artboard handle.
	#[must_use]
	pub fn new(artboard: CanvasArtboard) -> Self {
		let id = NEXT_CANVAS_ID.fetch_add(1, Ordering::Relaxed);
		let mut guard = CANVASES.lock().unwrap_or_else(PoisonError::into_inner);
		guard.insert(id, artboard);
		Self(id)
	}

	/// Returns the numeric handle id passed to `CanvistCanvas(id)`.
	#[must_use]
	pub const fn id(self) -> u32 {
		self.0
	}

	/// Reads a cloned snapshot of the current artboard (`None` if disposed).
	#[must_use]
	pub fn artboard(self) -> Option<CanvasArtboard> {
		let guard = CANVASES.lock().unwrap_or_else(PoisonError::into_inner);
		guard.get(&self.0).cloned()
	}

	/// Replaces or updates the artboard inside this handle.
	pub fn update(self, f: impl FnOnce(&mut CanvasArtboard)) -> bool {
		let mut guard = CANVASES.lock().unwrap_or_else(PoisonError::into_inner);
		if let Some(board) = guard.get_mut(&self.0) {
			f(board);
			true
		} else {
			false
		}
	}

	/// Appends a layer to this artboard.
	pub fn push_layer(self, layer: ArtboardLayer) -> bool {
		self.update(|board| board.layers.push(layer))
	}

	/// Renders SVG using `bindings` (`None` if disposed).
	#[must_use]
	pub fn render_svg(self, bindings: &BTreeMap<String, String>) -> Option<String> {
		self.artboard().map(|b| b.render_svg(bindings))
	}

	/// Frees the artboard backing this handle.
	pub fn dispose(self) {
		let mut guard = CANVASES.lock().unwrap_or_else(PoisonError::into_inner);
		guard.remove(&self.0);
	}
}

fn interpolate_bindings(input: &str, bindings: &BTreeMap<String, String>) -> String {
	let mut out = input.to_owned();
	for (key, value) in bindings {
		let token = format!("{{{{{key}}}}}");
		out = out.replace(&token, value);
	}
	out
}

fn is_safe_svg_image_url(url: &str) -> bool {
	let trimmed = url.trim();
	if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
		return false;
	}
	if trimmed.starts_with('/') && !trimmed.starts_with("//") {
		return true;
	}
	let lower = trimmed.to_ascii_lowercase();
	lower.starts_with("https://") || lower.starts_with("http://")
}

fn escape_xml(raw: &str) -> String {
	let mut out = String::with_capacity(raw.len());
	for ch in raw.chars() {
		match ch {
			'&' => out.push_str("&amp;"),
			'<' => out.push_str("&lt;"),
			'>' => out.push_str("&gt;"),
			'"' => out.push_str("&quot;"),
			'\'' => out.push_str("&#39;"),
			_ => out.push(ch),
		}
	}
	out
}

fn parse_hex_rgba(raw: &str) -> Option<[u8; 4]> {
	let hex = raw.trim().strip_prefix('#')?;
	if hex.len() != 6 {
		return None;
	}
	let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
	let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
	let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
	Some([r, g, b, 255])
}

/// Minimal spec-compliant uncompressed RGBA PNG encoder (zero dependencies).
fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
	let mut raw = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
	let stride = width as usize * 4;
	for row in 0..height as usize {
		raw.push(0); // filter type 0 (None)
		raw.extend_from_slice(&rgba[row * stride..(row + 1) * stride]);
	}

	// Zlib stream using stored (uncompressed) deflate blocks (max 65,535 bytes/block).
	let mut zlib = Vec::with_capacity(raw.len() + 64);
	zlib.extend_from_slice(&[0x78, 0x01]);
	let mut offset = 0usize;
	while offset < raw.len() {
		let remaining = raw.len() - offset;
		let len = remaining.min(65_535);
		let is_final = u8::from(offset + len >= raw.len());
		zlib.push(is_final);
		let len_u16 = len as u16;
		zlib.extend_from_slice(&len_u16.to_le_bytes());
		zlib.extend_from_slice(&(!len_u16).to_le_bytes());
		zlib.extend_from_slice(&raw[offset..offset + len]);
		offset += len;
	}
	zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

	let mut png = Vec::with_capacity(zlib.len() + 64);
	png.extend_from_slice(b"\x89PNG\r\n\x1a\n");

	let mut ihdr = Vec::with_capacity(13);
	ihdr.extend_from_slice(&width.to_be_bytes());
	ihdr.extend_from_slice(&height.to_be_bytes());
	ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
	write_png_chunk(&mut png, *b"IHDR", &ihdr);
	write_png_chunk(&mut png, *b"IDAT", &zlib);
	write_png_chunk(&mut png, *b"IEND", &[]);
	png
}

fn write_png_chunk(out: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
	out.extend_from_slice(&(data.len() as u32).to_be_bytes());
	out.extend_from_slice(&kind);
	out.extend_from_slice(data);
	let mut crc_input = Vec::with_capacity(4 + data.len());
	crc_input.extend_from_slice(&kind);
	crc_input.extend_from_slice(data);
	out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
	const MOD: u32 = 65_521;
	let mut a = 1u32;
	let mut b = 0u32;
	for &byte in data {
		a = (a + u32::from(byte)) % MOD;
		b = (b + a) % MOD;
	}
	(b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
	let mut crc = 0xFFFF_FFFFu32;
	for &byte in data {
		crc ^= u32::from(byte);
		for _ in 0..8 {
			let mask = (crc & 1).wrapping_neg();
			crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
		}
	}
	!crc
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn og_card_template_interpolates_bindings_escapes_xml_and_emits_valid_png() {
		let board = CanvasArtboard::og_card_template("LeptosKit Blog", "#0f172a", "#2563eb");
		let canvas = CanvistCanvasState::new(board);
		let mut bindings = BTreeMap::new();
		bindings.insert("post.title".to_owned(), "CMS <Launch> & More".to_owned());
		bindings.insert("post.excerpt".to_owned(), "Zero-deploy content".to_owned());
		bindings.insert("post.author".to_owned(), "Alice".to_owned());
		bindings.insert("site.domain".to_owned(), "blog.leptoskit.dev".to_owned());

		let svg = canvas.render_svg(&bindings).unwrap();
		assert!(svg.contains("CMS &lt;Launch&gt; &amp; More"));
		assert!(svg.contains("Alice · blog.leptoskit.dev"));
		assert!(!svg.contains("<Launch>"));

		let png = canvas.artboard().unwrap().render_og_png(120, 63);
		assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
		assert!(png.windows(4).any(|w| w == b"IHDR"));
		assert!(png.windows(4).any(|w| w == b"IEND"));
		canvas.dispose();
		assert!(canvas.artboard().is_none());
	}
}
