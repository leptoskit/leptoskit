mod bench;
mod cli;
mod describe;
mod evaluate;
mod failure;
mod glb;
mod kernel;
#[cfg(all(unix, target_pointer_width = "64"))]
mod libktx;
mod package;
#[cfg(feature = "preview")]
mod preview;
mod query;
mod recipe;
#[cfg(test)]
mod recipe_tests;
mod revolve;
mod slots;
mod stone;
mod store;
mod texture;

use anyhow::{Result, anyhow, bail, ensure};
use describe::Example;
use leptoskit_3d::{Asset, ProceduralMaterial};
use serde_json::json;
use std::{env, fs, path::Path, process::ExitCode, thread};

// Worked recipes that `describe` prints. The recipe modules themselves name no asset.
const EXAMPLES: [Example; 2] = [
	Example {
		name: "beach_stone",
		recipe: include_str!("../recipes/beach_stone/recipe.json"),
	},
	Example {
		name: "house_wall",
		recipe: include_str!("../recipes/house_wall/recipe.json"),
	},
];
const PIGMENT_FILES: [&str; 2] = ["pigment_colour.rgb8", "pigment_normal.rgb8"];

const DEFAULT_SEED: u32 = 13;
const MAX_HELPER_SLOTS: usize = 7;
const MIN_MESH_THREAD_BUDGET: usize = 3;
const LEVELS: [(&str, usize, usize, usize); 2] = [
	("beach_stone.glb", 34, 23, 1550),
	("beach_stone_lod1.glb", 14, 8, 220),
];

fn write_meshes(dir: &Path) -> Result<()> {
	for (file, n, sections, _) in LEVELS {
		let mesh = kernel::rings(n, sections, stone::point)?;
		fs::write(dir.join(file), glb::encode(&mesh))?;
	}

	Ok(())
}

// Overlaps visibility init, GLB mesh generation, and stone pigment maps across idle cores.
fn export_parallel(dir: &Path, seed: u32, budget: usize) -> Result<texture::PreparedStoneMaps> {
	thread::scope(|scope| {
		let vis_job = scope.spawn(move || texture::write_visibility(dir));
		let spawn_meshes = budget >= MIN_MESH_THREAD_BUDGET;
		let mesh_job = spawn_meshes.then(|| scope.spawn(move || write_meshes(dir)));
		let reserved = if spawn_meshes { 2 } else { 1 };
		let maps_threads = budget.saturating_sub(reserved).max(1);

		let [colour, normal] = stone::maps_with_threads(seed, maps_threads);
		let prepared = texture::prepare_stone_maps(colour, normal);

		if let Some(job) = mesh_job {
			job.join().map_err(|_| anyhow!("mesh thread panicked"))??;
		} else {
			write_meshes(dir)?;
		}

		vis_job
			.join()
			.map_err(|_| anyhow!("visibility thread panicked"))??;

		Ok(prepared)
	})
}

// Stages beside the destination, checks both reloaded levels, then publishes atomically.
fn export(out: &Path, seed: u32) -> Result<()> {
	ensure!(!out.exists(), "choose a new output directory");
	let parent = out
		.parent()
		.filter(|p| !p.as_os_str().is_empty())
		.unwrap_or(Path::new("."));
	fs::create_dir_all(parent)?;

	let pool = slots::SlotPool::acquire_primary();
	let stage = tempfile::tempdir_in(parent)?;
	let dir = stage.path();

	let helpers = pool.acquire_helpers(MAX_HELPER_SLOTS);
	let budget = helpers.total_threads();

	if budget <= 1 {
		drop(helpers);
		let [colour, normal] = stone::maps_with_threads(seed, 1);
		texture::write_visibility(dir)?;
		write_meshes(dir)?;
		texture::write_stone_maps(dir, colour, normal, &pool)?;
	} else {
		let prepared = export_parallel(dir, seed, budget)?;
		drop(helpers);
		let encode_helpers = pool.acquire_helpers(MAX_HELPER_SLOTS);
		texture::write_prepared_stone_maps(dir, prepared, encode_helpers.total_threads())?;
	}

	let mut reloaded = Vec::with_capacity(LEVELS.len());

	for (file, _, _, limit) in LEVELS {
		reloaded.push(glb::reload(dir, file, limit)?);
	}

	drop(reloaded);
	let staged = stage.keep();

	if let Err(error) = fs::rename(&staged, out) {
		let _ = fs::remove_dir_all(&staged);

		return Err(error.into());
	}

	Ok(())
}

// The beach stone recipe reads its pigment as locked pixels. This writes them, so the
// port of the game's generator stays outside the recipe modules.
fn pigment(out: &Path, seed: u32) -> Result<()> {
	fs::create_dir_all(out)?;

	for (file, pixels) in PIGMENT_FILES.into_iter().zip(stone::maps(seed)) {
		let bytes = pixels.as_flattened();
		fs::write(out.join(file), bytes)?;
		println!(
			"{}",
			json!({
				"kind": "rgb8", "file": file, "sha256": evaluate::sha256(bytes),
				"width": stone::WIDTH, "height": stone::HEIGHT
			})
		);
	}

	Ok(())
}

// Keep picture loading separate because export and its checks must work
// on a CPU worker without a graphics device.
fn main() -> Result<ExitCode> {
	let args: Vec<_> = env::args().skip(1).collect();

	if let Some(status) = cli::run(&args, &EXAMPLES) {
		return Ok(status);
	}

	match args.as_slice() {
		[command] if command == "cube" => {
			let cube = Asset::box_mesh([1.; 3], ProceduralMaterial::default());
			let [min, max] = kernel::bounds(cube.pieces().flat_map(|p| p.triangles().flatten()));
			let max_json = serde_json::to_string(&max.to_array().map(f64::from))?;
			let min_json = serde_json::to_string(&min.to_array().map(f64::from))?;
			println!(r#"{{"max":{max_json},"min":{min_json}}}"#);

			Ok(())
		}

		[command, out] if command == "stone" => export(Path::new(out), DEFAULT_SEED),

		[command, out, seed] if command == "stone" => export(Path::new(out), seed.parse()?),

		#[cfg(feature = "preview")]
		[command, out] if command == "picture" => {
			let dir = Path::new(out);
			let (file, _, _, limit) = LEVELS[0];
			preview::render(dir, glb::reload(dir, file, limit)?)
		}

		#[cfg(not(feature = "preview"))]
		[command, _] if command == "picture" => {
			bail!("built without the `preview` feature")
		}

		[command, out] if command == "stone-inputs" => pigment(Path::new(out), DEFAULT_SEED),

		[command, out, seed] if command == "stone-inputs" => pigment(Path::new(out), seed.parse()?),

		_ => bail!(
			"usage: leptoskit_model_tool cube | stone NEW_DIR [SEED] | picture DIR | stone-inputs DIR \
			 [SEED] | describe | check RECIPE | run RECIPE --out FOLDER | query FOLDER QUESTION | bench \
			 PARENT EDITED"
		),
	}?;

	Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
	use super::*;
	use std::collections::BTreeSet;

	const LOD0_FACES: usize = 1496;
	const LOD1_FACES: usize = 196;
	const LOD0_MM: [f32; 3] = [82.16163, 30.90644, 61.1041];
	const LOD1_MM: [f32; 3] = [81.35027, 30.52537, 60.36049];
	const MM_PER_METRE: f32 = 1000.;
	const BOUND_EPS_MM: f32 = 0.0001;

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
			(LEVELS[0], LOD0_FACES, LOD0_MM),
			(LEVELS[1], LOD1_FACES, LOD1_MM),
		] {
			let mesh = kernel::rings(n, sections, stone::point)?;
			assert_eq!(mesh.points.len(), 2 + n * (sections - 1));
			assert_eq!(mesh.faces.len(), count);
			let [lower, upper] = kernel::bounds(mesh.points.iter().copied());
			assert!(((upper - lower) * MM_PER_METRE).abs_diff_eq(expected_mm.into(), BOUND_EPS_MM));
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
	#[ignore = "requires KTX-Software 4.4.2 on PATH"]
	fn identical_checked_files() -> Result<()> {
		let root = tempfile::tempdir()?;
		let first = root.path().join("a");
		let second = root.path().join("b");
		export(&first, DEFAULT_SEED)?;
		export(&second, DEFAULT_SEED)?;

		for file in LEVELS
			.map(|level| level.0)
			.into_iter()
			.chain(texture::MAPS.map(texture::Map::name))
		{
			ensure!(
				fs::read(first.join(file))? == fs::read(second.join(file))?,
				"different {file}"
			);
		}

		for map in texture::MAPS {
			let status = std::process::Command::new("ktx")
				.arg("validate")
				.arg(first.join(map.name()))
				.status()?;
			ensure!(status.success(), "ktx validate failed for {}", map.name());
		}

		Ok(())
	}
}
