//! GPU rendering tests for Engine Milestone E4: surface marks, moving-part
//! attachment, growing cracks, wet prints, bare lattice with ragged lip,
//! grazing-angle fade, sanitization, and desktop/mobile tier caps.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]
#![recursion_limit = "256"]

use std::sync::Arc;
use std::sync::OnceLock;

use leptoskit_3d::glam::Mat4;
use leptoskit_3d::glam::Quat;
use leptoskit_3d::glam::Vec2;
use leptoskit_3d::glam::Vec3;
use leptoskit_3d::water::Water;
use leptoskit_3d::*;

fn gpu() -> Option<&'static Gpu> {
	static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
	GPU.get_or_init(|| match Gpu::headless() {
		Ok(gpu) => Some(gpu),
		Err(error) if error.is_unavailable() => {
			eprintln!("skipping: {error}");
			None
		}
		Err(error) => panic!("{error}"),
	})
	.as_ref()
}

/// How much each channel adds to the brightness seen (Rec. 709).
const LUMA: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);

/// A square of pixels: the first column and row, and the ones past the last.
#[derive(Clone, Copy)]
struct Area {
	columns: (u32, u32),
	rows: (u32, u32),
}

impl Area {
	const fn new(columns: (u32, u32), rows: (u32, u32)) -> Self {
		Self { columns, rows }
	}
}

struct Frame {
	pixels: Vec<u8>,
	width: u32,
}

impl Frame {
	fn at(&self, x: u32, y: u32) -> [u8; 4] {
		let i = ((y * self.width + x) * 4) as usize;
		[
			self.pixels[i],
			self.pixels[i + 1],
			self.pixels[i + 2],
			self.pixels[i + 3],
		]
	}

	fn luma_at(&self, x: u32, y: u32) -> f32 {
		let [red, green, blue, _] = self.at(x, y).map(f32::from);
		LUMA.dot(Vec3::new(red, green, blue))
	}

	fn diff_count(&self, other: &Self, threshold: u8) -> usize {
		let (pixels, _) = self.pixels.as_chunks::<4>();
		let (others, _) = other.pixels.as_chunks::<4>();
		pixels
			.iter()
			.zip(others)
			.filter(|(pixel, other)| {
				(0..3).any(|channel| pixel[channel].abs_diff(other[channel]) > threshold)
			})
			.count()
	}

	/// The brightness of every pixel in `area`, darkest first.
	fn lumas_in(&self, area: Area) -> Vec<f32> {
		let mut lumas: Vec<f32> = (area.rows.0..area.rows.1)
			.flat_map(|y| (area.columns.0..area.columns.1).map(move |x| (x, y)))
			.map(|(x, y)| self.luma_at(x, y))
			.collect();
		lumas.sort_by(f32::total_cmp);
		lumas
	}

	fn mean_luma_in(&self, area: Area) -> f32 {
		let lumas = self.lumas_in(area);
		lumas.iter().sum::<f32>() / lumas.len() as f32
	}

	fn peak_luma_in(&self, area: Area) -> f32 {
		self.lumas_in(area).last().copied().unwrap_or_default()
	}
}

/// The vertical field of view of most cameras here, in radians.
const FIELD_OF_VIEW: f32 = 0.75;
/// How far most cameras here stand from the middle of the wall.
const WALL_EYE: Vec3 = Vec3::new(0.0, 0.0, 2.4);

/// A camera at `eye` that looks at the middle of the world, for a square
/// picture, and its view and projection.
fn camera_at(eye: Vec3) -> (Op, Mat4, Mat4) {
	look_at_camera(eye, Vec3::ZERO, FIELD_OF_VIEW, 1.0)
}

fn matte(color: [f32; 3], roughness: f32) -> ProceduralMaterial {
	let [red, green, blue] = color;
	ProceduralMaterial::new()
		.base_color([red, green, blue, 1.0])
		.roughness(roughness)
}

/// Light that travels along `direction`, and casts no shadow.
fn light(direction: [f32; 3], intensity: f32, ambient: f32) -> Op {
	Op::SetLight(Light {
		direction,
		intensity,
		ambient,
		shadow: 0.0,
		..Light::default()
	})
}

fn backdrop(red: f32, green: f32, blue: f32) -> Op {
	Op::SetBackdrop(Backdrop::Color([red, green, blue, 1.0]))
}

/// High dynamic range, with each frame mixed into the ones before it.
fn over_time() -> Op {
	Op::SetPostProcess(PostProcessConfig {
		hdr: true,
		tonemap: ToneMapper::AcesFitted,
		anti_aliasing: AntiAliasing::OverTime,
		..PostProcessConfig::default()
	})
}

const SCENE_SIDE: u32 = 128;
/// The middle of [`wall_behind_glass`], where [`soot`] is.
const MARKED: (u32, u32) = (SCENE_SIDE / 2, SCENE_SIDE / 2);
/// A place on the wall that the soot leaves alone.
const UNMARKED: (u32, u32) = (12, 12);
const GLASS: u32 = 2;
const WALL_SIZE: [f32; 3] = [3.0, 3.0, 0.2];
const FRONT_OF_WALL: MarkAnchor = MarkAnchor::world(Vec3::new(0.0, 0.0, 0.1), Vec3::Z, Vec3::X);
/// A mark that covers most of what [`WALL_EYE`] sees of the wall.
const WIDE_MARK: Vec3 = Vec3::new(0.75, 0.75, 0.15);
const SEED: u32 = 77;
const DEPTH: f32 = 0.95;

fn look_at_camera(eye: Vec3, target: Vec3, fov_y: f32, aspect: f32) -> (Op, Mat4, Mat4) {
	let view = glam::camera::rh::view::look_at_mat4(eye, target, Vec3::Y);
	let proj = glam::camera::rh::proj::directx::perspective(fov_y, aspect, 0.1, 80.0);
	let op = Op::SetCameraMatrices {
		view: view.to_cols_array(),
		projection: proj.to_cols_array(),
	};
	(op, view, proj)
}

/// Where `world` is in a square picture.
fn project_to_pixel(vp: Mat4, world: Vec3, side: u32) -> (f32, f32) {
	let clip = vp * world.extend(1.0);
	let ndc = clip.truncate() / clip.w;
	let px = (ndc.x * 0.5 + 0.5) * side as f32;
	let py = (0.5 - ndc.y * 0.5) * side as f32;
	(px, py)
}

fn spawn_asset(renderer: &mut Renderer, asset_id: u32, node_id: u32, asset: Asset) {
	let world = renderer.world_mut();
	world.apply([
		Op::LoadAsset {
			asset: AssetId(asset_id),
			path: format!("proc/{asset_id}.glb"),
		},
		Op::Spawn {
			node: NodeId(node_id),
			asset: Some(AssetId(asset_id)),
			parent: None,
		},
	]);
	world.take_loads();
	world.asset_loaded(AssetId(asset_id), Ok(Arc::new(asset)));
	world.take_events();
}

/// Draws a square picture.
fn render_frame(renderer: &mut Renderer, side: u32) -> Frame {
	renderer.advance(0.0);
	let pixels = renderer.render_to_rgba(side, side).unwrap();
	Frame {
		pixels,
		width: side,
	}
}

#[test]
fn zero_marks_parity_is_bit_identical() {
	let Some(gpu) = gpu() else { return };

	for hdr_taa in [false, true] {
		let mut renderer = wall_behind_glass(gpu, hdr_taa.then(over_time));
		let crack = |growth| {
			SurfaceMark::new(
				FRONT_OF_WALL,
				MarkKind::crack(growth, SEED, DEPTH),
				WIDE_MARK,
			)
		};

		let baseline = render_frame(&mut renderer, SCENE_SIDE);
		assert_eq!(renderer.active_surface_marks(), 0);

		// Add a mark and remove it; output must be bit-for-bit identical to baseline.
		let handle = renderer.world_mut().add_surface_mark(crack(0.8));
		let _with_mark = render_frame(&mut renderer, SCENE_SIDE);
		assert_eq!(renderer.active_surface_marks(), 1);

		assert!(renderer.world_mut().remove_surface_mark(handle));
		let after_remove = render_frame(&mut renderer, SCENE_SIDE);
		assert_eq!(renderer.active_surface_marks(), 0);
		assert_eq!(
			baseline.pixels, after_remove.pixels,
			"0-mark output must match baseline bit-for-bit (hdr_taa={hdr_taa})"
		);

		// A growth=0.0 crack must also fast-path skip with 0 pixel diff.
		renderer.world_mut().add_surface_mark(crack(0.0));
		let zero_growth = render_frame(&mut renderer, SCENE_SIDE);
		assert_eq!(renderer.active_surface_marks(), 0);
		assert_eq!(
			baseline.pixels, zero_growth.pixels,
			"growth=0.0 must match baseline bit-for-bit (hdr_taa={hdr_taa})"
		);
	}
}

/// Where a crack's dark fissure lies on the face that carries it.
#[derive(Clone, Copy)]
struct CrackOnFace {
	/// Samples of the face inside the fissure.
	covered: usize,
	/// Mean of those samples, in metres from the anchor.
	centre: Vec2,
	/// Their standard deviation along each axis, in metres.
	spread: Vec2,
}

/// Half the side of the square of the face that is sampled.
const FACE_REACH_M: f32 = 0.36;
/// Samples along each side of that square, about one to a pixel.
const FACE_SAMPLES: u32 = 240;
/// Less than one pixel of the face, which is at least 3 mm across.
const MAX_DRIFT_M: f32 = 0.003;
const MAX_STRETCH: f32 = 0.02;
/// A crack's branches are not alike, so its middle is only near its anchor.
const MAX_OFF_CENTRE_M: f32 = 0.05;

/// Samples the face on a grid, and measures the part that lost over half its light.
fn crack_on_face(
	base: &Frame,
	marked: &Frame,
	to_pixel: impl Fn(f32, f32) -> (f32, f32),
) -> CrackOnFace {
	let step = 2.0 * FACE_REACH_M / FACE_SAMPLES as f32;
	let along = |index: u32| (index as f32 + 0.5) * step - FACE_REACH_M;
	let fissure: Vec<Vec2> = (0..FACE_SAMPLES)
		.flat_map(|row| (0..FACE_SAMPLES).map(move |col| (col, row)))
		.map(|(col, row)| Vec2::new(along(col), along(row)))
		.filter(|point| {
			let (x, y) = to_pixel(point.x, point.y);
			let (x, y) = (x as u32, y as u32);
			marked.luma_at(x, y) < base.luma_at(x, y) * 0.5
		})
		.collect();
	let count = fissure.len().max(1) as f32;
	let centre = fissure.iter().copied().sum::<Vec2>() / count;
	let variance = fissure
		.iter()
		.map(|point| (point - centre) * (point - centre))
		.sum::<Vec2>()
		/ count;
	CrackOnFace {
		covered: fissure.len(),
		centre,
		spread: Vec2::new(variance.x.sqrt(), variance.y.sqrt()),
	}
}

#[test]
fn moving_part_lock_tracks_rotation_and_translation_with_zero_drift() {
	let Some(gpu) = gpu() else { return };
	let side = 1024;
	let mut renderer = Renderer::new(gpu);
	let plaster = matte([0.78, 0.75, 0.70], 0.88);
	spawn_asset(
		&mut renderer,
		1,
		10,
		Asset::box_mesh([1.6, 1.6, 1.6], plaster),
	);

	// Camera at 55° azimuth keeps the box's local +Z face clearly visible across
	// Y rotations of 0°, 45°, and 110° (dot(N, V) >= 0.57 in all three poses!).
	let az = 55.0_f32.to_radians();
	let eye = Vec3::new(az.sin() * 3.8, 0.35, az.cos() * 3.8);
	let (cam, view, proj) = camera_at(eye);
	let vp = proj * view;

	renderer.world_mut().apply([
		cam,
		backdrop(0.12, 0.15, 0.20),
		light([-0.45, -0.45, -0.75], 2.2, 0.45),
	]);

	let local_anchor = Vec3::new(0.12, 0.08, 0.8);
	let mark = SurfaceMark::new(
		MarkAnchor::model(NodeId(10), local_anchor, Vec3::Z, Vec3::X),
		MarkKind::crack(0.95, 42, 0.95),
		Vec3::new(0.36, 0.36, 0.16),
	);

	let poses = [
		(0.0_f32, Vec3::new(0.0, 0.0, 0.0), Vec3::ONE),
		(45.0_f32, Vec3::new(0.22, 0.16, -0.10), Vec3::splat(1.05)),
		(110.0_f32, Vec3::new(-0.18, -0.12, 0.14), Vec3::splat(0.92)),
	];

	let mut first_pose: Option<CrackOnFace> = None;

	for (deg, translation, scale) in poses {
		let rot = Quat::from_rotation_y(deg.to_radians());
		let transform = Transform {
			translation: translation.to_array(),
			rotation: rot.to_array(),
			scale: scale.to_array(),
		};

		renderer.world_mut().clear_surface_marks();
		renderer.world_mut().apply([Op::SetTransform {
			node: NodeId(10),
			transform,
		}]);
		let base = render_frame(&mut renderer, side);

		renderer.world_mut().add_surface_mark(mark);
		let marked = render_frame(&mut renderer, side);
		assert_eq!(renderer.active_surface_marks(), 1);

		let model_mat = Mat4::from_scale_rotation_translation(scale, rot, translation);

		// The crack must sit on the same points of the face in every pose, so
		// compare it in the face's own coordinates rather than on screen.
		let crack = crack_on_face(&base, &marked, |u, v| {
			let local = local_anchor + Vec3::new(u, v, 0.0);
			project_to_pixel(vp, model_mat.transform_point3(local), side)
		});
		assert!(
			crack.covered >= 80,
			"pose {deg}° rendered too little crack: {} samples",
			crack.covered
		);

		let first = first_pose.get_or_insert(crack);
		let drift = (crack.centre - first.centre).length();
		let stretch = crack.spread / first.spread;
		eprintln!(
			"pose {deg}°: {} samples, drift {:.2} mm, stretch {stretch:.3}",
			crack.covered,
			drift * 1_000.0
		);
		assert!(
			drift < MAX_DRIFT_M,
			"pose {deg}° crack drifted {drift:.4} m across the face"
		);
		assert!(
			(stretch - Vec2::ONE).abs().max_element() < MAX_STRETCH,
			"pose {deg}° crack stretched by {stretch}"
		);

		assert!(
			crack.centre.length() < MAX_OFF_CENTRE_M,
			"pose {deg}° crack is not around its anchor: {}",
			crack.centre
		);
	}
}

/// How far along the growth tests look. The first is no mark at all.
const GROWTHS: [f32; 4] = [0.0, 0.3, 0.7, 1.0];
const GROWTH_SIDE: u32 = 256;
/// A change in a channel that is not rounding.
const VISIBLE: u8 = 6;

/// A wall marked with each stage of `kind`: how many pixels each changes, and
/// the last one under light that rakes across it from the left, then the right.
fn growth_of(gpu: &Gpu, kind: impl Fn(f32) -> MarkKind) -> ([usize; 4], [Frame; 2]) {
	const RAKING: f32 = 0.82;

	let travels = |along: f32| light([along, -0.18, -0.54], 2.6, 0.22);
	let mut renderer = Renderer::new(gpu);
	let wall = matte([0.74, 0.70, 0.64], 0.90);
	spawn_asset(&mut renderer, 1, 1, Asset::box_mesh(WALL_SIZE, wall));
	let (camera, _, _) = camera_at(WALL_EYE);
	renderer
		.world_mut()
		.apply([camera, backdrop(0.1, 0.1, 0.12), travels(RAKING)]);

	let bare = render_frame(&mut renderer, GROWTH_SIDE);
	let mut draw = |growth| {
		let mark = SurfaceMark::new(FRONT_OF_WALL, kind(growth), WIDE_MARK);
		renderer.world_mut().set_surface_marks(&[mark]);
		render_frame(&mut renderer, GROWTH_SIDE)
	};
	let areas = GROWTHS.map(|growth| draw(growth).diff_count(&bare, VISIBLE));

	let lit_from_left = draw(1.0);
	renderer.world_mut().apply([travels(-RAKING)]);
	let lit_from_right = render_frame(&mut renderer, GROWTH_SIDE);

	(areas, [lit_from_left, lit_from_right])
}

#[test]
fn a_crack_grows_from_nothing() {
	const LEAST_VISIBLE: usize = 80;

	let Some(gpu) = gpu() else { return };
	let (areas, _) = growth_of(gpu, |growth| MarkKind::crack(growth, SEED, DEPTH));

	assert_eq!(areas[0], 0, "no growth must leave the wall unchanged");
	assert!(areas[1] > LEAST_VISIBLE, "{areas:?}");
	assert!(areas.is_sorted_by(|less, more| less < more), "{areas:?}");
}

#[test]
fn bare_lattice_grows_from_nothing_behind_a_lit_lip() {
	const LEAST_VISIBLE: usize = 200;
	const INSIDE: Area = Area::new((96, 160), (96, 160));
	const LEFT_LIP: Area = Area::new((40, 86), (108, 148));
	const RIGHT_LIP: Area = Area::new((170, 216), (108, 148));
	const TENTHS: usize = 10;
	const SLAT_CONTRAST: f32 = 35.0;
	/// Over an area that is part flat wall, which both lights fall on alike.
	const LIP_CONTRAST: f32 = 2.0;

	let Some(gpu) = gpu() else { return };
	let (areas, [lattice, lit_from_right]) =
		growth_of(gpu, |growth| MarkKind::bare_lattice(growth, SEED));

	assert_eq!(areas[0], 0, "no growth must leave the wall unchanged");
	assert!(areas[1] > LEAST_VISIBLE, "{areas:?}");
	assert!(areas.is_sorted_by(|less, more| less < more), "{areas:?}");

	// Slats stand out from the hollow behind them.
	let inside = lattice.lumas_in(INSIDE);
	let tenth = inside.len() / TENTHS;
	let (hollow, slat) = (inside[tenth], inside[inside.len() - tenth]);
	assert!(
		slat - hollow > SLAT_CONTRAST,
		"slats at {slat:.1} over a hollow at {hollow:.1}"
	);

	// The torn edge slopes into the opening, so each side is brighter when the
	// light comes from across it.
	let gain = |lip: Area| lattice.mean_luma_in(lip) - lit_from_right.mean_luma_in(lip);
	let (left, right) = (gain(LEFT_LIP), gain(RIGHT_LIP));
	assert!(
		right > LIP_CONTRAST && left < -LIP_CONTRAST,
		"light from the left brightens the left lip by {left:.1} and the right by {right:.1}"
	);
}

#[test]
fn wet_print_darkens_albedo_and_glints_under_low_grazing_sun() {
	let Some(gpu) = gpu() else { return };
	let side = 192;
	let mut renderer = Renderer::new(gpu);
	let dry_earth = matte([0.48, 0.40, 0.30], 0.92);
	spawn_asset(&mut renderer, 1, 1, Asset::plane(10.0, 10.0, 4, dry_earth));

	let print = SurfaceMark::new(
		MarkAnchor::world(Vec3::ZERO, Vec3::Y, Vec3::X),
		MarkKind::WetPrint {
			wetness: 0.95,
			depth: 0.75,
		},
		Vec3::new(0.45, 0.45, 0.15),
	);

	// Part A: steep diffuse view (away from sun specular angle) -> wet print darkens albedo.
	let (cam_diffuse, _, _) = look_at_camera(Vec3::new(0.0, 2.3, 0.9), Vec3::ZERO, 0.7, 1.0);
	renderer.world_mut().apply([
		cam_diffuse,
		backdrop(0.2, 0.25, 0.35),
		light([0.3, -0.9, -0.3], 2.2, 0.35),
	]);
	renderer.world_mut().clear_surface_marks();
	let dry_diffuse = render_frame(&mut renderer, side);
	renderer.world_mut().add_surface_mark(print);
	let wet_diffuse = render_frame(&mut renderer, side);

	let middle = Area::new((84, 108), (84, 108));
	let dry_center = dry_diffuse.mean_luma_in(middle);
	let wet_center = wet_diffuse.mean_luma_in(middle);
	assert!(
		wet_center < dry_center - 15.0,
		"WetPrint must darken albedo inside print (dry={dry_center:.1}, wet={wet_center:.1})"
	);

	// Part B: low grazing sun opposite camera -> water pooled in print glints sharply!
	let (cam_grazing, _, _) = look_at_camera(Vec3::new(0.0, 0.65, 2.2), Vec3::ZERO, 0.7, 1.0);
	renderer
		.world_mut()
		.apply([cam_grazing, light([0.0, -0.28, 0.96], 4.0, 0.18)]);
	renderer.world_mut().clear_surface_marks();
	let dry_grazing = render_frame(&mut renderer, side);
	renderer.world_mut().add_surface_mark(print);
	let wet_grazing = render_frame(&mut renderer, side);

	let glint = Area::new((80, 112), (84, 112));
	let dry_glint = dry_grazing.mean_luma_in(glint);
	let wet_peak = wet_grazing.peak_luma_in(glint);
	let wet_mean = wet_grazing.mean_luma_in(glint);
	assert!(
		wet_peak > dry_glint + 35.0 && wet_mean > dry_glint + 10.0,
		"WetPrint must glint brightly under low grazing sun (dry={dry_glint:.1}, wet_mean={wet_mean:.1}, wet_peak={wet_peak:.1})"
	);
}

#[test]
fn angle_fade_prevents_smearing_across_orthogonal_corner() {
	let Some(gpu) = gpu() else { return };
	let side = 256;
	let mut renderer = Renderer::new(gpu);
	let stone = matte([0.65, 0.65, 0.65], 0.85);
	spawn_asset(&mut renderer, 1, 1, Asset::box_mesh([2.0, 2.0, 2.0], stone));

	// 45° view shows both the +Z front face (left half) and +X side face (right half).
	let (cam, view, proj) = camera_at(Vec3::new(3.0, 0.3, 3.0));
	let vp = proj * view;
	renderer.world_mut().apply([
		cam,
		backdrop(0.1, 0.1, 0.1),
		light([-0.5, -0.5, -0.7], 2.0, 0.4),
	]);

	let base = render_frame(&mut renderer, side);

	// Giant red Tint anchored on the +Z face right next to the +X corner so its
	// projection box penetrates deeply across the orthogonal +X side wall.
	renderer.world_mut().add_surface_mark(
		SurfaceMark::new(
			MarkAnchor::world(Vec3::new(0.85, 0.0, 1.0), Vec3::Z, Vec3::X),
			MarkKind::tint([0.95, 0.05, 0.05], 0.6),
			Vec3::new(1.1, 0.7, 1.1),
		)
		.with_angle_fade(0.35),
	);
	let marked = render_frame(&mut renderer, side);

	// Sample on the +Z face (inside OBB, normal aligns with +Z): must be strongly painted red.
	let (fx, fy) = project_to_pixel(vp, Vec3::new(0.65, 0.0, 1.0), side);
	let front_base = base.at(fx.round() as u32, fy.round() as u32);
	let front_marked = marked.at(fx.round() as u32, fy.round() as u32);
	assert!(
		front_marked[0] > front_marked[1] + 40 && front_marked[1] + 30 < front_base[1],
		"+Z face should be painted red (base={front_base:?}, marked={front_marked:?})"
	);

	// Sample on the perpendicular +X side face INSIDE the OBB (`z = 0.65`, `x = 1.0`):
	// angle_fade must prevent any smearing across the 90° corner!
	let (sx, sy) = project_to_pixel(vp, Vec3::new(1.0, 0.0, 0.65), side);
	let side_base = base.at(sx.round() as u32, sy.round() as u32);
	let side_marked = marked.at(sx.round() as u32, sy.round() as u32);
	assert!(
		side_base[0].abs_diff(side_marked[0]) <= 2
			&& side_base[1].abs_diff(side_marked[1]) <= 2
			&& side_base[2].abs_diff(side_marked[2]) <= 2,
		"orthogonal +X face must receive zero smearing (base={side_base:?}, marked={side_marked:?})"
	);
}

#[test]
fn sanitization_despawn_and_mobile_desktop_tier_caps_work_cleanly() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = Renderer::new(gpu);
	let floor = matte([0.5, 0.5, 0.5], 0.8);
	spawn_asset(
		&mut renderer,
		1,
		1,
		Asset::plane(20.0, 20.0, 4, floor.clone()),
	);
	spawn_asset(&mut renderer, 2, 2, Asset::box_mesh([1.0, 1.0, 1.0], floor));

	let (cam, _, _) = look_at_camera(Vec3::new(0.0, 10.0, 12.0), Vec3::ZERO, 0.85, 1.0);
	renderer.world_mut().apply([cam, backdrop(0.15, 0.2, 0.28)]);

	// Despawned model + NaN/Inf/zero-extent marks must all be skipped without panicking.
	let bad_marks = [
		SurfaceMark::new(
			MarkAnchor::model(NodeId(2), Vec3::ZERO, Vec3::Y, Vec3::X),
			MarkKind::crack(0.8, 1, 0.8),
			Vec3::splat(0.4),
		),
		SurfaceMark::new(
			MarkAnchor::model(NodeId(9999), Vec3::ZERO, Vec3::Y, Vec3::X),
			MarkKind::wet_print(0.9),
			Vec3::splat(0.4),
		),
		SurfaceMark::new(
			MarkAnchor::world(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::Y, Vec3::X),
			MarkKind::wet_print(0.9),
			Vec3::splat(0.4),
		),
		SurfaceMark::new(
			MarkAnchor::world(Vec3::ZERO, Vec3::Y, Vec3::X),
			MarkKind::tint([f32::INFINITY, 0.0, 0.0], 0.5),
			Vec3::splat(0.4),
		),
		SurfaceMark::new(
			MarkAnchor::world(Vec3::ZERO, Vec3::Y, Vec3::X),
			MarkKind::wet_print(0.8),
			Vec3::new(0.0, 0.4, 0.4),
		),
	];
	renderer.world_mut().apply([Op::Remove { node: NodeId(2) }]);
	renderer.world_mut().set_surface_marks(&bad_marks);
	let _ = render_frame(&mut renderer, SCENE_SIDE);
	assert_eq!(renderer.active_surface_marks(), 0);

	// 160 valid visible marks across the plane: verify mobile (32) and desktop (128) caps.
	let mut many = Vec::with_capacity(160);

	for i in 0..160_u32 {
		let gx = (i % 16) as f32 - 7.5;
		let gz = (i / 16) as f32 - 4.5;
		many.push(SurfaceMark::new(
			MarkAnchor::world(Vec3::new(gx * 0.7, 0.0, gz * 0.7), Vec3::Y, Vec3::X),
			MarkKind::wet_print(0.8),
			Vec3::new(0.25, 0.25, 0.12),
		));
	}

	renderer.world_mut().set_surface_marks(&many);

	renderer.set_surface_mark_budget(SurfaceMarkBudget::mobile());
	let _ = render_frame(&mut renderer, SCENE_SIDE);
	assert_eq!(
		renderer.active_surface_marks(),
		MAX_SURFACE_MARKS_MOBILE as u32
	);

	renderer.set_surface_mark_budget(SurfaceMarkBudget::desktop());
	let _ = render_frame(&mut renderer, SCENE_SIDE);
	assert_eq!(
		renderer.active_surface_marks(),
		MAX_SURFACE_MARKS_DESKTOP as u32
	);
}

#[test]
fn hdr_taa_pipeline_renders_marks_and_reports_render_graph_pass() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = wall_behind_glass(gpu, Some(over_time()));
	let base = render_frame(&mut renderer, SCENE_SIDE);
	assert!(
		!renderer
			.last_frame_profile()
			.pass_names
			.iter()
			.any(|name| name == "surface_marks")
	);

	renderer.world_mut().add_surface_mark(SurfaceMark::new(
		FRONT_OF_WALL,
		MarkKind::bare_lattice(1.0, SEED),
		WIDE_MARK,
	));
	let marked = render_frame(&mut renderer, SCENE_SIDE);
	assert!(
		renderer
			.last_frame_profile()
			.pass_names
			.iter()
			.any(|name| name == "surface_marks")
	);
	assert!(
		marked.diff_count(&base, 12) > 400,
		"HDR+TAA scene should visibly render BareLattice mark"
	);
}

/// A device held to WebGL2's limits, which draws marks as flat quads.
fn webgl2_like(gpu: &Gpu) -> Gpu {
	let (device, queue) =
		pollster::block_on(gpu.adapter().request_device(&wgpu::DeviceDescriptor {
			required_limits:
				wgpu::Limits::downlevel_webgl2_defaults().using_resolution(gpu.adapter().limits()),
			..wgpu::DeviceDescriptor::default()
		}))
		.expect("every adapter meets WebGL2's limits");
	let limited = Gpu::from_parts(
		gpu.wgpu_instance().clone(),
		gpu.adapter().clone(),
		device,
		queue,
	);
	assert!(!limited.capabilities().is_modern());
	limited
}

/// A pale wall that faces the camera, and a pane of blue glass before it that
/// is hidden at first.
fn wall_behind_glass(gpu: &Gpu, setup: Option<Op>) -> Renderer {
	let mut renderer = Renderer::new(gpu);
	let wall = matte([0.7, 0.68, 0.64], 0.85);
	let glass = ProceduralMaterial::new()
		.base_color([0.05, 0.1, 0.9, 0.5])
		.alpha_blend();
	spawn_asset(&mut renderer, 1, 1, Asset::box_mesh(WALL_SIZE, wall));
	spawn_asset(
		&mut renderer,
		2,
		GLASS,
		Asset::box_mesh([3.0, 3.0, 0.02], glass),
	);
	let (camera, _, _) = camera_at(WALL_EYE);
	renderer.world_mut().apply([
		camera,
		backdrop(0.1, 0.1, 0.12),
		Op::SetLight(Light {
			direction: [0.3, -0.3, -0.9],
			shadow: 0.0,
			..Light::default()
		}),
		Op::SetTransform {
			node: NodeId(GLASS),
			transform: Transform::from_translation(0.0, 0.0, 0.5),
		},
		Op::SetVisible {
			node: NodeId(GLASS),
			visible: false,
		},
	]);
	renderer.world_mut().apply(setup);
	renderer
}

fn soot() -> SurfaceMark {
	SurfaceMark::new(
		FRONT_OF_WALL,
		MarkKind::tint([0.02, 0.02, 0.02], 0.9),
		Vec3::new(0.4, 0.4, 0.15),
	)
}

/// What is drawn after marks, and in which pipeline, must neither lose the
/// marks nor be lost to them.
#[test]
fn marks_sit_between_the_surface_and_the_glass_before_it() {
	let Some(gpu) = gpu() else { return };
	let limited = webgl2_like(gpu);
	// A print with a paper edge gives the depth texture a stencil.
	let print = Op::SetStyle(Style {
		shading: Shading::Print(Print {
			knockout_width: 20.0,
			..Print::default()
		}),
		ink: None,
	});
	let cases = [
		("modern", gpu, None),
		("modern over time", gpu, Some(over_time())),
		("modern print", gpu, Some(print.clone())),
		("compat", &limited, None),
		("compat print", &limited, Some(print)),
	];

	for (name, gpu, setup) in cases {
		let mut renderer = wall_behind_glass(gpu, setup);
		let mut draw = |has_mark: bool, has_glass: bool| {
			let world = renderer.world_mut();
			world.clear_surface_marks();
			world.apply([Op::SetVisible {
				node: NodeId(GLASS),
				visible: has_glass,
			}]);

			if has_mark {
				world.add_surface_mark(soot());
			}

			let frame = render_frame(&mut renderer, SCENE_SIDE);
			assert_eq!(
				renderer.active_surface_marks(),
				u32::from(has_mark),
				"{name}"
			);
			frame
		};
		let bare = draw(false, false);
		let marked = draw(true, false);
		let glazed = draw(false, true);
		let marked_glazed = draw(true, true);

		let luma = |frame: &Frame, (x, y): (u32, u32)| frame.luma_at(x, y);
		let blue = |frame: &Frame| {
			let [red, _, blue, _] = frame.at(MARKED.0, MARKED.1);
			i32::from(blue) - i32::from(red)
		};
		assert!(
			luma(&marked, MARKED) < luma(&bare, MARKED) * 0.5,
			"{name}: the mark is missing"
		);
		assert!(
			luma(&marked_glazed, MARKED) < luma(&glazed, MARKED) - 10.0,
			"{name}: the mark is missing behind the glass"
		);
		assert!(
			blue(&marked_glazed) > blue(&marked) + 20,
			"{name}: the glass is missing before the mark"
		);

		for (with, without) in [(&marked, &bare), (&marked_glazed, &glazed)] {
			assert_eq!(
				with.at(UNMARKED.0, UNMARKED.1),
				without.at(UNMARKED.0, UNMARKED.1),
				"{name}: the mark changed the wall beside it"
			);
		}
	}
}

#[test]
fn each_half_of_a_split_screen_shows_the_mark() {
	let Some(gpu) = gpu() else { return };
	let limited = webgl2_like(gpu);
	let (_, view, projection) = camera_at(WALL_EYE);
	let side = SCENE_SIDE as f32;
	let views = [0.0, side].map(|x| ViewParams {
		view,
		projection,
		viewport: [x, 0.0, side, side],
	});

	for gpu in [gpu, &limited] {
		let mut renderer = wall_behind_glass(gpu, None);
		renderer.world_mut().add_surface_mark(soot());
		renderer.advance(0.0);
		let texture = renderer.offscreen(2 * SCENE_SIDE, SCENE_SIDE).unwrap();
		let color = texture.create_view(&wgpu::TextureViewDescriptor::default());
		renderer
			.render(&RenderTarget {
				color: TargetColor::View(&color),
				format: wgpu::TextureFormat::Rgba8Unorm,
				size: [2 * SCENE_SIDE, SCENE_SIDE],
				views: &views,
				background: Background::Scene,
				occlusion: None,
			})
			.unwrap();
		let split = Frame {
			pixels: renderer.read_back(&texture).unwrap(),
			width: 2 * SCENE_SIDE,
		};
		assert!(
			split.luma_at(MARKED.0, MARKED.1) < split.luma_at(UNMARKED.0, UNMARKED.1) * 0.5,
			"the mark is missing"
		);

		for (x, y) in (0..SCENE_SIDE).flat_map(|y| (0..SCENE_SIDE).map(move |x| (x, y))) {
			let (left, right) = (split.at(x, y), split.at(x + SCENE_SIDE, y));
			assert!(
				(0..4).all(|channel| left[channel].abs_diff(right[channel]) <= 2),
				"the halves differ at ({x}, {y}): {left:?} and {right:?}"
			);
		}
	}
}

/// One eye may see glass that the other does not: both still show the mark.
#[test]
fn layers_show_the_mark_when_only_one_sees_glass() {
	let Some(gpu) = gpu() else { return };
	let mut renderer = wall_behind_glass(gpu, None);
	let world = renderer.world_mut();
	world.add_surface_mark(soot());
	world.apply([
		Op::SetVisible {
			node: NodeId(GLASS),
			visible: true,
		},
		Op::SetTransform {
			node: NodeId(GLASS),
			transform: Transform::from_translation(0.55, 0.0, 0.5).with_scale(0.1),
		},
	]);
	renderer.advance(0.0);

	let side = SCENE_SIDE as f32;
	// The narrow view has the mark in it and not the glass beside it.
	let views = [0.75, 0.2].map(|field_of_view| {
		let (_, view, projection) =
			look_at_camera(Vec3::new(0.0, 0.0, 2.4), Vec3::ZERO, field_of_view, 1.0);
		ViewParams {
			view,
			projection,
			viewport: [0.0, 0.0, side, side],
		}
	});
	let textures = [0, 1].map(|_| renderer.offscreen(SCENE_SIDE, SCENE_SIDE).unwrap());
	let layers = textures
		.each_ref()
		.map(|texture| texture.create_view(&wgpu::TextureViewDescriptor::default()));
	renderer
		.render(&RenderTarget {
			color: TargetColor::Layers(&layers.each_ref()),
			format: wgpu::TextureFormat::Rgba8Unorm,
			size: [SCENE_SIDE; 2],
			views: &views,
			background: Background::Scene,
			occlusion: None,
		})
		.unwrap();

	for texture in &textures {
		let frame = Frame {
			pixels: renderer.read_back(texture).unwrap(),
			width: SCENE_SIDE,
		};
		let luma = frame.luma_at(MARKED.0, MARKED.1);
		assert!(luma < 80.0, "the mark is missing: {luma}");
	}
}

/// Water draws the scene itself, before its surface.
#[test]
fn marks_show_in_a_scene_with_water() {
	let Some(gpu) = gpu() else { return };
	let sky = gpu.device().create_texture(&wgpu::TextureDescriptor {
		label: Some("a black sky"),
		size: wgpu::Extent3d::default(),
		mip_level_count: 1,
		sample_count: 1,
		dimension: wgpu::TextureDimension::D2,
		format: wgpu::TextureFormat::Rgba16Float,
		usage: wgpu::TextureUsages::TEXTURE_BINDING,
		view_formats: &[],
	});
	let sky = sky.create_view(&wgpu::TextureViewDescriptor::default());

	for hdr in [false, true] {
		let setup = Op::SetPostProcess(PostProcessConfig {
			hdr,
			..PostProcessConfig::default()
		});
		let mut renderer = wall_behind_glass(gpu, Some(setup));
		let mut water = Water::new(&sky);
		// Across the lower part of the wall, under the mark.
		water.set_level(-0.7);
		let mut luma = |renderer: &mut Renderer| {
			renderer.advance(0.0);
			let frame = Frame {
				pixels: renderer
					.render_to_rgba_with_water(SCENE_SIDE, SCENE_SIDE, &mut water)
					.unwrap(),
				width: SCENE_SIDE,
			};
			frame.luma_at(MARKED.0, MARKED.1)
		};
		let bare = luma(&mut renderer);
		renderer.world_mut().add_surface_mark(soot());
		let marked = luma(&mut renderer);
		assert!(
			marked < bare * 0.5,
			"hdr={hdr}: the mark is missing ({bare} to {marked})"
		);
	}
}
