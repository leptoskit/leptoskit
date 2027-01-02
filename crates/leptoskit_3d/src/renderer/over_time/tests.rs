use std::sync::Arc;

use glam::Quat;

use super::*;
use crate::Asset;
use crate::PartPose;
use crate::ProceduralMaterial;
use crate::gpu::MeshClass;
use crate::protocol::*;
use crate::renderer::RenderTarget;
use crate::renderer::Renderer;
use crate::renderer::fixture;
use crate::renderer::kept::tests::mud;
use crate::renderer::water::Water;
use crate::world::World;

/// The picture's width and height, and how many pixels a metre takes up in it
/// at a distance of one metre.
const SIZE: u32 = 64;
const FOCAL: f32 = 64.0;
/// How far the camera is from the origin.
const AWAY: f32 = 4.0;
const FAR: f32 = 60.0;
/// How far things move from one frame to the next.
const STEP: f32 = 0.05;
const MOVER: NodeId = NodeId(1);
/// The marks of what only the camera moves.
const STAYS: u32 = 0;

/// Points that are seen of the things that move.
const LACE: Vec3 = Vec3::new(0.3, 0.0, 0.0);
const PART: Vec3 = Vec3::new(-0.4, 0.3, 0.2);
const BODY: Vec3 = Vec3::new(0.0, 0.1, 0.2);
/// A point high up in front of the sky.
const SKY: Vec3 = Vec3::new(0.0, 1.8, 0.0);
/// Where a body stands, for its middle to be in the picture.
const STANDS: Transform = Transform::from_translation(0.0, -0.8, 0.0);
/// More shapes than a shader adds up.
const MANY: u16 = 5;

fn gpu() -> Option<Gpu> {
	match Gpu::headless() {
		Ok(gpu) => {
			let caps = gpu.capabilities();
			let can = caps.is_modern() && caps.supports_compute && caps.supports_hdr_rgba16f_render;
			can.then_some(gpu)
		}

		Err(error) if error.is_unavailable() => None,
		Err(error) => panic!("{error}"),
	}
}

/// Looks along -z from `AWAY` metres in front of the origin and `x` beside it.
fn view(x: f32) -> ViewParams {
	let angle = 2.0 * (SIZE as f32 / 2.0 / FOCAL).atan();

	ViewParams {
		view: Mat4::from_translation(Vec3::new(-x, 0.0, -AWAY)),
		projection: glam::camera::rh::proj::directx::perspective(angle, 1.0, 0.1, FAR),
		viewport: [0.0, 0.0, SIZE as f32, SIZE as f32],
	}
}

/// A pixel that shows `point` to a camera `x` beside the origin.
fn pixel(point: Vec3, x: f32) -> usize {
	let scale = FOCAL / (AWAY - point.z);
	let middle = SIZE as f32 / 2.0;
	let column = middle + (point.x - x) * scale;
	let row = middle - point.y * scale;
	row as usize * SIZE as usize + column as usize
}

fn stage(gpu: &Gpu, asset: Asset, place: Transform, shadow: f32) -> Renderer {
	let mut renderer = Renderer::new(gpu);
	let world = renderer.world_mut();
	let asset_id = AssetId(1);
	world.apply([
		Op::SetPostProcess(PostProcessConfig {
			hdr: true,
			anti_aliasing: AntiAliasing::OverTime,
			..PostProcessConfig::default()
		}),
		Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 0.0, 1.0])),
		Op::SetLight(Light {
			shadow,
			..Light::default()
		}),
		Op::LoadAsset {
			asset: asset_id,
			path: "mover.glb".to_owned(),
		},
		Op::Spawn {
			node: MOVER,
			asset: Some(asset_id),
			parent: None,
		},
		Op::SetTransform {
			node: MOVER,
			transform: place,
		},
	]);
	world.asset_loaded(asset_id, Ok(Arc::new(asset)));
	renderer
}

/// Draws one frame, and returns the motion of each pixel and its marks.
fn motions(renderer: &mut Renderer, water: Option<&mut Water>, x: f32) -> Vec<(Vec2, u32)> {
	use wgpu::TextureUsages as Usage;

	let texture = renderer.offscreen(SIZE, SIZE).unwrap();
	let color = texture.create_view(&wgpu::TextureViewDescriptor::default());
	let views = [view(x)];
	let target = RenderTarget {
		views: &views,
		..RenderTarget::new(&color, wgpu::TextureFormat::Rgba8Unorm, SIZE, SIZE)
	};
	renderer.advance(0.01);

	match water {
		Some(water) => renderer.render_with_water(&target, water),
		None => renderer.render(&target),
	}
	.unwrap();

	let device = renderer.gpu.device();
	let textures = renderer.over_time.as_ref().unwrap().textures.as_ref();
	let copy = scene_texture(
		device,
		[SIZE, SIZE],
		MOTION_FORMAT,
		Usage::COPY_SRC | Usage::RENDER_ATTACHMENT,
	);
	// The two halves of a pixel are four bytes, which is as many as RGBA has.
	let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
	wgpu::util::TextureBlitter::new(device, MOTION_FORMAT).copy(
		device,
		&mut encoder,
		&textures.unwrap().motion,
		&copy,
	);

	let stride = SIZE * 4;
	let buffer = device.create_buffer(&wgpu::BufferDescriptor {
		label: None,
		size: u64::from(stride * SIZE),
		usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
		mapped_at_creation: false,
	});
	encoder.copy_texture_to_buffer(
		copy.texture().as_image_copy(),
		wgpu::TexelCopyBufferInfo {
			buffer: &buffer,
			layout: wgpu::TexelCopyBufferLayout {
				offset: 0,
				bytes_per_row: Some(stride),
				rows_per_image: None,
			},
		},
		copy.texture().size(),
	);

	renderer.gpu.queue().submit([encoder.finish()]);
	buffer.map_async(wgpu::MapMode::Read, .., |mapped| mapped.unwrap());
	device.poll(wgpu::PollType::wait_indefinitely()).unwrap();

	let mapped = buffer.get_mapped_range(..).unwrap();
	mapped
		.as_chunks::<4>()
		.0
		.iter()
		.map(|&[a, b, c, d]| {
			let [x, y] = [[a, b], [c, d]].map(half::f16::from_le_bytes);
			let marks = u32::from(x.to_bits() & 1) | u32::from(y.to_bits() & 1) << 16;
			(Vec2::new(x.to_f32(), y.to_f32()), marks)
		})
		.collect()
}

#[track_caller]
fn assert_moved(moved: (Vec2, u32), pixels: f32, marks: u32, what: &str) {
	assert!(
		(moved.0 - Vec2::new(pixels, 0.0)).length() < 0.02 && moved.1 == marks,
		"{what}: {moved:?} is not {pixels} pixels, marked {marks:#x}"
	);
}

/// Something that can move, and how.
struct Mover {
	name: &'static str,
	asset: Asset,
	place: Transform,
	/// The strength of the soft shadow under it. With one, nothing of the scene is
	/// kept between frames.
	shadow: f32,
	/// Takes it to `x`.
	slide: fn(&mut World, &Transform, f32),
	/// A point of it that is seen, where it starts.
	point: Vec3,
	/// Whether it may have moved in every frame, for all that is known.
	posed: bool,
}

fn slide(world: &mut World, place: &Transform, x: f32) {
	let mut transform = *place;
	transform.translation[0] += x;
	world.apply([Op::SetTransform {
		node: MOVER,
		transform,
	}]);
}

/// Moves the first node below a model's root: a part, or the first of its joints.
fn pose(world: &mut World, _: &Transform, x: f32) {
	let part = PartPose {
		translation: Vec3::X * x,
		rotation: Quat::IDENTITY,
		scale: Vec3::ONE,
	};
	world.pose_model(MOVER, [(1, part)]);
}

/// Every way to move something, and all move it alike.
fn movers() -> Vec<Mover> {
	let loaded = |bytes: Vec<u8>| Asset::from_slice(&bytes).unwrap();
	let block = || Asset::box_mesh([1.0; 3], ProceduralMaterial::new());
	let kept = |name, asset, place, point| Mover {
		name,
		asset,
		place,
		shadow: 0.0,
		slide,
		point,
		posed: false,
	};
	let front = Vec3::Z * 0.5;
	let mirrored = Transform {
		scale: [-1.0, 1.0, 1.0],
		..Transform::IDENTITY
	};

	vec![
		kept("a block", block(), Transform::IDENTITY, front),
		kept("its mirror image", block(), mirrored, front),
		kept(
			"lace with two sides",
			loaded(fixture::masked_quads()),
			Transform::IDENTITY.with_yaw(std::f32::consts::PI),
			LACE,
		),
		Mover {
			shadow: 1.0,
			..kept(
				"a block that isn't kept",
				block(),
				Transform::IDENTITY,
				front,
			)
		},
		Mover {
			slide: pose,
			..kept(
				"a part of a model",
				loaded(fixture::multi_material_parts()),
				Transform::IDENTITY,
				PART,
			)
		},
		Mover {
			slide: pose,
			posed: true,
			..kept("a body on joints", loaded(fixture::rig()), STANDS, BODY)
		},
		Mover {
			slide: |world, _, x| assert!(world.shape_model(MOVER, [(0, x)])),
			posed: true,
			..kept(
				"a face of one shape",
				loaded(fixture::sliding_quad(1)),
				Transform::IDENTITY,
				Vec3::ZERO,
			)
		},
		Mover {
			slide: |world, _, x| {
				let share = x / f32::from(MANY);
				assert!(world.shape_model(MOVER, (0..MANY).map(|target| (target.into(), share))));
			},
			posed: true,
			..kept(
				"a face of many shapes",
				loaded(fixture::sliding_quad(MANY.into())),
				Transform::IDENTITY,
				Vec3::ZERO,
			)
		},
	]
}

/// While a thread compiles them, the mesh is in no picture. When it comes, the
/// frame has to be mixed as one in which something appears.
#[test]
fn a_mesh_has_no_motion_before_its_pipelines_are_done() {
	let Some(gpu) = gpu() else { return };
	let place = Transform::IDENTITY;
	let front = Vec3::Z * 0.5;
	let mut renderer = stage(&gpu, mud(), place, 0.0);
	// Nobody sees it in the first frame, which would wait for them.
	slide(renderer.world_mut(), &place, 2.0 * FAR);
	motions(&mut renderer, None, 0.0);

	let pipelines = gpu.shared().only_pipelines();
	let own = Variant::simplest(MeshClass::Ground);
	pipelines.pretend_started(own);
	let mut step = |index: f32| {
		slide(renderer.world_mut(), &place, index * STEP);
		let motions = motions(&mut renderer, None, 0.0);
		let there = motions[pixel(front + Vec3::X * index * STEP, 0.0)];
		(there, renderer.scratch.moved.is_sudden)
	};
	step(0.0);
	let (there, _) = step(1.0);
	assert_moved(there, 0.0, STAYS, "still to come");

	gpu.shared().compile_mesh(gpu.device(), &pipelines, own);
	let pixels = -FOCAL * STEP / (AWAY - front.z);
	let (there, is_sudden) = step(2.0);
	assert_moved(there, pixels, MOVES, "it comes");
	assert!(is_sudden);

	let (there, is_sudden) = step(3.0);
	assert_moved(there, pixels, MOVES, "it goes on");
	assert!(!is_sudden);
}

// Everything that can move goes two steps, one more along with the camera, and
// stops. Its motion has to be right in each of those frames.
#[test]
fn a_pixel_says_where_what_it_shows_was() {
	let Some(gpu) = gpu() else { return };

	for mover in movers() {
		let Mover {
			name, place, point, ..
		} = mover;
		let mut renderer = stage(&gpu, mover.asset, place, mover.shadow);

		let step = FOCAL * STEP / (AWAY - point.z);
		let sky = pixel(SKY, 0.0);
		// Goes to `to` steps from its start, or is left alone where it is.
		let mut place_now = 0.0;
		let mut check = |to: Option<f32>, x: f32, pixels, marks, what| {
			if let Some(to) = to {
				place_now = to * STEP;
				(mover.slide)(renderer.world_mut(), &place, place_now);
			}

			let motions = motions(&mut renderer, None, x * STEP);
			let there = motions[pixel(point + Vec3::X * place_now, x * STEP)];
			assert_moved(there, pixels, marks, &format!("{name}, {what}"));
			motions[sky]
		};
		check(Some(0.0), 0.0, 0.0, STAYS, "new");

		for to in [1.0, 2.0] {
			let sky = check(Some(to), 0.0, -step, MOVES, "on its way");
			assert_moved(sky, 0.0, STAYS, "the sky");
		}

		let sky = check(Some(3.0), 1.0, 0.0, MOVES, "with the camera");
		assert_moved(sky, STEP * FOCAL / FAR, STAYS, "the sky");

		let rests = if mover.posed { MOVES } else { RESTS };
		check(Some(3.0), 1.0, 0.0, rests, "as it stops");
		let rests = if mover.posed { MOVES } else { STAYS };
		check(Some(3.0), 1.0, 0.0, rests, "at rest");
		check(Some(3.0), 2.0, step, rests, "as the camera moves on");
		check(Some(4.0), 2.0, -step, MOVES, "on its way again");
		check(None, 2.0, 0.0, RESTS, "left alone");
		check(None, 2.0, 0.0, STAYS, "left alone for longer");
	}
}

/// Another model comes in while the first is on its way. The picture goes on as if
/// it had been there all along.
#[test]
fn a_model_that_takes_over_goes_on_from_where_the_other_was() {
	let Some(gpu) = gpu() else { return };

	for (mover, other) in movers().into_iter().zip(movers()) {
		let Mover {
			name, place, point, ..
		} = mover;
		let other = Arc::new(other.asset);
		let is_face = name.starts_with("a face");
		// Where nothing is kept, all that moves counts as sudden.
		let may_be_sudden = mover.shadow > 0.0;
		let mut renderer = stage(&gpu, mover.asset, place, mover.shadow);
		let pixels = -FOCAL * STEP / (AWAY - point.z);
		let mut step = |to: f32, swaps: bool| {
			let world = renderer.world_mut();

			if swaps {
				assert!(world.swap_model(MOVER, &other));
			}

			(mover.slide)(world, &place, to * STEP);
			let motions = motions(&mut renderer, None, 0.0);
			let there = motions[pixel(point + Vec3::X * to * STEP, 0.0)];
			(there, renderer.scratch.moved.is_sudden)
		};
		step(0.0, false);
		step(1.0, false);
		let (there, is_sudden) = step(2.0, true);
		// Nothing tells which shapes of the two are the same.
		let expected = if is_face { 0.0 } else { pixels };
		assert_moved(there, expected, MOVES, &format!("{name}, taken over"));
		assert!(!is_sudden || may_be_sudden, "{name}");

		let (there, is_sudden) = step(3.0, false);
		assert_moved(there, pixels, MOVES, &format!("{name}, after that"));
		assert!(!is_sudden || may_be_sudden, "{name}");
	}
}

#[test]
fn water_moves_as_its_surface_does() {
	const LEVEL: f32 = -0.8;
	const TILT: f32 = 0.2;
	const CAMERA: Vec3 = Vec3::new(-0.3, 1.6, 0.0);

	let seen = Mat4::from_rotation_x(TILT) * Mat4::from_translation(-CAMERA);
	let seen = view(0.0).projection * seen;
	let plane = Vec3::from_slice(&[0, 1, 3].map(|part| surface(Some(LEVEL), &seen)[part]));
	let depth = |x: f32, y: f32| plane.dot(Vec3::new(x, y, 1.0));

	for point in [[0.0, -6.0], [2.0, -9.0], [-3.0, -20.0]] {
		let clip = seen.project_point3(Vec3::new(point[0], LEVEL, point[1]));
		let there = depth(clip.x, clip.y);
		assert!((there - clip.z).abs() < 1.0e-5, "{there} {clip}");
	}

	assert!(depth(0.0, 0.9) > 1.0, "there is none above the horizon");
	let nowhere = surface(None, &seen);
	assert!([nowhere[0], nowhere[1]] == [0.0; 2] && nowhere[3] > 1.0);
}

#[test]
fn a_pixel_of_water_follows_its_surface_and_not_the_bed() {
	const LEVEL: f32 = -0.5;
	const BED: Transform = Transform::from_translation(0.0, -1.5, 0.0);
	const SIDE: f32 = 20.0;

	let Some(gpu) = gpu() else { return };
	let bed = Asset::plane(SIDE, SIDE, 1, ProceduralMaterial::new());
	let mut renderer = stage(&gpu, bed, BED, 0.0);
	let sky = renderer.offscreen(1, 1).unwrap();
	let mut water = Water::new(&sky.create_view(&wgpu::TextureViewDescriptor::default()));
	water.set_level(LEVEL);
	motions(&mut renderer, Some(&mut water), 0.0);
	let motions = motions(&mut renderer, Some(&mut water), STEP);

	for row in [40, 48, 60] {
		let below = (row as f32 + 0.5 - SIZE as f32 / 2.0) / FOCAL;
		let away = -LEVEL / below;
		let moved = motions[row * SIZE as usize + 32];
		assert_moved(
			moved,
			STEP * FOCAL / away,
			MOVES,
			&format!("water, in row {row}"),
		);
	}

	assert_moved(motions[32], STEP * FOCAL / FAR, STAYS, "the sky");
}

#[test]
fn a_camera_that_jumps_starts_over() {
	let from = view(0.0);
	let turned = |degrees: f32| ViewParams {
		view: Mat4::from_rotation_y(degrees.to_radians()) * from.view,
		..from
	};
	let zoomed = |by: f32| ViewParams {
		projection: Mat4::from_scale(Vec3::new(by, by, 1.0)) * from.projection,
		..from
	};

	assert!(!is_cut(&from, &from, 1.0));
	assert!(!is_cut(&from, &turned(19.0), 1.0) && is_cut(&from, &turned(21.0), 1.0));
	assert!(!is_cut(&from, &turned(-19.0), 1.0) && is_cut(&from, &turned(-21.0), 1.0));
	assert!(!is_cut(&from, &view(1.9), 1.0) && is_cut(&from, &view(2.1), 1.0));
	assert!(!is_cut(&from, &zoomed(1.2), 1.0) && is_cut(&from, &zoomed(1.3), 1.0));
	assert!(!is_cut(&from, &zoomed(1.0 / 1.2), 1.0) && is_cut(&from, &zoomed(1.0 / 1.3), 1.0));
}

#[test]
fn a_shift_moves_the_picture_right_and_down() {
	const SHIFT: Vec2 = Vec2::new(0.25, -0.5);

	let seen = view(0.0);
	let place = |view: ViewParams| {
		let clip = (view.projection * view.view).project_point3(PART);
		Vec2::new(clip.x, -clip.y) * SIZE as f32 / 2.0
	};
	let moved = place(shifted(&seen, SHIFT)) - place(seen);
	assert!((moved - SHIFT).length() < 1.0e-4, "{moved}");
}
