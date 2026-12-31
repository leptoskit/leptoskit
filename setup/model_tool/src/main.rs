mod glb;
mod kernel;
mod preview;
mod stone;
mod texture;

use anyhow::{Result, bail, ensure};
use leptoskit_3d::{Asset, ProceduralMaterial};
use serde_json::json;
use std::{env, fs, path::Path};

const DEFAULT_SEED: u32 = 13;
const LEVELS: [(&str, usize, usize, usize); 2] = [
	("beach_stone.glb", 34, 23, 1550),
	("beach_stone_lod1.glb", 14, 8, 220),
];

// Stage beside the destination so publishing both levels and their shared
// textures takes a single rename on the same filesystem.
fn export(out: &Path, seed: u32) -> Result<()> {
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

// Keep picture loading separate because export and its checks must work
// on a CPU worker without a graphics device.
fn main() -> Result<()> {
	let args: Vec<_> = env::args().skip(1).collect();

	match args.as_slice() {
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

		_ => bail!("usage: leptoskit_model_tool cube | stone NEW_DIR [SEED] | picture DIR"),
	}
}

#[cfg(test)]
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
	#[ignore = "requires KTX-Software 4.4.2 on PATH"]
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
