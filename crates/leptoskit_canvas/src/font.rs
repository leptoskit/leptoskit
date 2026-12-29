//! Pure-Rust TrueType/OpenType (SFNT) font parser and built-in geometric
//! fallback font.
//!
//! Parses `head`, `maxp`, `hhea`, `hmtx`, `cmap` (Format 4 & Format 12),
//! `kern` (Format 0), `loca`, and `glyf` (simple + composite glyphs) tables
//! with strict bounds checking and zero `unsafe`, emitting [`Path`] outlines
//! ready for analytical coverage rasterization into the GPU glyph atlas.

use std::sync::Arc;

use crate::model::Affine;
use crate::model::Path;
use crate::model::PathCommand;
use crate::model::Point;

/// Maximum font file size accepted by [`FontFace::parse`] (16 MiB).
pub const MAX_FONT_BYTES: usize = 16 * 1024 * 1024;
/// Maximum number of registered fonts kept on one renderer.
pub const MAX_FONTS: usize = 32;
/// Maximum recursion depth for TrueType composite glyphs.
const MAX_COMPOSITE_DEPTH: usize = 8;
/// Maximum points decoded from a single TrueType glyph.
const MAX_GLYPH_POINTS: usize = 4_096;

/// Why a font binary could not be parsed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontError {
	/// Input exceeded [`MAX_FONT_BYTES`].
	TooLarge,
	/// Maximum registered font limit reached.
	LimitReached,
	/// Missing or malformed SFNT header or required table.
	Invalid(&'static str),
}

impl std::fmt::Display for FontError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::TooLarge => write!(f, "font exceeds {MAX_FONT_BYTES} bytes"),
			Self::LimitReached => write!(f, "font limit of {MAX_FONTS} reached"),
			Self::Invalid(reason) => write!(f, "malformed TrueType/OpenType font: {reason}"),
		}
	}
}

impl std::error::Error for FontError {}

/// Metrics describing vertical layout of a font in design units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
	pub units_per_em: f32,
	pub ascender: f32,
	pub descender: f32,
	pub line_gap: f32,
}

impl FontMetrics {
	/// Default line advance (`ascender - descender + line_gap`) in em units.
	#[must_use]
	pub fn default_line_height(self) -> f32 {
		((self.ascender - self.descender + self.line_gap) / self.units_per_em.max(1.0)).max(1.0)
	}
}

/// Outline returned by a font face for a single glyph in pixel coordinates
/// relative to the baseline origin `(0, 0)` (with +Y pointing downward).
#[derive(Clone, Debug, Default)]
pub struct GlyphOutline {
	/// Filled contours (TrueType outlines), or centerline strokes when
	/// `stroke_width_px > 0.0`.
	pub path: Path,
	/// Non-zero for the built-in geometric stroke fallback font.
	pub stroke_width_px: f32,
	/// Horizontal advance in pixels.
	pub advance_px: f32,
}

#[derive(Clone, Copy)]
struct CmapRange {
	start: u32,
	end: u32,
	delta: i32,
	range_offset: u32,
	format12: bool,
}

/// A parsed, immutable TrueType font face safe to share across threads.
#[derive(Clone)]
pub struct FontFace {
	data: Arc<[u8]>,
	metrics: FontMetrics,
	num_glyphs: u16,
	num_hmetrics: u16,
	long_loca: bool,
	hmtx: (usize, usize),
	loca: (usize, usize),
	glyf: (usize, usize),
	cmap_ranges: Vec<CmapRange>,
	cmap_glyph_ids: Vec<u16>,
	kern_pairs: Vec<(u32, i16)>,
}

impl std::fmt::Debug for FontFace {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("FontFace")
			.field("bytes", &self.data.len())
			.field("num_glyphs", &self.num_glyphs)
			.field("metrics", &self.metrics)
			.finish_non_exhaustive()
	}
}

fn read_u16(b: &[u8], off: usize) -> Option<u16> {
	let slice: [u8; 2] = b.get(off..off + 2)?.try_into().ok()?;
	Some(u16::from_be_bytes(slice))
}

fn read_i16(b: &[u8], off: usize) -> Option<i16> {
	let slice: [u8; 2] = b.get(off..off + 2)?.try_into().ok()?;
	Some(i16::from_be_bytes(slice))
}

fn read_u32(b: &[u8], off: usize) -> Option<u32> {
	let slice: [u8; 4] = b.get(off..off + 4)?.try_into().ok()?;
	Some(u32::from_be_bytes(slice))
}

impl FontFace {
	/// Parses raw TrueType (`.ttf`) bytes into a reusable [`FontFace`].
	pub fn parse(bytes: &[u8]) -> Result<Self, FontError> {
		if bytes.len() > MAX_FONT_BYTES {
			return Err(FontError::TooLarge);
		}

		if bytes.len() < 12 {
			return Err(FontError::Invalid("truncated SFNT header"));
		}

		let tag = &bytes[0..4];

		if tag != [0, 1, 0, 0] && tag != b"true" {
			return Err(FontError::Invalid(
				"unsupported SFNT signature (expected TrueType)",
			));
		}

		let num_tables =
			read_u16(bytes, 4).ok_or(FontError::Invalid("missing numTables"))? as usize;

		if num_tables == 0 || num_tables > 128 || 12 + num_tables * 16 > bytes.len() {
			return Err(FontError::Invalid("invalid table directory"));
		}

		let find_table = |want: &[u8; 4]| -> Option<(usize, usize)> {
			for idx in 0..num_tables {
				let rec = 12 + idx * 16;

				if &bytes[rec..rec + 4] == want {
					let off = read_u32(bytes, rec + 8)? as usize;
					let len = read_u32(bytes, rec + 12)? as usize;

					if off.checked_add(len)? <= bytes.len() {
						return Some((off, len));
					}
				}
			}

			None
		};

		let head = find_table(b"head").ok_or(FontError::Invalid("missing head table"))?;
		let maxp = find_table(b"maxp").ok_or(FontError::Invalid("missing maxp table"))?;
		let hhea = find_table(b"hhea").ok_or(FontError::Invalid("missing hhea table"))?;
		let hmtx = find_table(b"hmtx").ok_or(FontError::Invalid("missing hmtx table"))?;
		let cmap = find_table(b"cmap").ok_or(FontError::Invalid("missing cmap table"))?;
		let loca = find_table(b"loca").ok_or(FontError::Invalid("missing loca table"))?;
		let glyf = find_table(b"glyf").ok_or(FontError::Invalid("missing glyf table"))?;
		let kern = find_table(b"kern");

		let head_b = &bytes[head.0..head.0 + head.1];

		if head_b.len() < 54 {
			return Err(FontError::Invalid("truncated head table"));
		}

		let units_per_em = read_u16(head_b, 18).ok_or(FontError::Invalid("head.unitsPerEm"))?;

		if !(16..=16_384).contains(&units_per_em) {
			return Err(FontError::Invalid("out-of-range unitsPerEm"));
		}

		let loc_fmt = read_i16(head_b, 50).ok_or(FontError::Invalid("head.indexToLocFormat"))?;

		let long_loca = match loc_fmt {
			0 => false,
			1 => true,
			_ => return Err(FontError::Invalid("invalid indexToLocFormat")),
		};

		let maxp_b = &bytes[maxp.0..maxp.0 + maxp.1];
		let num_glyphs = read_u16(maxp_b, 4).ok_or(FontError::Invalid("maxp.numGlyphs"))?;

		if num_glyphs == 0 {
			return Err(FontError::Invalid("font contains zero glyphs"));
		}

		let hhea_b = &bytes[hhea.0..hhea.0 + hhea.1];

		if hhea_b.len() < 36 {
			return Err(FontError::Invalid("truncated hhea table"));
		}

		let ascender = read_i16(hhea_b, 4).ok_or(FontError::Invalid("hhea.ascender"))?;
		let descender = read_i16(hhea_b, 6).ok_or(FontError::Invalid("hhea.descender"))?;
		let line_gap = read_i16(hhea_b, 8).ok_or(FontError::Invalid("hhea.lineGap"))?;
		let num_hmetrics =
			read_u16(hhea_b, 34).ok_or(FontError::Invalid("hhea.numberOfHMetrics"))?;

		if num_hmetrics == 0 {
			return Err(FontError::Invalid("zero horizontal metrics"));
		}

		let cmap_b = &bytes[cmap.0..cmap.0 + cmap.1];
		let (cmap_ranges, cmap_glyph_ids) = parse_cmap(cmap_b)?;
		let kern_pairs = kern
			.map(|(off, len)| parse_kern(&bytes[off..off + len]))
			.unwrap_or_default();

		Ok(Self {
			data: Arc::from(bytes),
			metrics: FontMetrics {
				units_per_em: f32::from(units_per_em),
				ascender: f32::from(ascender),
				descender: f32::from(descender),
				line_gap: f32::from(line_gap),
			},
			num_glyphs,
			num_hmetrics,
			long_loca,
			hmtx,
			loca,
			glyf,
			cmap_ranges,
			cmap_glyph_ids,
			kern_pairs,
		})
	}

	/// Vertical design metrics for this font face.
	#[must_use]
	pub const fn metrics(&self) -> FontMetrics {
		self.metrics
	}

	/// Maps a Unicode scalar value to its glyph ID (0 = `.notdef`).
	#[must_use]
	pub fn glyph_id(&self, ch: char) -> u16 {
		let cp = ch as u32;
		let idx = self.cmap_ranges.partition_point(|r| r.end < cp);
		let Some(range) = self.cmap_ranges.get(idx) else {
			return 0;
		};

		if cp < range.start || cp > range.end {
			return 0;
		}

		if range.format12 {
			let gid = (i64::from(range.delta) + i64::from(cp - range.start)) as u32;

			return u16::try_from(gid).unwrap_or(0);
		}

		if range.range_offset == 0 {
			return ((cp as i32).wrapping_add(range.delta) & 0xffff) as u16;
		}

		let array_idx = (range.range_offset as usize) + (cp - range.start) as usize;
		let raw = self.cmap_glyph_ids.get(array_idx).copied().unwrap_or(0);

		if raw == 0 {
			0
		} else {
			((i32::from(raw)).wrapping_add(range.delta) & 0xffff) as u16
		}
	}

	/// Horizontal advance width for `glyph_id` in design units.
	#[must_use]
	pub fn advance_units(&self, glyph_id: u16) -> f32 {
		let hmtx_b = &self.data[self.hmtx.0..self.hmtx.0 + self.hmtx.1];
		let idx = glyph_id.min(self.num_hmetrics - 1) as usize;
		f32::from(read_u16(hmtx_b, idx * 4).unwrap_or(0))
	}

	/// Kerning adjustment between two glyphs in design units.
	#[must_use]
	pub fn kern_units(&self, left: u16, right: u16) -> f32 {
		let key = (u32::from(left) << 16) | u32::from(right);

		match self.kern_pairs.binary_search_by_key(&key, |&(k, _)| k) {
			Ok(idx) => f32::from(self.kern_pairs[idx].1),
			Err(_) => 0.0,
		}
	}

	/// Decodes the vector outline of `glyph_id` scaled to `size_px` pixels,
	/// with baseline at `y = 0` and +Y pointing downward.
	#[must_use]
	pub fn glyph_outline(&self, glyph_id: u16, size_px: f32) -> GlyphOutline {
		let scale = size_px / self.metrics.units_per_em.max(1.0);
		let advance_px = self.advance_units(glyph_id) * scale;
		let mut path = Path::new();
		let base_xform = Affine([scale, 0.0, 0.0, -scale, 0.0, 0.0]);
		self.decode_glyph(glyph_id, base_xform, 0, &mut path);
		GlyphOutline {
			path,
			stroke_width_px: 0.0,
			advance_px,
		}
	}

	fn glyph_slice(&self, glyph_id: u16) -> Option<&[u8]> {
		if glyph_id >= self.num_glyphs {
			return None;
		}

		let loca_b = &self.data[self.loca.0..self.loca.0 + self.loca.1];
		let glyf_b = &self.data[self.glyf.0..self.glyf.0 + self.glyf.1];
		let (start, end) = if self.long_loca {
			let off = usize::from(glyph_id) * 4;
			(
				read_u32(loca_b, off)? as usize,
				read_u32(loca_b, off + 4)? as usize,
			)
		} else {
			let off = usize::from(glyph_id) * 2;
			(
				usize::from(read_u16(loca_b, off)?) * 2,
				usize::from(read_u16(loca_b, off + 2)?) * 2,
			)
		};

		if start >= end || end > glyf_b.len() {
			return None;
		}

		Some(&glyf_b[start..end])
	}

	fn decode_glyph(&self, glyph_id: u16, xform: Affine, depth: usize, out: &mut Path) {
		if depth >= MAX_COMPOSITE_DEPTH {
			return;
		}

		let Some(slice) = self.glyph_slice(glyph_id) else {
			return;
		};
		let Some(contour_count) = read_i16(slice, 0) else {
			return;
		};

		if contour_count >= 0 {
			decode_simple_glyph(slice, contour_count as usize, xform, out);
		} else {
			self.decode_composite_glyph(slice, xform, depth + 1, out);
		}
	}

	fn decode_composite_glyph(&self, slice: &[u8], parent: Affine, depth: usize, out: &mut Path) {
		let mut pos = 10;

		while let Some(flags) = read_u16(slice, pos) {
			let Some(component_gid) = read_u16(slice, pos + 2) else {
				break;
			};
			pos += 4;

			let (arg1, arg2) = if flags & 0x0001 != 0 {
				let (Some(a), Some(b)) = (read_i16(slice, pos), read_i16(slice, pos + 2)) else {
					break;
				};
				pos += 4;
				(f32::from(a), f32::from(b))
			} else {
				let (Some(&a), Some(&b)) = (slice.get(pos), slice.get(pos + 1)) else {
					break;
				};

				pos += 2;
				(f32::from(a as i8), f32::from(b as i8))
			};

			let (dx, dy) = if flags & 0x0002 != 0 {
				(arg1, arg2)
			} else {
				(0.0, 0.0)
			};

			let (mut m00, mut m01, mut m10, mut m11) = (1.0_f32, 0.0_f32, 0.0_f32, 1.0_f32);

			if flags & 0x0008 != 0 {
				let Some(s) = read_i16(slice, pos) else {
					break;
				};
				pos += 2;
				let v = f32::from(s) / 16_384.0;
				m00 = v;
				m11 = v;
			} else if flags & 0x0040 != 0 {
				let (Some(sx), Some(sy)) = (read_i16(slice, pos), read_i16(slice, pos + 2)) else {
					break;
				};
				pos += 4;
				m00 = f32::from(sx) / 16_384.0;
				m11 = f32::from(sy) / 16_384.0;
			} else if flags & 0x0080 != 0 {
				let (Some(a), Some(b), Some(c), Some(d)) = (
					read_i16(slice, pos),
					read_i16(slice, pos + 2),
					read_i16(slice, pos + 4),
					read_i16(slice, pos + 6),
				) else {
					break;
				};
				pos += 8;
				m00 = f32::from(a) / 16_384.0;
				m01 = f32::from(b) / 16_384.0;
				m10 = f32::from(c) / 16_384.0;
				m11 = f32::from(d) / 16_384.0;
			}

			let local = Affine([m00, m01, m10, m11, dx, dy]);
			self.decode_glyph(component_gid, local.then(parent), depth, out);

			if flags & 0x0020 == 0 {
				break;
			}
		}
	}
}

fn decode_simple_glyph(slice: &[u8], contour_count: usize, xform: Affine, out: &mut Path) {
	if contour_count == 0 || 10 + contour_count * 2 + 2 > slice.len() {
		return;
	}

	let mut end_pts = Vec::with_capacity(contour_count);

	for idx in 0..contour_count {
		let Some(end_pt) = read_u16(slice, 10 + idx * 2) else {
			return;
		};
		end_pts.push(usize::from(end_pt));
	}

	let num_pts = end_pts.last().copied().unwrap_or(0) + 1;

	if num_pts == 0 || num_pts > MAX_GLYPH_POINTS {
		return;
	}

	let instr_off = 10 + contour_count * 2;
	let Some(instr_len) = read_u16(slice, instr_off) else {
		return;
	};
	let mut pos = instr_off + 2 + usize::from(instr_len);

	if pos > slice.len() {
		return;
	}

	let mut flags = Vec::with_capacity(num_pts);

	while flags.len() < num_pts {
		let Some(&flag) = slice.get(pos) else {
			return;
		};
		pos += 1;
		flags.push(flag);

		if flag & 0x08 != 0 {
			let Some(&repeat) = slice.get(pos) else {
				return;
			};
			pos += 1;
			let count = usize::from(repeat).min(num_pts - flags.len());
			flags.extend(std::iter::repeat_n(flag, count));
		}
	}

	let mut xs = Vec::with_capacity(num_pts);
	let mut cur_x = 0_i32;

	for &flag in &flags {
		if flag & 0x02 != 0 {
			let Some(&dx) = slice.get(pos) else {
				return;
			};
			pos += 1;
			let delta = i32::from(dx);

			cur_x += if flag & 0x10 != 0 { delta } else { -delta };
		} else if flag & 0x10 == 0 {
			let Some(dx) = read_i16(slice, pos) else {
				return;
			};
			pos += 2;
			cur_x += i32::from(dx);
		}

		xs.push(cur_x as f32);
	}

	let mut ys = Vec::with_capacity(num_pts);
	let mut cur_y = 0_i32;

	for &flag in &flags {
		if flag & 0x04 != 0 {
			let Some(&dy) = slice.get(pos) else {
				return;
			};
			pos += 1;
			let delta = i32::from(dy);

			cur_y += if flag & 0x20 != 0 { delta } else { -delta };
		} else if flag & 0x20 == 0 {
			let Some(dy) = read_i16(slice, pos) else {
				return;
			};
			pos += 2;
			cur_y += i32::from(dy);
		}

		ys.push(cur_y as f32);
	}

	let pt = |i: usize| xform.apply(Point::new(xs[i], ys[i]));
	let mut start = 0_usize;

	for end in end_pts {
		if end < start || end >= num_pts {
			break;
		}

		let len = end - start + 1;

		if len < 2 {
			start = end + 1;

			continue;
		}

		emit_truetype_contour(out, len, |k| {
			let i = start + (k % len);
			(pt(i), flags[i] & 0x01 != 0)
		});
		start = end + 1;
	}
}

fn emit_truetype_contour(out: &mut Path, len: usize, at: impl Fn(usize) -> (Point, bool)) {
	let (first_pt, first_on) = at(0);
	let (last_pt, last_on) = at(len - 1);
	let (origin, first_idx) = if first_on {
		(first_pt, 1)
	} else if last_on {
		(last_pt, 0)
	} else {
		(
			Point::new(
				f32::midpoint(last_pt.x, first_pt.x),
				f32::midpoint(last_pt.y, first_pt.y),
			),
			0,
		)
	};

	out.commands.push(PathCommand::MoveTo(origin));
	let mut idx = first_idx;
	let limit = if first_on {
		len
	} else if last_on {
		len - 1
	} else {
		len
	};

	while idx < limit {
		let (cur, on) = at(idx);

		if on {
			out.commands.push(PathCommand::LineTo(cur));
			idx += 1;
		} else if idx + 1 < limit {
			let (next, next_on) = at(idx + 1);

			if next_on {
				out.commands.push(PathCommand::QuadTo(cur, next));

				idx += 2;
			} else {
				let mid = Point::new(f32::midpoint(cur.x, next.x), f32::midpoint(cur.y, next.y));
				out.commands.push(PathCommand::QuadTo(cur, mid));
				idx += 1;
			}
		} else {
			out.commands.push(PathCommand::QuadTo(cur, origin));
			idx += 1;
		}
	}

	out.commands.push(PathCommand::Close);
}

fn parse_cmap(cmap: &[u8]) -> Result<(Vec<CmapRange>, Vec<u16>), FontError> {
	let num_records = read_u16(cmap, 2).ok_or(FontError::Invalid("truncated cmap"))? as usize;
	let mut best_fmt12: Option<usize> = None;
	let mut best_fmt4: Option<usize> = None;

	for idx in 0..num_records {
		let rec = 4 + idx * 8;
		let Some(platform) = read_u16(cmap, rec) else {
			break;
		};
		let Some(encoding) = read_u16(cmap, rec + 2) else {
			break;
		};
		let Some(offset) = read_u32(cmap, rec + 4).map(|v| v as usize) else {
			break;
		};

		let Some(format) = read_u16(cmap, offset) else {
			continue;
		};
		let unicode = platform == 0 || (platform == 3 && (encoding == 1 || encoding == 10));

		if !unicode {
			continue;
		}

		if format == 12 {
			best_fmt12 = Some(offset);
		} else if format == 4 && best_fmt4.is_none() {
			best_fmt4 = Some(offset);
		}
	}

	if let Some(off) = best_fmt12 {
		return parse_cmap_format12(cmap, off);
	}

	if let Some(off) = best_fmt4 {
		return parse_cmap_format4(cmap, off);
	}

	Err(FontError::Invalid("no Unicode cmap (format 4 or 12) found"))
}

fn parse_cmap_format12(cmap: &[u8], off: usize) -> Result<(Vec<CmapRange>, Vec<u16>), FontError> {
	let num_groups =
		read_u32(cmap, off + 12).ok_or(FontError::Invalid("cmap12 numGroups"))? as usize;
	let mut ranges = Vec::with_capacity(num_groups.min(65_536));

	for idx in 0..num_groups.min(65_536) {
		let base = off + 16 + idx * 12;
		let (Some(start), Some(end), Some(start_gid)) = (
			read_u32(cmap, base),
			read_u32(cmap, base + 4),
			read_u32(cmap, base + 8),
		) else {
			break;
		};
		ranges.push(CmapRange {
			start,
			end,
			delta: start_gid as i32,
			range_offset: 0,
			format12: true,
		});
	}

	ranges.sort_by_key(|r| r.end);
	Ok((ranges, Vec::new()))
}

fn parse_cmap_format4(cmap: &[u8], off: usize) -> Result<(Vec<CmapRange>, Vec<u16>), FontError> {
	let length = read_u16(cmap, off + 2).ok_or(FontError::Invalid("cmap4 length"))? as usize;
	let seg_count =
		(read_u16(cmap, off + 6).ok_or(FontError::Invalid("cmap4 segCountX2"))? / 2) as usize;
	let end_off = off + 14;
	let start_off = end_off + seg_count * 2 + 2;
	let delta_off = start_off + seg_count * 2;
	let ro_off = delta_off + seg_count * 2;
	let glyph_arr_off = ro_off + seg_count * 2;

	let table_end = (off + length).min(cmap.len());

	if glyph_arr_off > table_end {
		return Err(FontError::Invalid("truncated cmap4 segments"));
	}

	let glyph_count = (table_end - glyph_arr_off) / 2;
	let mut glyph_ids = Vec::with_capacity(glyph_count);

	for idx in 0..glyph_count {
		glyph_ids.push(read_u16(cmap, glyph_arr_off + idx * 2).unwrap_or(0));
	}

	let mut ranges = Vec::with_capacity(seg_count);

	for idx in 0..seg_count {
		let end = u32::from(read_u16(cmap, end_off + idx * 2).unwrap_or(0xffff));
		let start = u32::from(read_u16(cmap, start_off + idx * 2).unwrap_or(0xffff));
		let delta = i32::from(read_i16(cmap, delta_off + idx * 2).unwrap_or(0));
		let ro = usize::from(read_u16(cmap, ro_off + idx * 2).unwrap_or(0));
		let array_base = if ro == 0 {
			0
		} else {
			let byte_addr = ro_off + idx * 2 + ro;

			if byte_addr >= glyph_arr_off {
				((byte_addr - glyph_arr_off) / 2) as u32
			} else {
				0
			}
		};

		if start <= end && start != 0xffff {
			ranges.push(CmapRange {
				start,
				end,
				delta,
				range_offset: array_base,
				format12: false,
			});
		}
	}

	ranges.sort_by_key(|r| r.end);
	Ok((ranges, glyph_ids))
}

fn parse_kern(kern: &[u8]) -> Vec<(u32, i16)> {
	let Some(n_tables) = read_u16(kern, 2) else {
		return Vec::new();
	};
	let mut pos = 4_usize;
	let mut pairs = Vec::new();

	for _ in 0..n_tables {
		let Some(length) = read_u16(kern, pos + 2).map(usize::from) else {
			break;
		};
		let Some(coverage) = read_u16(kern, pos + 4) else {
			break;
		};
		let format = coverage >> 8;
		let horizontal = coverage & 1 != 0;

		if format == 0 && horizontal {
			let n_pairs = read_u16(kern, pos + 6).map_or(0, usize::from).min(65_536);

			for idx in 0..n_pairs {
				let off = pos + 14 + idx * 6;
				let (Some(left), Some(right), Some(val)) = (
					read_u16(kern, off),
					read_u16(kern, off + 2),
					read_i16(kern, off + 4),
				) else {
					break;
				};
				pairs.push(((u32::from(left) << 16) | u32::from(right), val));
			}

			break;
		}

		if length == 0 {
			break;
		}

		pos = pos.saturating_add(length);
	}

	pairs.sort_unstable_by_key(|&(k, _)| k);
	pairs.dedup_by_key(|pair| pair.0);
	pairs
}

// ---------------------------------------------------------------------------
// Built-in Proportional Geometric Vector Fallback Font
// ---------------------------------------------------------------------------
// Uses a 10×14 design grid (cap height = 10, x-height = 7, descender = -3,
// baseline = 0, em = 14) so text renders cleanly at any resolution even when
// no external `.ttf` font has been uploaded yet.
/// Metrics for the built-in geometric vector fallback font.
pub const FALLBACK_METRICS: FontMetrics = FontMetrics {
	units_per_em: 14.0,
	ascender: 11.2,
	descender: -2.8,
	line_gap: 2.0,
};

/// Proportional advance (in em units, i.e. fraction of `size_px`) for the
/// built-in geometric fallback font.
#[must_use]
pub fn fallback_advance_em(ch: char) -> f32 {
	match ch {
		' ' => 0.34,
		'i' | 'l' | '!' | '|' | '.' | ',' | ':' | ';' | '\'' | '`' => 0.30,
		'I' | 'j' | 't' | 'f' | 'r' | '(' | ')' | '[' | ']' | '{' | '}' | '"' => 0.40,
		'm' | 'w' | 'M' | 'W' | '@' | '%' | '—' => 0.78,
		_ => 0.56,
	}
}

fn push_seg(path: &mut Path, x0: f32, y0: f32, x1: f32, y1: f32) {
	path.commands.push(PathCommand::MoveTo(Point::new(x0, y0)));
	path.commands.push(PathCommand::LineTo(Point::new(x1, y1)));
}

fn push_oval(path: &mut Path, cx: f32, cy: f32, rx: f32, ry: f32) {
	let k = 0.552_284_8;
	let (kx, ky) = (rx * k, ry * k);
	path.commands
		.push(PathCommand::MoveTo(Point::new(cx, cy - ry)));
	path.commands.push(PathCommand::CubicTo(
		Point::new(cx + kx, cy - ry),
		Point::new(cx + rx, cy - ky),
		Point::new(cx + rx, cy),
	));
	path.commands.push(PathCommand::CubicTo(
		Point::new(cx + rx, cy + ky),
		Point::new(cx + kx, cy + ry),
		Point::new(cx, cy + ry),
	));
	path.commands.push(PathCommand::CubicTo(
		Point::new(cx - kx, cy + ry),
		Point::new(cx - rx, cy + ky),
		Point::new(cx - rx, cy),
	));
	path.commands.push(PathCommand::CubicTo(
		Point::new(cx - rx, cy - ky),
		Point::new(cx - kx, cy - ry),
		Point::new(cx, cy - ry),
	));
	path.commands.push(PathCommand::Close);
}

/// Builds a crisp proportional vector stroke outline for `ch` at `size_px`
/// pixels (baseline at `y = 0`, +Y downward) when no TTF is registered.
#[must_use]
#[allow(clippy::too_many_lines)]
pub fn fallback_glyph_outline(ch: char, size_px: f32) -> GlyphOutline {
	let advance_px = fallback_advance_em(ch) * size_px;
	let stroke_width_px = (size_px * 0.085).clamp(1.0, 28.0);
	let mut path = Path::new();
	let w = advance_px * 0.76;
	let ox = advance_px * 0.12;
	let cap = -size_px * 0.72;
	let xh = -size_px * 0.50;
	let mid = -size_px * 0.36;

	let desc = size_px * 0.22;
	let base = 0.0_f32;

	let l = ox;
	let r = ox + w;
	let cx = ox + w * 0.5;
	let ch_upper = ch.to_ascii_uppercase();
	let is_lower = ch.is_ascii_lowercase();
	let top = if is_lower { xh } else { cap };

	match ch {
		' ' => {}
		'.' => push_oval(
			&mut path,
			cx,
			base - stroke_width_px * 0.4,
			stroke_width_px * 0.45,
			stroke_width_px * 0.45,
		),
		',' => {
			push_seg(
				&mut path,
				cx,
				base - stroke_width_px,
				cx - w * 0.2,
				base + size_px * 0.12,
			);
		}
		':' => {
			push_oval(
				&mut path,
				cx,
				mid,
				stroke_width_px * 0.4,
				stroke_width_px * 0.4,
			);
			push_oval(
				&mut path,
				cx,
				base - stroke_width_px * 0.4,
				stroke_width_px * 0.4,
				stroke_width_px * 0.4,
			);
		}
		';' => {
			push_oval(
				&mut path,
				cx,
				mid,
				stroke_width_px * 0.4,
				stroke_width_px * 0.4,
			);
			push_seg(
				&mut path,
				cx,
				base - stroke_width_px,
				cx - w * 0.2,
				base + size_px * 0.12,
			);
		}
		'-' | '–' | '—' => push_seg(&mut path, l, mid, r, mid),
		'_' => push_seg(
			&mut path,
			l,
			base + size_px * 0.08,
			r,
			base + size_px * 0.08,
		),
		'+' => {
			push_seg(&mut path, l, mid, r, mid);
			push_seg(&mut path, cx, mid - w * 0.45, cx, mid + w * 0.45);
		}
		'=' => {
			push_seg(&mut path, l, mid - size_px * 0.10, r, mid - size_px * 0.10);
			push_seg(&mut path, l, mid + size_px * 0.10, r, mid + size_px * 0.10);
		}
		'/' => push_seg(&mut path, r, cap, l, base),
		'\\' => push_seg(&mut path, l, cap, r, base),
		'!' => {
			push_seg(&mut path, cx, cap, cx, base - size_px * 0.18);
			push_oval(
				&mut path,
				cx,
				base - stroke_width_px * 0.4,
				stroke_width_px * 0.4,
				stroke_width_px * 0.4,
			);
		}
		'?' => {
			path.commands
				.push(PathCommand::MoveTo(Point::new(l, cap + size_px * 0.14)));
			path.commands.push(PathCommand::QuadTo(
				Point::new(cx, cap - size_px * 0.06),
				Point::new(r, cap + size_px * 0.16),
			));
			path.commands.push(PathCommand::QuadTo(
				Point::new(r, mid),
				Point::new(cx, mid + size_px * 0.14),
			));
			push_oval(
				&mut path,
				cx,
				base - stroke_width_px * 0.4,
				stroke_width_px * 0.4,
				stroke_width_px * 0.4,
			);
		}
		'(' => {
			path.commands.push(PathCommand::MoveTo(Point::new(r, cap)));
			path.commands.push(PathCommand::QuadTo(
				Point::new(l, mid),
				Point::new(r, desc * 0.6),
			));
		}
		')' => {
			path.commands.push(PathCommand::MoveTo(Point::new(l, cap)));
			path.commands.push(PathCommand::QuadTo(
				Point::new(r, mid),
				Point::new(l, desc * 0.6),
			));
		}
		'[' => {
			push_seg(&mut path, r, cap, l, cap);
			push_seg(&mut path, l, cap, l, desc * 0.5);
			push_seg(&mut path, l, desc * 0.5, r, desc * 0.5);
		}
		']' => {
			push_seg(&mut path, l, cap, r, cap);
			push_seg(&mut path, r, cap, r, desc * 0.5);
			push_seg(&mut path, r, desc * 0.5, l, desc * 0.5);
		}
		'<' => {
			push_seg(&mut path, r, xh, l, mid);
			push_seg(&mut path, l, mid, r, base);
		}
		'>' => {
			push_seg(&mut path, l, xh, r, mid);
			push_seg(&mut path, r, mid, l, base);
		}
		'|' => push_seg(&mut path, cx, cap, cx, desc * 0.6),
		'\'' => push_seg(&mut path, cx, cap, cx, cap + size_px * 0.22),
		'"' => {
			push_seg(
				&mut path,
				cx - w * 0.25,
				cap,
				cx - w * 0.25,
				cap + size_px * 0.22,
			);
			push_seg(
				&mut path,
				cx + w * 0.25,
				cap,
				cx + w * 0.25,
				cap + size_px * 0.22,
			);
		}
		'0' => {
			push_oval(&mut path, cx, cap * 0.5, w * 0.48, -cap * 0.5);
			push_seg(
				&mut path,
				l + w * 0.15,
				base - size_px * 0.14,
				r - w * 0.15,
				cap + size_px * 0.14,
			);
		}
		'1' => {
			push_seg(&mut path, l + w * 0.15, cap + size_px * 0.18, cx, cap);
			push_seg(&mut path, cx, cap, cx, base);
			push_seg(&mut path, l + w * 0.1, base, r - w * 0.1, base);
		}
		'2' => {
			path.commands
				.push(PathCommand::MoveTo(Point::new(l, cap + size_px * 0.16)));
			path.commands.push(PathCommand::QuadTo(
				Point::new(cx, cap - size_px * 0.06),
				Point::new(r, cap + size_px * 0.18),
			));
			path.commands.push(PathCommand::LineTo(Point::new(l, base)));
			path.commands.push(PathCommand::LineTo(Point::new(r, base)));
		}
		'3' => {
			push_seg(&mut path, l, cap, r, cap);
			push_seg(&mut path, r, cap, cx, mid);
			push_seg(&mut path, cx, mid, r, mid + size_px * 0.12);
			push_seg(&mut path, r, mid + size_px * 0.12, r, base);
			push_seg(&mut path, r, base, l, base);
		}
		'4' => {
			push_seg(&mut path, r - w * 0.2, base, r - w * 0.2, cap);
			push_seg(&mut path, r - w * 0.2, cap, l, mid + size_px * 0.08);
			push_seg(&mut path, l, mid + size_px * 0.08, r, mid + size_px * 0.08);
		}
		'5' => {
			push_seg(&mut path, r, cap, l, cap);
			push_seg(&mut path, l, cap, l, mid);
			push_seg(&mut path, l, mid, r, mid);
			push_seg(&mut path, r, mid, r, base);
			push_seg(&mut path, r, base, l, base);
		}
		'6' => {
			push_seg(&mut path, r, cap, l, cap);
			push_seg(&mut path, l, cap, l, base);
			push_oval(
				&mut path,
				cx,
				f32::midpoint(mid, base),
				w * 0.46,
				(base - mid) * 0.5,
			);
		}
		'7' => {
			push_seg(&mut path, l, cap, r, cap);
			push_seg(&mut path, r, cap, cx - w * 0.15, base);
		}
		'8' => {
			push_oval(
				&mut path,
				cx,
				f32::midpoint(cap, mid),
				w * 0.42,
				(mid - cap) * 0.5,
			);
			push_oval(
				&mut path,
				cx,
				f32::midpoint(mid, base),
				w * 0.46,
				(base - mid) * 0.5,
			);
		}
		'9' => {
			push_oval(
				&mut path,
				cx,
				f32::midpoint(cap, mid),
				w * 0.46,
				(mid - cap) * 0.5,
			);
			push_seg(&mut path, r, f32::midpoint(cap, mid), r, base);
			push_seg(&mut path, r, base, l, base);
		}
		'i' => {
			push_seg(&mut path, cx, xh, cx, base);
			push_oval(
				&mut path,
				cx,
				cap + stroke_width_px * 0.5,
				stroke_width_px * 0.45,
				stroke_width_px * 0.45,
			);
		}
		'l' => push_seg(&mut path, cx, cap, cx, base),
		't' => {
			push_seg(&mut path, cx, cap + size_px * 0.10, cx, base);
			push_seg(&mut path, l, xh, r, xh);
			push_seg(&mut path, cx, base, r, base);
		}
		'f' => {
			push_seg(&mut path, cx, cap, cx, base);
			push_seg(&mut path, cx, cap, r, cap);
			push_seg(&mut path, l, xh, r, xh);
		}
		'r' => {
			push_seg(&mut path, l, xh, l, base);
			path.commands
				.push(PathCommand::MoveTo(Point::new(l, xh + size_px * 0.10)));
			path.commands.push(PathCommand::QuadTo(
				Point::new(cx, xh),
				Point::new(r, xh + size_px * 0.06),
			));
		}
		'j' => {
			push_seg(&mut path, cx, xh, cx, desc);
			push_seg(&mut path, cx, desc, l, desc);
			push_oval(
				&mut path,
				cx,
				cap + stroke_width_px * 0.5,
				stroke_width_px * 0.45,
				stroke_width_px * 0.45,
			);
		}
		'g' => {
			push_oval(&mut path, cx, xh * 0.5, w * 0.46, -xh * 0.5);
			push_seg(&mut path, r, xh, r, desc);
			push_seg(&mut path, r, desc, l, desc);
		}
		'p' => {
			push_seg(&mut path, l, xh, l, desc);
			push_oval(&mut path, cx, xh * 0.5, w * 0.46, -xh * 0.5);
		}
		'q' => {
			push_seg(&mut path, r, xh, r, desc);
			push_oval(&mut path, cx, xh * 0.5, w * 0.46, -xh * 0.5);
		}
		'y' => {
			push_seg(&mut path, l, xh, cx, base);
			push_seg(&mut path, r, xh, l + w * 0.1, desc);
		}
		'b' => {
			push_seg(&mut path, l, cap, l, base);
			push_oval(&mut path, cx, xh * 0.5, w * 0.46, -xh * 0.5);
		}
		'd' => {
			push_seg(&mut path, r, cap, r, base);
			push_oval(&mut path, cx, xh * 0.5, w * 0.46, -xh * 0.5);
		}
		'h' => {
			push_seg(&mut path, l, cap, l, base);
			push_seg(&mut path, l, xh, r, xh);
			push_seg(&mut path, r, xh, r, base);
		}
		'k' => {
			push_seg(&mut path, l, cap, l, base);
			push_seg(&mut path, r, xh, l, xh * 0.45);
			push_seg(&mut path, l, xh * 0.45, r, base);
		}
		'n' => {
			push_seg(&mut path, l, xh, l, base);
			push_seg(&mut path, l, xh, r, xh);
			push_seg(&mut path, r, xh, r, base);
		}
		'm' => {
			push_seg(&mut path, l, xh, l, base);
			push_seg(&mut path, l, xh, r, xh);
			push_seg(&mut path, cx, xh, cx, base);
			push_seg(&mut path, r, xh, r, base);
		}
		'e' => {
			push_oval(&mut path, cx, xh * 0.5, w * 0.46, -xh * 0.5);
			push_seg(&mut path, l, xh * 0.5, r, xh * 0.5);
		}
		'a' => {
			push_oval(&mut path, cx, xh * 0.45, w * 0.44, -xh * 0.45);
			push_seg(&mut path, r, xh, r, base);
		}

		_ => match ch_upper {
			'A' => {
				push_seg(&mut path, l, base, cx, top);
				push_seg(&mut path, cx, top, r, base);
				push_seg(
					&mut path,
					l + w * 0.2,
					(top + base) * 0.42,
					r - w * 0.2,
					(top + base) * 0.42,
				);
			}
			'B' => {
				push_seg(&mut path, l, top, l, base);
				push_seg(&mut path, l, top, r - w * 0.15, top);
				push_seg(&mut path, r - w * 0.15, top, r - w * 0.15, mid);
				push_seg(&mut path, l, mid, r, mid);
				push_seg(&mut path, r, mid, r, base);
				push_seg(&mut path, r, base, l, base);
			}
			'C' => {
				path.commands
					.push(PathCommand::MoveTo(Point::new(r, top + size_px * 0.10)));
				path.commands.push(PathCommand::CubicTo(
					Point::new(l - w * 0.1, top - size_px * 0.04),
					Point::new(l - w * 0.1, base + size_px * 0.04),
					Point::new(r, base - size_px * 0.10),
				));
			}
			'D' => {
				push_seg(&mut path, l, top, l, base);
				path.commands.push(PathCommand::MoveTo(Point::new(l, top)));
				path.commands.push(PathCommand::CubicTo(
					Point::new(r + w * 0.15, top),
					Point::new(r + w * 0.15, base),
					Point::new(l, base),
				));
			}
			'E' => {
				push_seg(&mut path, l, top, l, base);
				push_seg(&mut path, l, top, r, top);
				push_seg(&mut path, l, mid, r - w * 0.15, mid);
				push_seg(&mut path, l, base, r, base);
			}
			'F' => {
				push_seg(&mut path, l, top, l, base);
				push_seg(&mut path, l, top, r, top);
				push_seg(&mut path, l, mid, r - w * 0.15, mid);
			}
			'G' => {
				path.commands
					.push(PathCommand::MoveTo(Point::new(r, top + size_px * 0.10)));
				path.commands.push(PathCommand::CubicTo(
					Point::new(l - w * 0.1, top - size_px * 0.04),
					Point::new(l - w * 0.1, base + size_px * 0.04),
					Point::new(r, base - size_px * 0.06),
				));
				push_seg(&mut path, r, base - size_px * 0.06, r, mid);
				push_seg(&mut path, r, mid, cx, mid);
			}
			'H' => {
				push_seg(&mut path, l, top, l, base);
				push_seg(&mut path, r, top, r, base);
				push_seg(&mut path, l, mid, r, mid);
			}
			'I' => {
				push_seg(&mut path, cx, top, cx, base);
				push_seg(&mut path, l, top, r, top);
				push_seg(&mut path, l, base, r, base);
			}
			'J' => {
				push_seg(&mut path, r, top, r, base - size_px * 0.12);
				path.commands
					.push(PathCommand::MoveTo(Point::new(r, base - size_px * 0.12)));
				path.commands.push(PathCommand::QuadTo(
					Point::new(cx, base + size_px * 0.06),
					Point::new(l, base - size_px * 0.12),
				));
			}
			'K' => {
				push_seg(&mut path, l, top, l, base);
				push_seg(&mut path, r, top, l, mid);
				push_seg(&mut path, l, mid, r, base);
			}
			'L' => {
				push_seg(&mut path, l, top, l, base);
				push_seg(&mut path, l, base, r, base);
			}
			'M' => {
				push_seg(&mut path, l, base, l, top);
				push_seg(&mut path, l, top, cx, mid);
				push_seg(&mut path, cx, mid, r, top);
				push_seg(&mut path, r, top, r, base);
			}
			'N' => {
				push_seg(&mut path, l, base, l, top);
				push_seg(&mut path, l, top, r, base);
				push_seg(&mut path, r, base, r, top);
			}
			'O' => push_oval(&mut path, cx, top * 0.5, w * 0.48, -top * 0.5),
			'P' => {
				push_seg(&mut path, l, top, l, base);
				push_seg(&mut path, l, top, r, top);
				push_seg(&mut path, r, top, r, mid);
				push_seg(&mut path, r, mid, l, mid);
			}
			'Q' => {
				push_oval(&mut path, cx, top * 0.5, w * 0.48, -top * 0.5);
				push_seg(
					&mut path,
					cx + w * 0.12,
					mid + size_px * 0.14,
					r + w * 0.06,
					base + size_px * 0.06,
				);
			}
			'R' => {
				push_seg(&mut path, l, top, l, base);
				push_seg(&mut path, l, top, r, top);
				push_seg(&mut path, r, top, r, mid);
				push_seg(&mut path, r, mid, l, mid);
				push_seg(&mut path, cx, mid, r, base);
			}
			'S' => {
				let m = top * 0.5;
				push_seg(&mut path, r, top, l, top);
				push_seg(&mut path, l, top, l, m);
				push_seg(&mut path, l, m, r, m);
				push_seg(&mut path, r, m, r, base);
				push_seg(&mut path, r, base, l, base);
			}
			'T' => {
				push_seg(&mut path, l, top, r, top);
				push_seg(&mut path, cx, top, cx, base);
			}
			'U' => {
				push_seg(&mut path, l, top, l, base - size_px * 0.14);
				path.commands
					.push(PathCommand::MoveTo(Point::new(l, base - size_px * 0.14)));
				path.commands.push(PathCommand::QuadTo(
					Point::new(cx, base + size_px * 0.06),
					Point::new(r, base - size_px * 0.14),
				));
				push_seg(&mut path, r, base - size_px * 0.14, r, top);
			}
			'V' => {
				push_seg(&mut path, l, top, cx, base);
				push_seg(&mut path, cx, base, r, top);
			}
			'W' => {
				push_seg(&mut path, l, top, l + w * 0.25, base);
				push_seg(&mut path, l + w * 0.25, base, cx, (top + base) * 0.45);
				push_seg(&mut path, cx, (top + base) * 0.45, r - w * 0.25, base);
				push_seg(&mut path, r - w * 0.25, base, r, top);
			}
			'X' => {
				push_seg(&mut path, l, top, r, base);
				push_seg(&mut path, r, top, l, base);
			}
			'Y' => {
				push_seg(&mut path, l, top, cx, mid);
				push_seg(&mut path, r, top, cx, mid);
				push_seg(&mut path, cx, mid, cx, base);
			}
			'Z' => {
				push_seg(&mut path, l, top, r, top);
				push_seg(&mut path, r, top, l, base);
				push_seg(&mut path, l, base, r, base);
			}
			_ => {
				// Clean `.notdef` box for unsupported fallback glyphs.
				push_seg(&mut path, l, cap, r, cap);
				push_seg(&mut path, r, cap, r, base);
				push_seg(&mut path, r, base, l, base);
				push_seg(&mut path, l, base, l, cap);
			}
		},
	}

	GlyphOutline {
		path,
		stroke_width_px,
		advance_px,
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn rejects_malformed_and_oversized_fonts() {
		assert!(matches!(FontFace::parse(b""), Err(FontError::Invalid(_))));
		assert!(matches!(
			FontFace::parse(b"NOTAFONT12345678"),
			Err(FontError::Invalid(_))
		));
	}

	#[test]
	fn parses_real_system_truetype_font_if_installed() {
		let path = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
		let Ok(bytes) = std::fs::read(path) else {
			return;
		};
		let face = FontFace::parse(&bytes).expect("parse DejaVuSans.ttf");
		assert!(face.metrics().units_per_em >= 1000.0);
		let gid_a = face.glyph_id('A');
		let gid_v = face.glyph_id('V');
		let gid_e_acute = face.glyph_id('é');

		assert_ne!(gid_a, 0);
		assert_ne!(gid_v, 0);
		assert_ne!(gid_e_acute, 0);

		let outline_a = face.glyph_outline(gid_a, 32.0);
		assert!(!outline_a.path.commands.is_empty());
		assert!(outline_a.advance_px > 10.0);

		// Composite accented glyph `é` must decode both base `e` and acute accent.
		let outline_e = face.glyph_outline(gid_e_acute, 32.0);
		assert!(!outline_e.path.commands.is_empty());
	}

	/// A letter made of a square 100 units wide, and of the same at half its size,
	/// moved right by 200 units and up by 300.
	#[test]
	fn the_parts_of_a_letter_keep_their_places_at_every_size() {
		fn words(words: &[i16]) -> impl Iterator<Item = u8> + '_ {
			words.iter().flat_map(|word| word.to_be_bytes())
		}

		let loca = [0_u32, 34, 62].into_iter().flat_map(u32::to_be_bytes);
		// One contour that ends at its fourth point, no instructions, four points on
		// the curve, and how far each is from the one before.
		let square = words(&[1, 0, 0, 100, 100, 3, 0, 0x0101, 0x0101])
			.chain(words(&[0, 100, 0, -100]))
			.chain(words(&[0, 0, 100, 0]));
		let letter = words(&[-1, 0, 0, 250, 350])
			.chain(words(&[0x0023, 0, 0, 0]))
			.chain(words(&[0x000B, 0, 200, 300, 0x2000]));
		let face = FontFace {
			data: loca.chain(square).chain(letter).collect(),
			metrics: FontMetrics {
				units_per_em: 1000.0,
				ascender: 800.0,
				descender: -200.0,
				line_gap: 0.0,
			},
			num_glyphs: 2,
			num_hmetrics: 1,
			long_loca: true,
			hmtx: (0, 0),
			loca: (0, 12),
			glyf: (12, 62),
			cmap_ranges: Vec::new(),
			cmap_glyph_ids: Vec::new(),
			kern_pairs: Vec::new(),
		};

		for size in [10.0, 1000.0] {
			let unit = size / 1000.0;
			let bounds = face.glyph_outline(1, size).path.bounds().unwrap();
			let sides = [bounds.x, bounds.y, bounds.width, bounds.height];
			let expected = [0.0, -350.0, 250.0, 350.0].map(|side| side * unit);

			for (side, expected) in sides.into_iter().zip(expected) {
				assert!(
					(side - expected).abs() < 0.001 * size,
					"{sides:?} at {size}"
				);
			}
		}
	}

	#[test]
	fn fallback_font_generates_proportional_vector_outlines() {
		let wide = fallback_glyph_outline('W', 24.0);
		let narrow = fallback_glyph_outline('i', 24.0);
		assert!(wide.advance_px > narrow.advance_px * 2.0);
		assert!(!wide.path.commands.is_empty());
		assert!(!narrow.path.commands.is_empty());
	}
}
