//! Portable deterministic modelling kernel and optional host CLI/renderer tooling.
//!
//! Build with `--no-default-features` on `wasm32-unknown-unknown` to compile only the
//! pure CPU deterministic subset (mesh evaluation, ring builder, welding, `MikkTSpace`
//! tangents, QBVH UV1 visibility ramp, linear-light mipmaps, direct BC5/BC7/KTX2
//! encoding, GLB packing, SHA-256 digests, and seam verification).
#[cfg(feature = "host")]
mod advice;
pub mod bake;
pub mod basis;
#[cfg(feature = "host")]
mod bench;
pub mod block;
pub mod bvh;
#[cfg(feature = "host")]
mod camera;
#[cfg(feature = "host")]
mod cli;
pub mod cloth;
#[cfg(feature = "host")]
mod codec;
pub mod dense;
#[cfg(feature = "host")]
mod describe;
pub mod digest;
#[cfg(feature = "host")]
mod evaluate;
pub mod failure;
pub mod fit;
pub mod glb;
pub mod kernel;
pub mod ktx2;
pub mod lens;
pub mod outline;
pub mod package;
#[cfg(feature = "host")]
mod picture;
#[cfg(all(test, feature = "host"))]
mod picture_tests;
pub mod pins;
#[cfg(feature = "host")]
mod preview;
#[cfg(feature = "host")]
mod query;
pub mod recipe;
#[cfg(all(test, feature = "host"))]
mod recipe_tests;
pub mod repro;
pub mod revolve;
#[cfg(feature = "host")]
mod seen;
#[cfg(feature = "host")]
mod serve;
#[cfg(feature = "host")]
mod session;
pub mod sitter;
#[cfg(feature = "host")]
mod solving;
pub mod spread;
#[cfg(feature = "host")]
mod stamp;
pub mod stone;
#[cfg(feature = "host")]
mod store;
pub mod strict;
#[cfg(feature = "host")]
mod studio;
pub mod texture;
pub mod trace;
pub mod verify;
pub mod warp;

pub use stone::{DEFAULT_SEED, LEVELS};

#[cfg(feature = "host")]
use anyhow::{Result, bail, ensure};
#[cfg(feature = "host")]
use describe::Example;
#[cfg(feature = "host")]
use leptoskit_3d::{Asset, ProceduralMaterial};
#[cfg(feature = "host")]
use serde_json::json;
#[cfg(feature = "host")]
use sitter::{FULL, Sitter};
#[cfg(feature = "host")]
use std::{env, fs, path::Path, process::ExitCode};

// Worked recipes that `describe` prints. The recipe modules themselves name no asset.
#[cfg(feature = "host")]
pub const EXAMPLES: [Example; 3] = [
	Example {
		name: "beach_stone",
		recipe: include_str!("../recipes/beach_stone/recipe.json"),
		fits: false,
	},
	Example {
		name: "house_wall",
		recipe: include_str!("../recipes/house_wall/recipe.json"),
		fits: false,
	},
	Example {
		name: "clay_portrait",
		recipe: repro::PORTRAIT_RECIPE,
		fits: true,
	},
];
#[cfg(feature = "host")]
pub const PIGMENT_FILES: [&str; 2] = ["pigment_colour.rgb8", "pigment_normal.rgb8"];
// The commands from before recipes. Every other first word is answered as JSON.
#[cfg(feature = "host")]
pub const FIXED: [&str; 5] = ["cube", "stone", "picture", "stone-inputs", "head-inputs"];

// Stage beside the destination so publishing both levels and their shared
// textures takes a single rename on the same filesystem.
#[cfg(feature = "host")]
pub fn export(out: &Path, seed: u32) -> Result<()> {
	ensure!(!out.exists(), "choose a new output directory");
	let parent = out
		.parent()
		.filter(|p| !p.as_os_str().is_empty())
		.unwrap_or(Path::new("."));
	fs::create_dir_all(parent)?;
	let stage = tempfile::tempdir_in(parent)?;
	let dir = stage.path();
	texture::write(dir, seed)?;

	for (file, n, sections, limit) in LEVELS {
		let mesh = kernel::rings(n, sections, stone::point)?;

		fs::write(dir.join(file), glb::encode(&mesh))?;
		glb::reload(dir, file, limit)?;
	}

	fs::rename(dir, out)?;
	Ok(())
}

// The beach stone recipe reads its pigment as locked pixels. This writes them, so the
// port of the game's generator stays outside the recipe modules.
#[cfg(feature = "host")]
fn pigment(out: &Path, seed: u32) -> Result<()> {
	fs::create_dir_all(out)?;

	for (file, pixels) in PIGMENT_FILES.into_iter().zip(stone::maps(seed)) {
		let bytes = pixels.as_flattened();
		fs::write(out.join(file), bytes)?;
		println!(
			"{}",
			json!({
				"kind": "rgb8", "file": file, "sha256": digest::sha256(bytes),
				"width": stone::WIDTH, "height": stone::HEIGHT
			})
		);
	}

	Ok(())
}

// The clay portrait fits a made-up head, so that no photograph of anyone is needed and the
// right answer is known. This writes it, and prints what the lock says of each file.
#[cfg(feature = "host")]
fn head(out: &Path) -> Result<()> {
	fs::create_dir_all(out)?;
	let kinds = [("sitterBasis", "basis"), ("sitterTraces", "traces")];

	for ((name, kind), (file, bytes)) in kinds.into_iter().zip(Sitter::of(FULL)?.files()) {
		fs::write(out.join(file), &bytes)?;
		println!(
			"{}",
			json!({name: {
				"kind": kind, "file": file, "sha256": digest::sha256(&bytes), "bytes": bytes.len()
			}})
		);
	}

	Ok(())
}

#[cfg(feature = "host")]
fn run_fixed(args: &[String]) -> Result<()> {
	match args {
		[command] if command == "cube" => {
			let cube = Asset::box_mesh([1.; 3], ProceduralMaterial::default());
			let [min, max] = kernel::bounds(cube.pieces().flat_map(|p| p.triangles().flatten()));
			println!("{}", json!({"min":min.to_array(),"max":max.to_array()}));
			Ok(())
		}
		[command, out] if command == "stone" => export(Path::new(out), DEFAULT_SEED),
		[command, out, seed] if command == "stone" => export(Path::new(out), seed.parse()?),
		[command, out] if command == "picture" => {
			let dir = Path::new(out);
			let (file, _, _, limit) = LEVELS[0];
			preview::render(dir, glb::reload(dir, file, limit)?)
		}
		[command, out] if command == "stone-inputs" => pigment(Path::new(out), DEFAULT_SEED),
		[command, out, seed] if command == "stone-inputs" => pigment(Path::new(out), seed.parse()?),
		[command, out] if command == "head-inputs" => head(Path::new(out)),
		_ => bail!(
			"usage: leptoskit_model_tool cube | stone NEW_DIR [SEED] | picture DIR | stone-inputs DIR \
			 [SEED] | head-inputs DIR | describe | check RECIPE | run RECIPE --out FOLDER | query FOLDER QUESTION | bench \
			 PARENT EDITED | reproducibility [--wasm FILE]"
		),
	}
}

// Keep picture loading separate because export and its checks must work
// on a CPU worker without a graphics device.
#[cfg(feature = "host")]
pub fn run_cli() -> Result<ExitCode> {
	let args: Vec<_> = env::args().skip(1).collect();

	if let Some(status) = cli::run(&args, &EXAMPLES, &FIXED) {
		return Ok(status);
	}

	run_fixed(&args)?;
	Ok(ExitCode::SUCCESS)
}

#[cfg(all(test, feature = "host"))]
mod tests {
	use super::*;
	use std::collections::BTreeSet;

	fn assert_closed(mesh: &kernel::Mesh) {
		let mut edges = BTreeSet::new();

		for face in &mesh.faces {
			let [a, b, c] = face.map(|c| mesh.points[c.point]);
			assert!((b - a).cross(c - a).dot(a) > 0.);

			for i in 0..3 {
				assert!(edges.insert((face[i].point, face[(i + 1) % 3].point)));
			}
		}

		assert!(edges.iter().all(|&(a, b)| edges.contains(&(b, a))));
	}

	#[test]
	fn welded_rings_with_corner_seams() -> Result<()> {
		for ((_, n, sections, _), count, expected_mm) in [
			(LEVELS[0], 1496, [82.16163, 30.90644, 61.1041]),
			(LEVELS[1], 196, [81.35027, 30.52537, 60.36049]),
		] {
			let mesh = kernel::rings(n, sections, stone::point)?;
			assert_eq!(mesh.points.len(), 2 + n * (sections - 1));
			assert_eq!(mesh.faces.len(), count);
			let [lower, upper] = kernel::bounds(mesh.points.iter().copied());
			assert!(((upper - lower) * 1000.).abs_diff_eq(expected_mm.into(), 0.0001));
			assert_closed(&mesh);

			for longitude in [0., 1.] {
				assert!(
					mesh.faces
						.iter()
						.flatten()
						.any(|c| c.point == 1 && c.uv[0] == longitude)
				);
			}

			assert_eq!(
				mesh.faces.iter().flatten().filter(|c| c.point == 0).count(),
				n
			);
			assert_eq!(
				glb::encode(&mesh),
				glb::encode(&kernel::rings(n, sections, stone::point)?)
			);
		}
		Ok(())
	}

	#[test]
	fn identical_checked_files() -> Result<()> {
		let root = tempfile::tempdir()?;
		let first = root.path().join("a");
		let second = root.path().join("b");
		export(&first, DEFAULT_SEED)?;
		export(&second, DEFAULT_SEED)?;

		for file in LEVELS
			.map(|l| l.0)
			.into_iter()
			.chain(texture::MAPS.map(texture::Map::name))
		{
			ensure!(
				fs::read(first.join(file))? == fs::read(second.join(file))?,
				"different {file}"
			);
		}
		Ok(())
	}
}
