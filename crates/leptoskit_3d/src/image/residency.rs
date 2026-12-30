//! Run in a fresh process with `LEPTOSKIT_3D_MODEL` pointing to a model.
//! Repeat with `LEPTOSKIT_3D_RELOAD` set to compare physical footprints.

use std::mem::size_of_val;
use std::sync::Arc;

use xxhash_rust::xxh3::xxh3_128;

use crate::Asset;
use crate::AssetId;
use crate::Gpu;
use crate::NodeId;
use crate::Op;
use crate::Renderer;

fn scene(gpu: &Gpu, model: Arc<Asset>) -> Renderer {
	let mut renderer = Renderer::new(gpu);
	let asset = AssetId(1);
	renderer.world_mut().apply([
		Op::LoadAsset {
			asset,
			path: "model.glb".into(),
		},
		Op::Spawn {
			node: NodeId(1),
			asset: Some(asset),
			parent: None,
		},
	]);
	renderer.world_mut().asset_loaded(asset, Ok(model));
	renderer
}

#[test]
#[ignore = "set LEPTOSKIT_3D_MODEL to a model with textures"]
fn measure_image_residency() {
	let path = std::path::PathBuf::from(std::env::var_os("LEPTOSKIT_3D_MODEL").unwrap());
	let bytes = std::fs::read(&path).unwrap();
	let read = move |file: &str| {
		std::fs::read(path.parent().unwrap().join(file)).map_err(|e| format!("{file}: {e}"))
	};
	let model = if std::env::var_os("LEPTOSKIT_3D_RELOAD").is_some() {
		Asset::from_slice_with_reloadable_images(&bytes, read)
	} else {
		Asset::from_slice_with(&bytes, read)
	}
	.unwrap();
	drop(bytes);

	let model = Arc::new(model);
	let vertices = size_of_val(&model.vertices[..])
		+ size_of_val(&model.ink_vertices[..])
		+ size_of_val(&model.knockout_vertices[..])
		+ size_of_val(&model.skin_vertices[..])
		+ size_of_val(&model.skin_vertices_8[..]);
	println!(
		"images={} vertices={vertices} indices={} morphs={}",
		super::resident_bytes([model.clone()]),
		size_of_val(&model.indices[..]),
		size_of_val(&model.morph_deltas[..])
	);
	let weak: Vec<_> = model
		.all_images()
		.map(|image| Arc::downgrade(&image.resident().unwrap()))
		.collect();
	let gpu = Gpu::headless().unwrap();
	let mut renderer = scene(&gpu, model);
	let mut times = Vec::new();

	for frame in 1..=60 {
		let start = std::time::Instant::now();
		let pixels = renderer.render_to_rgba(128, 128).unwrap();
		times.push(start.elapsed());

		if frame == 1 || frame == 60 {
			println!(
				"frame={frame} picture={:x} {:?}",
				xxh3_128(&pixels),
				renderer.stats()
			);
			println!("{:?}", renderer.texture_stats());
		}
	}

	times[1..].sort_unstable();
	println!("median with readback: {:?}", times[30]);
	println!(
		"textures={} images with owners={}",
		gpu.uploaded_textures(),
		weak.iter().filter(|image| image.strong_count() > 0).count()
	);
	#[cfg(target_os = "macos")]
	{
		let pid = std::process::id().to_string();
		assert!(
			std::process::Command::new("/usr/bin/footprint")
				.args(["-f", "bytes", "--noCategories", &pid])
				.status()
				.unwrap()
				.success()
		);
		let heap = std::process::Command::new("/usr/bin/heap")
			.args(["-q", "-s", &pid])
			.output()
			.unwrap();
		assert!(heap.status.success());

		for line in String::from_utf8_lossy(&heap.stdout)
			.lines()
			.filter(|line| line.contains(" nodes ("))
		{
			println!("{line}");
		}
	}
}

/// One image used both for colour and for data. Its label isn't its path.
fn model() -> Vec<u8> {
	let mut builder = crate::renderer::fixture::Builder::default();
	let positions = builder.floats(&[-1., 0., 0., 1., 0., 0., 0., 2., 0.], 3, true);
	builder.glb(&format!(
		r#"
		"asset":{{"version":"2.0"}},
		"nodes":[{{"mesh":0}}],
		"meshes":[{{"primitives":[{{"attributes":{{"POSITION":{positions}}},"material":0}}]}}],
		"images":[{{"name":"wood","uri":"wood%20grain.ktx2"}}],
		"textures":[{{"source":0}}],
		"materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}},
			"metallicRoughnessTexture":{{"index":0}}}},"extensions":{{"KHR_materials_unlit":{{}}}}}}]"#
	))
}

fn wood() -> Vec<u8> {
	let brown = [192, 60, 30, 255];
	crate::Ktx2Image::encode(
		2,
		2,
		crate::Ktx2Format::Rgba8Unorm,
		&[&brown.repeat(4), &brown],
	)
}

#[test]
fn a_reload_names_a_missing_or_changed_picture() {
	for result in [Err("file missing".to_owned()), Ok(vec![1])] {
		let image = super::NamedImage::new(
			"wood".into(),
			&wood(),
			Some(("grain.ktx2".into(), Arc::new(move |_| result.clone()))),
		)
		.unwrap();
		image.release();
		let message = image.load().unwrap_err();
		assert!(message.contains("grain.ktx2"), "{message}");
		assert!(
			message.contains("missing") || message.contains("changed"),
			"{message}"
		);
	}
}

#[test]
fn a_model_keeps_its_embedded_pixels() {
	let file = crate::renderer::fixture::blended_textured_quad();
	let asset =
		Asset::from_slice_with_reloadable_images(&file, |_| panic!("no external file")).unwrap();
	assert_eq!(asset, Asset::from_slice(&file).unwrap());
	let image = &asset.images[0];
	image.release();
	assert!(image.resident().is_some());
}

#[test]
fn an_uploaded_picture_can_leave_memory_and_return_on_another_device() {
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	let gpu = match Gpu::headless() {
		Ok(gpu) => gpu,

		Err(error) if error.is_unavailable() => return eprintln!("skipping: {error}"),
		Err(error) => panic!("{error}"),
	};

	let reads = Arc::new(AtomicUsize::new(0));
	let load = || {
		let reads = reads.clone();
		Arc::new(
			Asset::from_slice_with_reloadable_images(&model(), move |path| {
				assert_eq!(path, "wood grain.ktx2");
				reads.fetch_add(1, Ordering::Relaxed);
				Ok(wood())
			})
			.unwrap(),
		)
	};
	let asset = load();
	let pixels = Arc::downgrade(&asset.images[0].resident().unwrap());
	let mut first = scene(&gpu, asset.clone());
	let draw = |renderer: &mut Renderer| renderer.render_to_rgba(32, 32).unwrap();
	let picture = draw(&mut first);

	assert!(
		picture
			.as_chunks::<4>()
			.0
			.iter()
			.any(|p| p[0] > p[1] && p[1] > p[2])
	);
	assert_eq!(pixels.strong_count(), 0);
	assert_eq!(first.texture_stats().image_bytes, 0);
	assert_eq!(first.texture_stats().texture_bytes, 2 * (16 + 4));
	assert_eq!(draw(&mut first), picture);
	assert_eq!(draw(&mut scene(&gpu, asset.clone())), picture);
	assert_eq!(reads.load(Ordering::Relaxed), 1);

	// Another model brings identical bytes after the first allocation died.
	let other = load();
	assert_eq!(asset, other);
	assert_eq!(draw(&mut scene(&gpu, other.clone())), picture);
	assert_eq!(gpu.uploaded_textures(), 2);
	assert!(other.images[0].resident().is_none());
	assert_eq!(asset, other);
	assert_eq!(reads.load(Ordering::Relaxed), 2);

	let world = first.into_world();
	gpu.device().destroy();
	let replacement = Gpu::headless().unwrap();
	let mut restored = Renderer::with_world(&replacement, world);
	assert_eq!(draw(&mut restored), picture);
	assert_eq!(restored.texture_stats().image_bytes, 0);
	assert_eq!(restored.stats().unreadable_textures, 0);
	assert_eq!(reads.load(Ordering::Relaxed), 3);

	check_shared_owners(&replacement, restored, &picture);
}

fn check_shared_owners(replacement: &Gpu, mut restored: Renderer, picture: &[u8]) {
	let draw = |renderer: &mut Renderer| renderer.render_to_rgba(32, 32).unwrap();
	let kept = || Arc::new(Asset::from_slice_with(&model(), |_| Ok(wood())).unwrap());
	let a = kept();
	let b = kept();
	let mut second = scene(replacement, a.clone());
	assert_eq!(draw(&mut second), picture);
	assert_eq!(draw(&mut scene(replacement, b.clone())), picture);
	assert_eq!(replacement.uploaded_textures(), 2);

	assert_eq!(restored.render_to_rgba(32, 32).unwrap(), picture);
	assert_eq!(restored.texture_stats().image_bytes, 24);
	drop((a, b, second));
	assert_eq!(draw(&mut restored), picture);
	assert_eq!(restored.texture_stats().image_bytes, 0);
}
