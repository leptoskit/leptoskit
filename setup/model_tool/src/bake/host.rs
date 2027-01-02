//! Host-side PNG/KTX2 file I/O, GLB mesh loading, and CLI handlers (`bake`, `query coverage`).
use super::{
	BakeConfig, BakeOutput,
	accel::BakeTree,
	alpha::{
		self, CoverageReport, DEFAULT_ALPHA_CUTOFF, DEFAULT_MAX_DRIFT_PP, DEFAULT_MIN_MIP_SIDE,
	},
	apply_padding, encode_ktx2, evaluate_normal_accuracy, fixtures, raster_and_bake,
};
use crate::{
	digest,
	evaluate::peak_rss_kib,
	failure::{Code, Failure, Result},
	kernel::{self, Corner, Mesh},
};
use glam::Vec3;
use serde_json::{Value, json};
use std::{
	fs,
	path::Path,
	time::{Duration, Instant},
};

/// Default alpha cutoff exported for CLI option defaults.
pub const DEFAULT_CUTOFF: f32 = DEFAULT_ALPHA_CUTOFF;
/// Default card size for `query coverage` when no input PNG is supplied.
pub const DEFAULT_CARD_SIZE: usize = 512;
/// Default reference patch bake size.
pub const DEFAULT_PATCH_SIZE: usize = 256;
/// Default Task K bake size.
pub const DEFAULT_TASK_K_SIZE: usize = 1024;

const GLB_MIN_BYTES: usize = 28;
const GLB_JSON_OFFSET: usize = 20;
const GLB_CHUNK_HEADER: usize = 8;
const GLTF_FLOAT: u64 = 5126;
const GLTF_U16: u64 = 5123;
const GLTF_U32: u64 = 5125;
const VEC3_BYTES: usize = 12;
const VEC2_BYTES: usize = 8;
const CAVITY_SAMPLE_RADIUS_M: f64 = 0.0035;
const RIM_SAMPLE_MIN_M: f64 = 0.06;
const MIN_CARD_SIDE: usize = 16;
const MAX_CARD_SIDE: usize = 2048;

/// CLI parameters for the `bake` command.
pub struct BakeRequest<'a> {
	pub out: &'a Path,
	pub fixture: Option<&'a str>,
	pub high: Option<&'a Path>,
	pub low: Option<&'a Path>,
	pub config: BakeConfig,
	pub cutoff: f32,
	pub ktx2: bool,
}

/// CLI parameters for the `query coverage` command.
pub struct CoverageRequest<'a> {
	pub file: Option<&'a Path>,
	pub size: usize,
	pub mode: &'a str,
	pub cutoff: f32,
	pub min_mip_side: usize,
	pub max_drift_pp: f64,
}

fn encode_png(bytes: &[u8], [width, height]: [usize; 2], color: png::ColorType) -> Result<Vec<u8>> {
	let mut out = Vec::with_capacity(bytes.len() / 2);
	let mut encoder = png::Encoder::new(&mut out, width as u32, height as u32);
	encoder.set_color(color);
	encoder.set_depth(png::BitDepth::Eight);
	encoder.set_compression(png::Compression::Fast);
	encoder.set_filter(png::FilterType::Sub);
	encoder
		.write_header()
		.and_then(|mut writer| writer.write_image_data(bytes))
		.map_err(|error| {
			Failure::new(
				Code::CodecFailed,
				format!("failed to encode PNG: {error}"),
				"verify bake dimensions and retry",
			)
		})?;
	Ok(out)
}

/// Encodes baked `RGB8` normal map and `L8` AO map as PNG bytes in parallel.
pub fn encode_bake_pngs(output: &BakeOutput) -> Result<(Vec<u8>, Vec<u8>)> {
	let (normal, occlusion) = rayon::join(
		|| {
			encode_png(
				output.normals.as_flattened(),
				output.size,
				png::ColorType::Rgb,
			)
		},
		|| encode_png(&output.ao, output.size, png::ColorType::Grayscale),
	);
	Ok((normal?, occlusion?))
}

/// Encodes an `RGBA8` texture as PNG bytes.
pub fn encode_rgba8_png(pixels: &[[u8; 4]], size: [usize; 2]) -> Result<Vec<u8>> {
	encode_png(pixels.as_flattened(), size, png::ColorType::Rgba)
}

fn decode_png_pixels(data: &[u8], color_type: png::ColorType) -> Result<Vec<[u8; 4]>> {
	match color_type {
		png::ColorType::Rgba => Ok(data.as_chunks::<4>().0.to_vec()),
		png::ColorType::Rgb => Ok(data
			.as_chunks::<3>()
			.0
			.iter()
			.map(|&[red, green, blue]| [red, green, blue, 255])
			.collect()),
		png::ColorType::GrayscaleAlpha => Ok(data
			.as_chunks::<2>()
			.0
			.iter()
			.map(|&[luma, alpha]| [luma, luma, luma, alpha])
			.collect()),
		png::ColorType::Grayscale => Ok(data.iter().map(|&luma| [luma, luma, luma, 255]).collect()),
		other @ png::ColorType::Indexed => Err(Failure::new(
			Code::InvalidInput,
			format!("unsupported PNG colour type {other:?}"),
			"provide an RGBA, RGB, or grayscale PNG",
		)),
	}
}

/// Reads an 8-bit PNG file into `RGBA8` pixels and `[width, height]`.
pub fn load_rgba8_png(path: &Path) -> Result<(Vec<[u8; 4]>, [usize; 2])> {
	let file = fs::File::open(path).map_err(|err| Failure::io("open", path, &err))?;
	let mut decoder = png::Decoder::new(file);
	decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
	let mut reader = decoder.read_info().map_err(|err| {
		Failure::new(
			Code::InvalidInput,
			format!("cannot decode PNG {}: {err}", path.display()),
			"pass a valid PNG image",
		)
	})?;

	let mut buf = vec![0_u8; reader.output_buffer_size()];
	let info = reader.next_frame(&mut buf).map_err(|err| {
		Failure::new(
			Code::InvalidInput,
			format!("cannot read PNG pixels {}: {err}", path.display()),
			"pass an uncorrupted PNG image",
		)
	})?;
	let pixels = decode_png_pixels(&buf[..info.buffer_size()], info.color_type)?;
	Ok((pixels, [info.width as usize, info.height as usize]))
}

struct GlbAccessor<'a> {
	slice: &'a [u8],
	count: usize,
	stride: usize,
	component_type: u64,
}

fn accessor_stride(kind: Option<&str>, component_type: u64, idx: usize) -> Result<usize> {
	match (kind, component_type) {
		(Some("VEC3"), GLTF_FLOAT) => Ok(VEC3_BYTES),
		(Some("VEC2"), GLTF_FLOAT) => Ok(VEC2_BYTES),
		(Some("SCALAR"), GLTF_U16) => Ok(2),
		(Some("SCALAR"), GLTF_U32) => Ok(4),
		_ => Err(Failure::new(
			Code::InvalidInput,
			format!("unsupported GLB accessor format at index {idx}"),
			"export triangle meshes with float32 POSITION/TEXCOORD_0 and u16/u32 indices",
		)),
	}
}

fn glb_accessor<'a>(doc: &Value, bin: &'a [u8], idx: usize) -> Result<GlbAccessor<'a>> {
	let acc = &doc["accessors"][idx];
	let view_idx = acc["bufferView"].as_u64().ok_or_else(|| {
		Failure::new(
			Code::InvalidInput,
			"accessor missing bufferView",
			"use a valid GLB",
		)
	})? as usize;
	let view = &doc["bufferViews"][view_idx];
	let component_type = acc["componentType"].as_u64().unwrap_or(0);
	let default_stride = accessor_stride(acc["type"].as_str(), component_type, idx)?;
	let stride = view["byteStride"]
		.as_u64()
		.map_or(default_stride, |val| val as usize);

	let view_offset = view["byteOffset"].as_u64().unwrap_or(0) as usize;
	let acc_offset = acc["byteOffset"].as_u64().unwrap_or(0) as usize;
	let view_len = view["byteLength"].as_u64().unwrap_or(0) as usize;
	let count = acc["count"].as_u64().unwrap_or(0) as usize;
	let slice = bin
		.get(view_offset + acc_offset..view_offset + view_len)
		.ok_or_else(|| {
			Failure::new(
				Code::InvalidInput,
				"GLB bufferView exceeds BIN chunk length",
				"pass a valid binary glTF (.glb) file",
			)
		})?;

	Ok(GlbAccessor {
		slice,
		count,
		stride,
		component_type,
	})
}

fn read_f32(bytes: &[u8], offset: usize) -> f32 {
	f32::from_le_bytes([
		bytes[offset],
		bytes[offset + 1],
		bytes[offset + 2],
		bytes[offset + 3],
	])
}

fn parse_glb_chunks<'a>(bytes: &'a [u8], path: &Path) -> Result<(Value, &'a [u8])> {
	if bytes.len() < GLB_MIN_BYTES || &bytes[..4] != b"glTF" {
		return Err(Failure::new(
			Code::InvalidInput,
			format!("{} is not a binary glTF (.glb) file", path.display()),
			"pass a valid .glb mesh file",
		));
	}

	let json_len = u32::from_le_bytes(bytes[12..16].try_into().unwrap_or([0; 4])) as usize;
	let json_end = GLB_JSON_OFFSET + json_len;
	let json_bytes = bytes.get(GLB_JSON_OFFSET..json_end).ok_or_else(|| {
		Failure::new(
			Code::InvalidInput,
			"truncated GLB JSON chunk",
			"use a valid GLB",
		)
	})?;
	let doc: Value = serde_json::from_slice(json_bytes).map_err(|err| {
		Failure::new(
			Code::InvalidInput,
			format!("invalid GLB JSON: {err}"),
			"use a valid GLB",
		)
	})?;

	let bin_len = u32::from_le_bytes(
		bytes
			.get(json_end..json_end + 4)
			.and_then(|slice| slice.try_into().ok())
			.unwrap_or([0; 4]),
	) as usize;
	let bin_start = json_end + GLB_CHUNK_HEADER;
	let bin = bytes.get(bin_start..bin_start + bin_len).ok_or_else(|| {
		Failure::new(
			Code::InvalidInput,
			"truncated GLB BIN chunk",
			"use a valid GLB",
		)
	})?;
	Ok((doc, bin))
}

fn read_glb_indices(
	doc: &Value,
	bin: &[u8],
	prim: &Value,
	fallback_count: usize,
) -> Result<Vec<usize>> {
	let Some(idx) = prim["indices"].as_u64() else {
		return Ok((0..fallback_count).collect());
	};
	let acc = glb_accessor(doc, bin, idx as usize)?;
	let decode = |item: usize| {
		let offset = item * acc.stride;

		if acc.component_type == GLTF_U16 {
			usize::from(u16::from_le_bytes([
				acc.slice[offset],
				acc.slice[offset + 1],
			]))
		} else {
			u32::from_le_bytes([
				acc.slice[offset],
				acc.slice[offset + 1],
				acc.slice[offset + 2],
				acc.slice[offset + 3],
			]) as usize
		}
	};
	Ok((0..acc.count).map(decode).collect())
}

fn read_glb_uvs(acc: Option<GlbAccessor<'_>>, count: usize) -> Vec<[f32; 2]> {
	let Some(acc) = acc else {
		return vec![[0., 0.]; count];
	};
	(0..acc.count)
		.map(|item| {
			let offset = item * acc.stride;
			[read_f32(acc.slice, offset), read_f32(acc.slice, offset + 4)]
		})
		.collect()
}

/// Loads the first triangle primitive of a `.glb` file and computes welded smooth normals
/// and `MikkTSpace` corner tangents via [`kernel::shade`].
pub fn load_glb_mesh(path: &Path) -> Result<Mesh> {
	let bytes = fs::read(path).map_err(|err| Failure::io("read", path, &err))?;
	let (doc, bin) = parse_glb_chunks(&bytes, path)?;
	let prim = &doc["meshes"][0]["primitives"][0];
	let pos_idx = prim["attributes"]["POSITION"].as_u64().ok_or_else(|| {
		Failure::new(
			Code::InvalidInput,
			"GLB primitive lacks POSITION",
			"use a valid GLB",
		)
	})? as usize;

	let pos_acc = glb_accessor(&doc, bin, pos_idx)?;
	let uv_acc = prim["attributes"]["TEXCOORD_0"]
		.as_u64()
		.map(|idx| glb_accessor(&doc, bin, idx as usize))
		.transpose()?;
	let indices = read_glb_indices(&doc, bin, prim, pos_acc.count)?;
	let points: Vec<Vec3> = (0..pos_acc.count)
		.map(|item| {
			let offset = item * pos_acc.stride;
			Vec3::new(
				read_f32(pos_acc.slice, offset),
				read_f32(pos_acc.slice, offset + 4),
				read_f32(pos_acc.slice, offset + VEC2_BYTES),
			)
		})
		.collect();
	let uvs = read_glb_uvs(uv_acc, points.len());

	let faces: Vec<[Corner; 3]> = indices
		.as_chunks::<3>()
		.0
		.iter()
		.map(|tri| {
			[0, 1, 2].map(|slot| Corner {
				point: tri[slot],
				uv: uvs[tri[slot]],
				tangent: [0.; 4],
			})
		})
		.collect();

	kernel::shade(points, faces).map_err(|err| {
		Failure::new(
			Code::InvalidGeometry,
			format!(
				"failed to compute normals/tangents for {}: {err:#}",
				path.display()
			),
			"ensure the mesh has non-degenerate triangles",
		)
	})
}

fn write_file(path: &Path, bytes: &[u8]) -> Result<Value> {
	fs::write(path, bytes).map_err(|err| Failure::io("write", path, &err))?;
	Ok(json!({
		"file": path,
		"bytes": bytes.len(),
		"sha256": digest::sha256(bytes),
	}))
}

pub(super) fn millis(duration: Duration) -> f64 {
	duration.as_secs_f64() * 1000.
}

/// Samples mean AO inside the patch cavity bowl and along the flat outer rim so callers
/// can verify physically consistent occlusion darkening without inspecting pixels by eye.
fn patch_cavity_rim_ao(output: &BakeOutput) -> Value {
	let width = output.size[0];
	let (mut cavity_sum, mut cavity_n) = (0_u64, 0_usize);
	let (mut rim_sum, mut rim_n) = (0_u64, 0_usize);

	for (idx, &is_covered) in output.covered.iter().enumerate() {
		if !is_covered {
			continue;
		}

		let Some([pos_x, pos_z]) =
			fixtures::patch_xz_from_texel(idx % width, idx / width, output.size)
		else {
			continue;
		};
		let dist_cavity = libm::hypot(
			pos_x - fixtures::CAVITY_CENTER[0],
			pos_z - fixtures::CAVITY_CENTER[1],
		);

		if dist_cavity <= CAVITY_SAMPLE_RADIUS_M {
			cavity_sum += u64::from(output.ao[idx]);
			cavity_n += 1;
		} else if pos_x.abs().max(pos_z.abs()) >= RIM_SAMPLE_MIN_M {
			rim_sum += u64::from(output.ao[idx]);
			rim_n += 1;
		}
	}

	let mean = |sum: u64, count: usize| {
		if count > 0 {
			sum as f64 / (count as f64 * 255.)
		} else {
			0.
		}
	};

	json!({
		"cavityMean": mean(cavity_sum, cavity_n),
		"rimMean": mean(rim_sum, rim_n),
		"cavityTexels": cavity_n,
		"rimTexels": rim_n,
	})
}

fn run_card_bake(req: &BakeRequest<'_>) -> Result<Value> {
	let size = req.config.size[0];
	let start = Instant::now();
	let rgba = fixtures::reference_alpha_card(size);
	let naive = alpha::build_naive_mips(&rgba, [size, size]);
	let preserved = alpha::build_preserved_mips(&rgba, [size, size], req.cutoff);
	let naive_report = alpha::inspect_mips(
		&naive,
		req.cutoff,
		DEFAULT_MIN_MIP_SIDE,
		DEFAULT_MAX_DRIFT_PP,
	);
	let preserved_report = alpha::audit_mips(
		&preserved,
		req.cutoff,
		DEFAULT_MIN_MIP_SIDE,
		DEFAULT_MAX_DRIFT_PP,
	)?;

	fs::create_dir_all(req.out).map_err(|err| Failure::io("create", req.out, &err))?;
	let png_bytes = encode_rgba8_png(&preserved[0].pixels, preserved[0].size)?;
	let file = write_file(&req.out.join("card_mip0.png"), &png_bytes)?;
	Ok(json!({
		"fixture": "card",
		"size": [size, size],
		"alphaCutoff": req.cutoff,
		"naive": naive_report,
		"preserved": preserved_report,
		"file": file,
		"totalMs": millis(start.elapsed()),
		"peakRssKiB": peak_rss_kib(),
	}))
}

fn resolve_bake_inputs(req: &BakeRequest<'_>) -> Result<(&'static str, Mesh, Mesh, bool)> {
	match (req.high, req.low, req.fixture) {
		(Some(high_path), Some(low_path), None) => Ok((
			"glb",
			load_glb_mesh(high_path)?,
			load_glb_mesh(low_path)?,
			false,
		)),
		(None, None, None | Some("patch")) => {
			let (high_mesh, low_mesh) = fixtures::reference_patch_meshes().map_err(|err| {
				Failure::new(
					Code::InvalidGeometry,
					format!("reference patch failed: {err:#}"),
					"report this error in the tool",
				)
			})?;
			Ok(("patch", high_mesh, low_mesh, true))
		}
		(None, None, Some("task-k")) => {
			let (high_mesh, low_mesh) = fixtures::task_k_meshes().map_err(|err| {
				Failure::new(
					Code::InvalidGeometry,
					format!("task-k meshes failed: {err:#}"),
					"report this error in the tool",
				)
			})?;
			Ok(("task-k", high_mesh, low_mesh, false))
		}
		(Some(_), None, _) | (None, Some(_), _) => Err(Failure::new(
			Code::Usage,
			"`--high` and `--low` must both be given together",
			"pass both `--high HIGH.glb` and `--low LOW.glb`, or use `--fixture patch|task-k|card`",
		)),
		(Some(_), Some(_), Some(_)) => Err(Failure::new(
			Code::Usage,
			"pass either `--high`/`--low` or `--fixture`, not both",
			"remove `--fixture` when supplying mesh files",
		)),
		(None, None, Some(other)) => Err(Failure::new(
			Code::Usage,
			format!("unknown bake fixture `{other}`"),
			"use `--fixture patch`, `--fixture task-k`, or `--fixture card`",
		)
		.allowed(json!(["patch", "task-k", "card"]))),
	}
}

fn write_bake_outputs(
	out: &Path,
	output: &BakeOutput,
	ktx2: bool,
) -> Result<(Value, f64, f64, f64)> {
	let png_start = Instant::now();
	let (normal_png, ao_png) = encode_bake_pngs(output)?;
	let png_ms = millis(png_start.elapsed());

	fs::create_dir_all(out).map_err(|err| Failure::io("create", out, &err))?;
	let write_start = Instant::now();
	let mut files = json!({
		"normalPng": write_file(&out.join("normal.png"), &normal_png)?,
		"aoPng": write_file(&out.join("ao.png"), &ao_png)?,
	});
	let mut ktx2_ms = 0.0_f64;

	if ktx2 {
		let ktx_start = Instant::now();
		let (normal_ktx2, ao_ktx2) = encode_ktx2(output)?;
		ktx2_ms = millis(ktx_start.elapsed());
		files["normalKtx2"] = write_file(&out.join("normal.ktx2"), &normal_ktx2)?;
		files["aoKtx2"] = write_file(&out.join("ao.ktx2"), &ao_ktx2)?;
	}

	let write_ms = millis(write_start.elapsed());
	Ok((files, png_ms, ktx2_ms, write_ms))
}

/// Runs the `bake` CLI subcommand and returns its structured JSON report.
pub fn command_bake(req: &BakeRequest<'_>) -> Result<Value> {
	if req.fixture == Some("card") {
		return run_card_bake(req);
	}

	req.config.validate()?;
	let (source_label, high, low, is_patch) = resolve_bake_inputs(req)?;
	let total_start = Instant::now();

	let bvh_start = Instant::now();
	let tree = BakeTree::from_mesh(&high);
	let bvh_ms = millis(bvh_start.elapsed());

	let bake_start = Instant::now();
	let mut output = raster_and_bake(&tree, &low, req.config, None)?;
	let bake_ms = millis(bake_start.elapsed());

	let dilate_start = Instant::now();
	apply_padding(&mut output, req.config.padding_px);
	let dilate_ms = millis(dilate_start.elapsed());
	let (files, png_ms, ktx2_ms, write_ms) = write_bake_outputs(req.out, &output, req.ktx2)?;

	let mut reply = json!({
		"source": source_label,
		"config": req.config,
		"counts": output.counts,
		"aoStats": output.ao_stats,
		"digests": {
			"normalRgb8Sha256": output.normal_sha256,
			"aoL8Sha256": output.ao_sha256,
		},
		"files": files,
		"stagesMs": {
			"bvhBuild": bvh_ms,
			"rasterAndBake": bake_ms,
			"dilate": dilate_ms,
			"encodePng": png_ms,
			"encodeKtx2": ktx2_ms,
			"writeFiles": write_ms,
			"total": millis(total_start.elapsed()),
		},
		"threads": rayon::current_num_threads(),
		"peakRssKiB": peak_rss_kib(),
	});

	if is_patch {
		let accuracy = evaluate_normal_accuracy(&output, &low, |col, row, _| {
			let [pos_x, pos_z] = fixtures::patch_xz_from_texel(col, row, output.size)?;
			Some(fixtures::patch_height_and_normal(pos_x, pos_z).1)
		});
		reply["normalError"] = json!(accuracy);
		reply["cavityContrast"] = patch_cavity_rim_ao(&output);
	}

	Ok(reply)
}

fn load_coverage_input(req: &CoverageRequest<'_>) -> Result<(String, Vec<[u8; 4]>, [usize; 2])> {
	if let Some(path) = req.file {
		let (pixels, size) = load_rgba8_png(path)?;
		return Ok((path.display().to_string(), pixels, size));
	}

	if req.size < MIN_CARD_SIDE || !req.size.is_power_of_two() || req.size > MAX_CARD_SIDE {
		return Err(Failure::new(
			Code::LimitExceeded,
			format!(
				"reference card size {} must be a power of two in {MIN_CARD_SIDE}..={MAX_CARD_SIDE}",
				req.size
			),
			"use `--size 256` or `--size 512`",
		)
		.field("size"));
	}

	Ok((
		"fixture:card".to_owned(),
		fixtures::reference_alpha_card(req.size),
		[req.size, req.size],
	))
}

/// Runs the `query coverage` CLI subcommand inspecting or auditing alpha cutout mip coverage.
pub fn command_query_coverage(req: &CoverageRequest<'_>) -> Result<Value> {
	if !(req.cutoff.is_finite() && req.cutoff > 0. && req.cutoff <= 1.) {
		return Err(Failure::new(
			Code::LimitExceeded,
			format!("alpha cutoff {} is outside (0, 1]", req.cutoff),
			"set `--cutoff` between 0.01 and 1.0 (default 0.5)",
		)
		.field("cutoff"));
	}

	let (source, pixels, size) = load_coverage_input(req)?;

	match req.mode {
		"naive" => {
			let mips = alpha::build_naive_mips(&pixels, size);
			let report: CoverageReport =
				alpha::audit_mips(&mips, req.cutoff, req.min_mip_side, req.max_drift_pp)?;
			Ok(json!({"source": source, "mode": "naive", "size": size, "coverage": report}))
		}
		"preserved" => {
			let mips = alpha::build_preserved_mips(&pixels, size, req.cutoff);
			let report: CoverageReport =
				alpha::audit_mips(&mips, req.cutoff, req.min_mip_side, req.max_drift_pp)?;
			Ok(json!({"source": source, "mode": "preserved", "size": size, "coverage": report}))
		}
		"compare" => {
			let naive_mips = alpha::build_naive_mips(&pixels, size);
			let preserved_mips = alpha::build_preserved_mips(&pixels, size, req.cutoff);
			let naive =
				alpha::inspect_mips(&naive_mips, req.cutoff, req.min_mip_side, req.max_drift_pp);
			let preserved = alpha::inspect_mips(
				&preserved_mips,
				req.cutoff,
				req.min_mip_side,
				req.max_drift_pp,
			);
			Ok(json!({
				"source": source,
				"mode": "compare",
				"size": size,
				"naive": naive,
				"preserved": preserved,
				"naiveRejected": !naive.passed,
				"preservedPassed": preserved.passed,
			}))
		}
		other => Err(Failure::new(
			Code::Usage,
			format!("unknown coverage mode `{other}`"),
			"use `--mode naive`, `--mode preserved`, or `--mode compare`",
		)
		.allowed(json!(["naive", "preserved", "compare"]))),
	}
}
