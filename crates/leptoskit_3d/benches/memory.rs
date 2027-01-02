//! How much memory a model's asset takes on the CPU: when it has been loaded, at
//! most while it loads, and once it has been drawn.
//!
//! It counts what the allocator gives out, so nothing is left out and nothing is
//! estimated. What the graphics driver keeps does not count: that is the GPU's
//! copy.
//!
//! ```sh
//! cargo bench -p leptoskit_3d --bench memory
//! ```

fn main() {
	#[cfg(not(target_arch = "wasm32"))]
	native::main();
}

#[cfg(not(target_arch = "wasm32"))]
#[path = "../tests/support/fixture.rs"]
mod fixture;

/// Counts every byte that is in use.
#[cfg(not(target_arch = "wasm32"))]
#[expect(unsafe_code, reason = "an allocator is unsafe to implement")]
mod counted {
	use std::alloc::GlobalAlloc;
	use std::alloc::Layout;
	use std::alloc::System;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	static IN_USE: AtomicUsize = AtomicUsize::new(0);
	static MOST: AtomicUsize = AtomicUsize::new(0);

	struct Counting;

	#[global_allocator]
	static ALLOCATOR: Counting = Counting;

	// SAFETY: Every call goes on to `System` with its arguments unchanged, and
	// counting allocates nothing.
	unsafe impl GlobalAlloc for Counting {
		unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
			let now = IN_USE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
			MOST.fetch_max(now, Ordering::Relaxed);
			// SAFETY: The caller keeps the contract, which is the same.
			unsafe { System.alloc(layout) }
		}

		unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
			IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
			// SAFETY: `System` gave this pointer, for this layout.
			unsafe { System.dealloc(pointer, layout) }
		}
	}

	/// The bytes in use.
	pub fn in_use() -> usize {
		IN_USE.load(Ordering::Relaxed)
	}

	/// What `work` returns, and the most bytes in use meanwhile, less those that
	/// were in use before.
	pub fn most<T>(work: impl FnOnce() -> T) -> (T, usize) {
		let before = in_use();
		MOST.store(before, Ordering::Relaxed);
		let out = work();
		(out, MOST.load(Ordering::Relaxed) - before)
	}
}

/// The browser has no files and cannot wait for its GPU.
#[cfg(not(target_arch = "wasm32"))]
mod native {
	use std::sync::Arc;

	use leptoskit_3d::*;

	use super::counted;
	use super::fixture;

	struct Model {
		name: &'static str,
		file: fn() -> Vec<u8>,
	}

	const MODELS: [Model; 6] = [
		Model {
			name: "face, 52 shapes",
			file: || fixture::face(52, false),
		},
		Model {
			name: "face, 64 shapes",
			file: || fixture::face(64, false),
		},
		Model {
			name: "face, 52 shapes, shuffled",
			file: || fixture::face(52, true),
		},
		Model {
			name: "bumps, 24 shapes of a third each",
			file: || fixture::bumpy_sphere(24, None),
		},
		Model {
			name: "character, 40 joints, 2 shapes",
			file: || fixture::character(40),
		},
		Model {
			name: "sphere, no shapes",
			file: || fixture::lit_sphere(200, None),
		},
	];

	fn megabytes(bytes: usize) -> f64 {
		bytes as f64 / 1_048_576.0
	}

	/// How much of `asset` is left after a renderer has drawn it: what goes with it.
	fn drawn(gpu: &Gpu, asset: Asset) -> usize {
		let asset = Arc::new(asset);
		let mut renderer = Renderer::new(gpu);
		let id = AssetId(1);
		renderer.world_mut().apply([
			Op::LoadAsset {
				asset: id,
				path: "model.glb".into(),
			},
			Op::Spawn {
				node: NodeId(1),
				asset: Some(id),
				parent: None,
			},
		]);
		renderer.world_mut().asset_loaded(id, Ok(asset.clone()));
		renderer.render_to_rgba(64, 64).unwrap();
		drop(renderer);
		let asset = Arc::into_inner(asset).expect("only the renderer had it too");
		let before = counted::in_use();
		drop(asset);
		before - counted::in_use()
	}

	pub fn main() {
		let gpu = Gpu::headless().unwrap();
		println!("MiB on the CPU      loaded   most while loading   reloadable, once drawn");

		for model in &MODELS {
			let file = (model.file)();
			let before = counted::in_use();
			let (asset, most) = counted::most(|| Asset::from_slice(&file).unwrap());
			let loaded = counted::in_use() - before;
			let (again, file_again) = ((model.file)(), file.len());
			let reloadable = Asset::reloadable(move || Asset::from_slice(&again)).unwrap();
			let drawn = drawn(&gpu, reloadable) - file_again;
			println!(
				"{:<34} {:8.3} {:8.3} {:8.3}  {} vertices",
				model.name,
				megabytes(loaded),
				megabytes(most),
				megabytes(drawn),
				asset.vertex_count(),
			);
			drop(asset);
		}
	}
}
