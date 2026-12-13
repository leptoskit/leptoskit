//! Analytic supersampled glyph rasterizer and shelf-packed LRU GPU glyph atlas.
//!
//! Rasterizes TrueType outline contours via exact 4-row supersampled non-zero
//! winding scanline coverage (and built-in geometric vector fallback strokes
//! via exact point-to-segment SDF coverage) into a single `1024×1024` `R8Unorm`
//! GPU texture uploaded incrementally via dirty-rect `queue.write_texture`.

use std::collections::HashMap;

use crate::font::FontFace;
use crate::font::GlyphOutline;
use crate::font::fallback_glyph_outline;
use crate::model::Path;
use crate::model::PathCommand;
use crate::model::Point;
use crate::protocol::FontId;

/// Width and height of the `R8Unorm` GPU glyph atlas in texels (1 MiB).
pub(crate) const ATLAS_SIZE: u32 = 1024;
/// Maximum single glyph bitmap dimension packed into the atlas.
const MAX_GLYPH_DIM: u32 = 256;
/// Padding texels between packed glyphs to prevent bilinear bleed.
const GLYPH_PAD: u32 = 1;
/// Vertical sub-scanlines per pixel row for smooth analytic coverage.
const SUB_ROWS: usize = 4;

/// Cache key identifying one rasterized glyph mask at quantized size and
/// horizontal subpixel phase (`0`, `0.25`, `0.5`, `0.75`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct GlyphKey {
	pub font: FontId,
	pub glyph_id: u32,
	pub size_quarter_px: u16,
	pub subpixel_x: u8,
}

/// Placement of a cached glyph inside the `1024×1024` atlas.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AtlasEntry {
	/// Atlas texel rectangle `[x, y, w, h]`.
	pub rect: [u32; 4],
	/// Bitmap offset from the glyph's baseline origin `(0, 0)` in device px.
	pub bearing: [f32; 2],
}

/// Pending dirty-rect pixel upload to be written into the GPU atlas texture in
/// `Renderer::prepare()`.
pub(crate) struct DirtyGlyph {
	pub x: u32,
	pub y: u32,
	pub width: u32,
	pub height: u32,
	pub alpha: Vec<u8>,
}

struct Shelf {
	y: u32,
	height: u32,
	cursor_x: u32,
}

/// CPU-side shelf packer and LRU glyph cache mirrored into an `R8Unorm` GPU
/// texture on the renderer.
pub(crate) struct GlyphAtlas {
	entries: HashMap<GlyphKey, AtlasEntry>,
	shelves: Vec<Shelf>,
	next_y: u32,
	pending: Vec<DirtyGlyph>,
	cleared: bool,
	hits: u64,
	misses: u64,
}

impl Default for GlyphAtlas {
	fn default() -> Self {
		Self::new()
	}
}

impl GlyphAtlas {
	pub(crate) fn new() -> Self {
		Self {
			entries: HashMap::new(),
			shelves: Vec::new(),
			next_y: GLYPH_PAD,
			pending: Vec::new(),
			cleared: false,
			hits: 0,
			misses: 0,
		}
	}

	/// Looks up or rasterizes and packs one glyph into the atlas, returning
	/// `None` only for empty glyphs (like spaces).
	pub(crate) fn get_or_rasterize(
		&mut self,
		key: GlyphKey,
		ch: char,
		size_px: f32,
		face: Option<&FontFace>,
	) -> Option<AtlasEntry> {
		if let Some(&entry) = self.entries.get(&key) {
			self.hits += 1;

			return if entry.rect[2] == 0 || entry.rect[3] == 0 {
				None
			} else {
				Some(entry)
			};
		}

		self.misses += 1;
		let sub_x = f32::from(key.subpixel_x) * 0.25;
		let outline = if let Some(font) = face {
			font.glyph_outline(key.glyph_id as u16, size_px)
		} else {
			fallback_glyph_outline(ch, size_px)
		};

		let Some((bx, by, w, h, alpha)) = rasterize_outline(&outline, sub_x) else {
			let empty = AtlasEntry {
				rect: [0; 4],
				bearing: [0.0; 2],
			};
			self.entries.insert(key, empty);

			return None;
		};

		let (ax, ay) = self.allocate(w, h).unwrap_or_else(|| {
			self.reset();
			self.allocate(w, h).unwrap_or((GLYPH_PAD, GLYPH_PAD))
		});

		let entry = AtlasEntry {
			rect: [ax, ay, w, h],
			bearing: [bx as f32, by as f32],
		};
		self.entries.insert(key, entry);
		self.pending.push(DirtyGlyph {
			x: ax,
			y: ay,
			width: w,
			height: h,
			alpha,
		});
		Some(entry)
	}

	/// Clears the atlas cache (e.g. when a font id is replaced).
	pub(crate) fn invalidate_font(&mut self, font: FontId) {
		if self.entries.keys().any(|k| k.font == font) {
			self.reset();
		}
	}

	/// Returns whether the atlas was reset since the last upload and drains
	/// pending dirty-rect uploads.
	pub(crate) fn take_dirty(&mut self) -> (bool, Vec<DirtyGlyph>) {
		let cleared = std::mem::take(&mut self.cleared);
		let pending = std::mem::take(&mut self.pending);
		(cleared, pending)
	}

	#[cfg(test)]
	pub(crate) fn stats(&self) -> (u64, u64) {
		(self.hits, self.misses)
	}

	fn reset(&mut self) {
		self.entries.clear();
		self.shelves.clear();
		self.next_y = GLYPH_PAD;
		self.pending.clear();
		self.cleared = true;
	}

	fn allocate(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
		let pw = w + GLYPH_PAD;
		let ph = h + GLYPH_PAD;

		if pw >= ATLAS_SIZE || ph >= ATLAS_SIZE {
			return None;
		}

		// Find best-fit existing shelf whose height matches within 50%.
		for shelf in &mut self.shelves {
			if h <= shelf.height
				&& shelf.height <= h.saturating_mul(2).max(h + 8)
				&& shelf.cursor_x + pw <= ATLAS_SIZE
			{
				let pos = (shelf.cursor_x, shelf.y);

				shelf.cursor_x += pw;

				return Some(pos);
			}
		}

		// Open a new shelf.
		if self.next_y + ph > ATLAS_SIZE {
			return None;
		}

		let y = self.next_y;
		self.next_y += ph;
		self.shelves.push(Shelf {
			y,
			height: h,
			cursor_x: GLYPH_PAD + pw,
		});
		Some((GLYPH_PAD, y))
	}
}

/// Flattens a glyph path into directed line segments `[(x0, y0, x1, y1)]`.
fn flatten_segments(path: &Path, sub_x: f32) -> Vec<(f32, f32, f32, f32)> {
	let mut segs = Vec::new();
	let mut start = Point::new(sub_x, 0.0);
	let mut cursor = start;
	let mut open = false;
	let tol = 0.15_f32;

	for &cmd in &path.commands {
		match cmd {
			PathCommand::MoveTo(p) => {
				let p = Point::new(p.x + sub_x, p.y);
				start = p;
				cursor = p;
				open = true;
			}
			PathCommand::LineTo(p) => {
				let p = Point::new(p.x + sub_x, p.y);
				if open {
					segs.push((cursor.x, cursor.y, p.x, p.y));
				}

				cursor = p;
			}
			PathCommand::QuadTo(c, p) => {
				let c = Point::new(c.x + sub_x, c.y);
				let p = Point::new(p.x + sub_x, p.y);
				let mx = f32::midpoint(cursor.x, p.x);
				let my = f32::midpoint(cursor.y, p.y);
				let steps =
					(((c.x - mx).hypot(c.y - my) / tol).sqrt().ceil() as usize).clamp(1, 32);
				let mut prev = cursor;
				for i in 1..=steps {
					let t = i as f32 / steps as f32;
					let mt = 1.0 - t;
					let nx = mt * mt * cursor.x + 2.0 * mt * t * c.x + t * t * p.x;
					let ny = mt * mt * cursor.y + 2.0 * mt * t * c.y + t * t * p.y;
					segs.push((prev.x, prev.y, nx, ny));
					prev = Point::new(nx, ny);
				}

				cursor = p;
			}
			PathCommand::CubicTo(c1, c2, p) => {
				let c1 = Point::new(c1.x + sub_x, c1.y);
				let c2 = Point::new(c2.x + sub_x, c2.y);
				let p = Point::new(p.x + sub_x, p.y);
				let d1 = (c1.x - cursor.x).hypot(c1.y - cursor.y);
				let d2 = (c2.x - p.x).hypot(c2.y - p.y);
				let steps = (((d1 + d2) / (tol * 2.0)).sqrt().ceil() as usize).clamp(2, 48);
				let mut prev = cursor;
				for i in 1..=steps {
					let t = i as f32 / steps as f32;
					let mt = 1.0 - t;
					let nx = mt * mt * mt * cursor.x
						+ 3.0 * mt * mt * t * c1.x
						+ 3.0 * mt * t * t * c2.x
						+ t * t * t * p.x;
					let ny = mt * mt * mt * cursor.y
						+ 3.0 * mt * mt * t * c1.y
						+ 3.0 * mt * t * t * c2.y
						+ t * t * t * p.y;
					segs.push((prev.x, prev.y, nx, ny));
					prev = Point::new(nx, ny);
				}

				cursor = p;
			}
			PathCommand::Close => {
				if open && (cursor.x - start.x).hypot(cursor.y - start.y) > 1e-4 {
					segs.push((cursor.x, cursor.y, start.x, start.y));
				}

				cursor = start;
				open = false;
			}
		}
	}

	segs
}

/// Rasterizes a [`GlyphOutline`] into `(bearing_x, bearing_y, width, height, alpha_r8)`.
fn rasterize_outline(outline: &GlyphOutline, sub_x: f32) -> Option<(i32, i32, u32, u32, Vec<u8>)> {
	if outline.path.commands.is_empty() {
		return None;
	}

	let segs = flatten_segments(&outline.path, sub_x);

	if segs.is_empty() {
		return None;
	}

	let pad = if outline.stroke_width_px > 0.0 {
		outline.stroke_width_px * 0.5 + 1.5
	} else {
		1.0
	};

	let (mut min_x, mut min_y) = (f32::INFINITY, f32::INFINITY);
	let (mut max_x, mut max_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);

	for &(x0, y0, x1, y1) in &segs {
		min_x = min_x.min(x0).min(x1);

		min_y = min_y.min(y0).min(y1);
		max_x = max_x.max(x0).max(x1);
		max_y = max_y.max(y0).max(y1);
	}

	let bx = (min_x - pad).floor() as i32;
	let by = (min_y - pad).floor() as i32;
	let ex = (max_x + pad).ceil() as i32;
	let ey = (max_y + pad).ceil() as i32;
	let w = (ex - bx).clamp(0, MAX_GLYPH_DIM as i32) as u32;
	let h = (ey - by).clamp(0, MAX_GLYPH_DIM as i32) as u32;

	if w == 0 || h == 0 {
		return None;
	}

	if outline.stroke_width_px > 0.0 {
		let alpha = rasterize_stroked(&segs, bx, by, w, h, outline.stroke_width_px * 0.5);
		Some((bx, by, w, h, alpha))
	} else {
		let alpha = rasterize_filled_nonzero(&segs, bx, by, w, h);
		Some((bx, by, w, h, alpha))
	}
}

/// Exact point-to-segment SDF coverage rasterizer for stroked geometric fallback
/// glyphs (smooth circular caps and joins).
fn rasterize_stroked(
	segs: &[(f32, f32, f32, f32)],
	bx: i32,
	by: i32,
	width: u32,
	height: u32,
	half_w: f32,
) -> Vec<u8> {
	let mut out = vec![0u8; (width * height) as usize];

	for py in 0..height {
		let y = (by + py as i32) as f32 + 0.5;
		let row = (py * width) as usize;

		for px in 0..width {
			let x = (bx + px as i32) as f32 + 0.5;
			let mut min_d2 = f32::INFINITY;

			for &(x0, y0, x1, y1) in segs {
				let dx = x1 - x0;
				let dy = y1 - y0;

				let len2 = dx * dx + dy * dy;
				let proj = if len2 > 1e-6 {
					(((x - x0) * dx + (y - y0) * dy) / len2).clamp(0.0, 1.0)
				} else {
					0.0
				};

				let cx = x0 + dx * proj - x;
				let cy = y0 + dy * proj - y;
				let d2 = cx * cx + cy * cy;

				if d2 < min_d2 {
					min_d2 = d2;
				}
			}

			let cov = (0.5 + (half_w - min_d2.sqrt())).clamp(0.0, 1.0);
			out[row + px as usize] = (cov * 255.0 + 0.5) as u8;
		}
	}

	out
}

/// Exact 4-row supersampled analytic non-zero winding scanline rasterizer for
/// filled TrueType glyph outlines.
fn rasterize_filled_nonzero(
	segs: &[(f32, f32, f32, f32)],
	bx: i32,
	by: i32,
	w: u32,
	h: u32,
) -> Vec<u8> {
	let mut out = vec![0u8; (w * h) as usize];
	let mut row_cov = vec![0.0_f32; w as usize];
	let mut crossings: Vec<(f32, i32)> = Vec::with_capacity(32);
	let inv_sub = 1.0 / SUB_ROWS as f32;

	for py in 0..h {
		row_cov.fill(0.0);

		for sub in 0..SUB_ROWS {
			let sy = (by + py as i32) as f32 + (sub as f32 + 0.5) * inv_sub;
			crossings.clear();

			for &(x0, y0, x1, y1) in segs {
				let (ymin, ymax, dir) = if y0 < y1 {
					(y0, y1, 1)
				} else if y1 < y0 {
					(y1, y0, -1)
				} else {
					continue;
				};

				if sy < ymin || sy >= ymax {
					continue;
				}

				let t = (sy - y0) / (y1 - y0);
				let x_hit = x0 + (x1 - x0) * t - bx as f32;
				crossings.push((x_hit, dir));
			}

			crossings.sort_by(|a, b| a.0.total_cmp(&b.0));

			let mut winding = 0_i32;
			let mut span_start = 0.0_f32;

			for &(x_hit, dir) in &crossings {
				let prev = winding;
				winding += dir;

				if prev == 0 && winding != 0 {
					span_start = x_hit;
				} else if prev != 0 && winding == 0 {
					accumulate_span(&mut row_cov, span_start, x_hit, inv_sub);
				}
			}
		}

		let dst = (py * w) as usize;

		for (px, &cov) in row_cov.iter().enumerate() {
			out[dst + px] = (cov.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
		}
	}

	out
}

fn accumulate_span(row: &mut [f32], x0: f32, x1: f32, weight: f32) {
	let lo = x0.max(0.0);
	let hi = x1.min(row.len() as f32);

	if hi <= lo {
		return;
	}

	let first = lo.floor() as usize;
	let last = (hi - 1e-5).floor() as usize;

	if first >= row.len() {
		return;
	}

	let last = last.min(row.len() - 1);

	if first == last {
		row[first] += (hi - lo) * weight;

		return;
	}

	row[first] += ((first + 1) as f32 - lo) * weight;

	for cell in &mut row[first + 1..last] {
		*cell += weight;
	}

	row[last] += (hi - last as f32) * weight;
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn caches_glyphs_across_frames_and_produces_nonempty_alpha() {
		let mut atlas = GlyphAtlas::new();
		let key = GlyphKey {
			font: FontId::DEFAULT,
			glyph_id: 'A' as u32,
			size_quarter_px: 24 * 4,
			subpixel_x: 0,
		};
		let first = atlas
			.get_or_rasterize(key, 'A', 24.0, None)
			.expect("fallback glyph");
		assert!(first.rect[2] > 4 && first.rect[3] > 8);
		let (_, dirty) = atlas.take_dirty();
		assert_eq!(dirty.len(), 1);
		assert!(dirty[0].alpha.iter().any(|&a| a > 200));

		// Second lookup is a 100% cache hit with zero new dirty uploads.
		let second = atlas
			.get_or_rasterize(key, 'A', 24.0, None)
			.expect("cached glyph");
		assert_eq!(second.rect, first.rect);
		assert_eq!(atlas.stats(), (1, 1));
		let (_, dirty2) = atlas.take_dirty();
		assert!(dirty2.is_empty());
	}

	#[test]
	fn rasterizes_real_truetype_glyph_cleanly() {
		let Ok(bytes) = std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf") else {
			return;
		};
		let face = FontFace::parse(&bytes).expect("parse DejaVuSans");
		let gid = face.glyph_id('O');
		let mut atlas = GlyphAtlas::new();
		let key = GlyphKey {
			font: FontId(1),
			glyph_id: u32::from(gid),
			size_quarter_px: 32 * 4,
			subpixel_x: 0,
		};
		let entry = atlas
			.get_or_rasterize(key, 'O', 32.0, Some(&face))
			.expect("TTF O");
		let (_, dirty) = atlas.take_dirty();

		let mask = &dirty[0].alpha;
		// Outer ring has full coverage (>240); counter hole in center of 'O' must be 0!
		assert!(mask.iter().any(|&a| a > 240));
		let cx = (entry.rect[2] / 2) as usize;
		let cy = (entry.rect[3] / 2) as usize;
		assert_eq!(
			mask[cy * entry.rect[2] as usize + cx],
			0,
			"inner counter of 'O' must stay hollow"
		);
	}
}
