//! Bakes small places, and checks what surfaces in them get of the sky.

use std::iter;
use std::sync::Arc;

use glam::Vec2;
use glam::Vec4;

use super::grid::SIDE;
use super::obstacles::Obstacles;
use super::patches::FIRST_SUN;
use super::patches::LIFT;
use super::samples::OFF;
use super::work::Random;
use super::*;
use crate::asset::AlphaMode;
use crate::asset::Ground;
use crate::asset::Image;
use crate::asset::NamedImage;
use crate::asset::SamplerDesc;
use crate::asset::TextureRef;
use crate::asset::Thin;
use crate::ktx2::Ktx2Format;
use crate::ktx2::Ktx2Image;
use crate::procedural::ProceduralMaterial;

/// A block with these opposite corners.
fn block(low: [f32; 3], high: [f32; 3]) -> Asset {
	let (low, high) = (Vec3::from(low), Vec3::from(high));
	let (mut places, mut normals, mut uvs, mut indices) = (vec![], vec![], vec![], vec![]);

	for (axis, side) in [(0, 0.0), (0, 1.0), (1, 0.0), (1, 1.0), (2, 0.0), (2, 1.0)] {
		let first = places.len() as u32;
		let turn = if side > 0.0 {
			[0, 1, 2, 2, 1, 3]
		} else {
			[0, 2, 1, 2, 3, 1]
		};

		indices.extend(turn.map(|corner| first + corner));

		for (u, v) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
			let mut part = Vec3::splat(side);
			part[(axis + 1) % 3] = u;
			part[(axis + 2) % 3] = v;
			let mut normal = Vec3::ZERO;
			normal[axis] = side * 2.0 - 1.0;
			places.push(low + (high - low) * part);
			normals.push(normal);
			uvs.push(Vec2::new(u, v));
		}
	}

	let clay = ProceduralMaterial::new().base_color([0.5, 0.3, 0.2, 1.0]);
	Asset::from_mesh_data("block", &places, &normals, &uvs, &indices, clay)
}

/// A square of `half` its side at `height`, drawn from both sides.
fn sheet(half: f32, height: f32) -> Asset {
	let corners = [(-half, -half), (half, -half), (-half, half), (half, half)];
	let places = corners.map(|(x, z)| Vec3::new(x, height, z));
	let uvs = corners.map(|(x, z)| Vec2::new(x, z) / (half * 2.0) + 0.5);
	let clay = ProceduralMaterial::new().double_sided(true);
	Asset::from_mesh_data(
		"sheet",
		&places,
		&[Vec3::Y; 4],
		&uvs,
		&[0, 2, 1, 1, 2, 3],
		clay,
	)
}

fn ground() -> Asset {
	block([-6.0, -0.5, -6.0], [6.0, 0.0, 6.0])
}

/// Four walls and a roof, 20 cm thick, around a room of two metres each way. The
/// wall on the side of +Z has a window of one metre, if asked for.
fn hut(window: bool) -> Vec<Asset> {
	let mut hut = vec![
		block([-1.2, 0.0, -1.2], [-1.0, 2.0, 1.2]),
		block([1.0, 0.0, -1.2], [1.2, 2.0, 1.2]),
		block([-1.0, 0.0, -1.2], [1.0, 2.0, -1.0]),
		block([-1.2, 2.0, -1.2], [1.2, 2.2, 1.2]),
	];

	if window {
		hut.extend([
			block([-1.0, 0.0, 1.0], [1.0, 0.7, 1.2]),
			block([-1.0, 1.7, 1.0], [1.0, 2.0, 1.2]),
			block([-1.0, 0.7, 1.0], [-0.5, 1.7, 1.2]),
			block([0.5, 0.7, 1.0], [1.0, 1.7, 1.2]),
		]);
	} else {
		hut.push(block([-1.0, 0.0, 1.0], [1.0, 2.0, 1.2]));
	}

	hut
}

/// Things that all stand where they were made.
fn standing<'a>(assets: &'a [Asset], moving: &'a [String]) -> Vec<Standing<'a>> {
	let place = |asset| Standing {
		asset,
		place: Mat4::IDENTITY,
		moving,
	};
	assets.iter().map(place).collect()
}

const SETTINGS: ProbeSettings = ProbeSettings {
	near: [Vec3::new(-1.6, 0.0, -1.6), Vec3::new(1.6, 2.4, 1.6)],
	suns: Vec::new(),
	water: None,
	bricks: 120,
	threads: NonZero::new(4),
};

/// For what doesn't depend on how close together the probes are.
fn few() -> ProbeSettings {
	ProbeSettings {
		bricks: 10,
		..SETTINGS
	}
}

fn bake(assets: &[Asset]) -> LightProbes {
	bake_with(assets, &SETTINGS)
}

fn bake_with(assets: &[Asset], settings: &ProbeSettings) -> LightProbes {
	let bytes = LightProbes::bake(&standing(assets, &[]), settings);
	LightProbes::from_bytes(&bytes).unwrap()
}

impl LightProbes {
	/// The mean of what `of` says of the probes around `place`, as the shader finds
	/// it. There is none where the sky is open.
	fn around<const N: usize>(
		&self,
		place: Vec3,
		of: impl Fn(usize) -> [f32; N],
	) -> Option<[f32; N]> {
		let within = |brick: &Brick| (place - brick.place.as_vec3()) / brick.size as f32;
		let around = self.bricks.iter().zip(&self.probes).filter(|(brick, _)| {
			let part = within(brick);
			part.cmpge(Vec3::ZERO).all() && part.cmplt(Vec3::ONE).all()
		});
		let (brick, probes) = around.min_by_key(|(brick, _)| brick.size)?;
		let at = within(brick) * CELLS as f32;
		let (first, part) = (at.floor(), at.fract());
		let mut mean = [0.0; N];

		for corner in 0..8 {
			let step = IVec3::new(corner & 1, corner >> 1 & 1, corner >> 2);
			let probe =
				(first.as_ivec3() + step).dot(IVec3::new(1, SIDE as i32, (SIDE * SIDE) as i32));
			let step = step.as_vec3();
			let counts = part * step + (1.0 - part) * (1.0 - step);
			let says = of(probes[probe as usize] as usize);
			modes::add(&mut mean, &says, counts.element_product());
		}

		Some(mean)
	}

	/// How much of an open and even sky's light reaches a surface at `place`
	/// that faces `normal`.
	fn share(&self, place: Vec3, normal: Vec3) -> f32 {
		let sky = self.around(place + normal * OFF, |probe| {
			self.sky[probe].map(Share::unpack)
		});
		let on_surface = |seen: [f32; SKY]| {
			let light = seen.into_iter().enumerate().map(|(bin, seen)| {
				let toward = directions::look(bin, 0.5, 0.5);
				directions::light_from(toward) * seen
			});
			light.sum::<Vec4>().dot(Vec4::from((1.0, normal))).max(0.0)
		};
		sky.map_or(1.0, |sky| {
			(on_surface(sky) / on_surface([1.0; SKY]).max(1.0e-3)).min(1.0)
		})
	}

	/// How bright the light is that other things send to such a surface, over pi,
	/// when a sun of 1 stands in the direction `sun` of the light's.
	fn bounced(&self, place: Vec3, normal: Vec3, sun: usize) -> f32 {
		let steps = self.around(place + normal * OFF, |probe| {
			self.parts[probe].map(f32::from)
		});
		let steps = steps.unwrap_or([0.0; PARTS]);
		let modes: Vec<f32> = self.basis.modes.iter().map(|sent| sent[sun]).collect();
		let mut ways = [0.0; 4];

		for (steps, part) in steps.iter().zip(&self.basis.parts) {
			for (way, much) in ways.iter_mut().zip(part.chunks_exact(modes.len())) {
				let light: f32 = much
					.iter()
					.zip(&modes)
					.map(|(much, light)| much * light)
					.sum();
				*way += steps * PART_STEP * light;
			}
		}

		let [around, x, y, z] = ways;
		around + Vec3::new(x, y, z).dot(normal)
	}
}

/// The same by following many rays, on surfaces that send on half of the light.
fn traced(assets: &[Asset], place: Vec3, normal: Vec3, sun: usize) -> f32 {
	traced_to(assets, place, normal, |random| {
		directions::light(sun, random.next(), random.next())
	})
}

/// The same with a sun somewhere in what `sun` gives.
fn traced_to(
	assets: &[Asset],
	place: Vec3,
	normal: Vec3,
	sun: impl Fn(&mut Random) -> Vec3,
) -> f32 {
	const RAYS: usize = 20_000;
	let things = standing(assets, &[]);
	let scene = Obstacles::new(&things);
	let mut random = Random::new(1);
	let mut sum = 0.0;

	for _ in 0..RAYS {
		let (mut place, mut normal, mut left) = (place, normal, 1.0);

		for _ in 0..5 {
			let from = place + normal * LIFT;
			let toward = random.in_front(normal);
			let Some(hit) = scene.hit(from, toward).filter(|hit| !hit.is_back) else {
				break;
			};
			(place, normal) = (from + toward * hit.distance, hit.normal);
			left *= 0.5;

			let sun = sun(&mut random);
			let arrives = sun.dot(normal).max(0.0);

			if arrives > 0.0 && !scene.blocks(place + normal * LIFT, sun) {
				sum += left * arrives / std::f32::consts::PI;
			}
		}
	}

	sum / RAYS as f32
}

/// The same by sending out many rays.
fn counted(assets: &[Asset], place: Vec3, normal: Vec3) -> f32 {
	let things = standing(assets, &[]);
	let scene = Obstacles::new(&things);
	let weights = directions::weights(normal);
	let mut random = Random::new(1);
	let (mut seen, mut all) = (0.0, 0.0);

	for bin in (0..SKY).flat_map(|bin| iter::repeat_n(bin, 200)) {
		let toward = directions::look(bin, random.next(), random.next());

		if toward.dot(normal) > 0.0 {
			all += weights[bin];

			if !scene.blocks(place + normal * LIFT, toward) {
				seen += weights[bin];
			}
		}
	}

	seen / all
}

#[test]
fn a_closed_hut_is_dark_inside_and_the_day_is_bright_outside() {
	let mut place = hut(false);
	place.push(ground());
	let probes = bake(&place);

	for (at, normal) in [
		// The floor in the middle, at the foot of a wall, and in a corner.
		(Vec3::ZERO, Vec3::Y),
		(Vec3::new(0.0, 0.0, 0.9), Vec3::Y),
		(Vec3::new(-0.9, 0.0, -0.9), Vec3::Y),
		// A wall, low and high.
		(Vec3::new(-1.0, 0.2, 0.0), Vec3::X),
		(Vec3::new(0.0, 1.8, 1.0), Vec3::NEG_Z),
		// Somebody inside.
		(Vec3::new(0.3, 1.2, 0.3), Vec3::X),
		(Vec3::new(0.3, 1.5, 0.3), Vec3::Y),
	] {
		let share = probes.share(at, normal);
		assert!(share < 0.08, "{share} at {at}, facing {normal}");
	}

	let open = probes.share(Vec3::new(5.0, 0.0, 5.0), Vec3::Y);
	assert!(open > 0.9, "{open}");
	let roof = probes.share(Vec3::new(0.0, 2.2, 0.0), Vec3::Y);
	assert!(roof > 0.95, "{roof}");
	assert!((probes.share(Vec3::splat(300.0), Vec3::Y) - 1.0).abs() < 0.01);
}

#[test]
fn a_window_lets_in_as_much_as_rays_find() {
	let mut place = hut(true);
	place.push(ground());
	let probes = bake(&place);
	let window = Vec3::Z;

	for (at, normal) in [
		(Vec3::new(0.0, 0.0, 0.5), Vec3::Y),
		(Vec3::new(0.0, 0.0, -0.5), Vec3::Y),
		(Vec3::new(0.0, 1.0, 0.0), window),
		(Vec3::new(0.0, 0.5, -1.0), window),
		(Vec3::new(-1.0, 1.0, 0.0), Vec3::X),
		(Vec3::new(0.0, 0.0, 1.4), Vec3::Y),
		(Vec3::new(0.8, 1.5, 1.2), window),
	] {
		let (found, right) = (probes.share(at, normal), counted(&place, at, normal));
		// A surface that looks straight at a small window gets a third too little:
		// four numbers can't tell it from a wide glow.
		let near = (0.02 + right * 0.25).min(0.08);
		assert!(
			(found - right).abs() < near,
			"{found}, not {right}, at {at} facing {normal}"
		);
	}
}

#[test]
fn no_light_comes_through_a_thin_roof() {
	let roof = block([-2.0, 2.0, -2.0], [2.0, 2.05, 2.0]);
	let place = [ground(), roof];
	let probes = bake(&place);
	let on_top = probes.share(Vec3::new(0.0, 2.05, 0.0), Vec3::Y);
	assert!(on_top > 0.9, "{on_top}");

	for (y, normal) in [
		(0.0, Vec3::Y),
		(0.7, Vec3::Y),
		(1.4, Vec3::Y),
		(1.0, Vec3::X),
	] {
		let at = Vec3::new(0.0, y, 0.0);
		let (found, right) = (probes.share(at, normal), counted(&place, at, normal));
		assert!(
			(found - right).abs() < 0.08,
			"{found}, not {right}, at {y} m facing {normal}"
		);
	}

	// Somebody who walks into its shade gets darker bit by bit.
	let shares: Vec<f32> = (0..160)
		.map(|step| probes.share(Vec3::new(6.0 - step as f32 * 0.0375, 1.0, 0.0), Vec3::Y))
		.collect();
	assert!(
		shares[0] > 0.9 && shares[159] < 0.35,
		"{} to {}",
		shares[0],
		shares[159]
	);

	for (step, pair) in shares.windows(2).enumerate() {
		assert!(
			(pair[0] - pair[1]).abs() < 0.05,
			"{pair:?} after {step} steps"
		);
	}
}

/// A sheet of leaf lets light through, but not where thatch lies on it.
#[test]
fn thin_things_let_through_what_reaches_their_back() {
	let mut leaf = sheet(2.0, 2.0);
	leaf.materials[0].thin = Some(Thin {
		share: 0.5,
		share_texture: None,
		color: [0.5; 3],
		color_texture: None,
	});
	let thatch = block([-2.2, 2.1, -2.2], [0.0, 2.3, 2.2]);
	let probes = bake(&[ground(), leaf, thatch]);
	// What comes through is what a side gets that faces up. The lookup stays
	// below the leaf, as for who looks at it from there.
	let through = |x| probes.share(Vec3::new(x, 2.0 - 2.0 * OFF, 0.0), Vec3::Y);
	let (covered, open) = (through(-1.0), through(1.0));
	assert!(covered < 0.12 && open > 0.5, "{covered} and {open}");
}

/// A card overhead that is checkered with holes.
#[test]
fn light_falls_through_the_holes_of_leaves() {
	let mut card = sheet(4.0, 1.0);
	let texels = (0..64 * 64_u32).flat_map(|index| {
		let hole = (index % 64 / 8 + index / 64 / 8).is_multiple_of(2);
		[255, 255, 255, if hole { 0 } else { 255 }]
	});
	card.images = vec![Image::from_pixels(64, 64, texels.collect()).into()];
	card.materials[0].alpha = AlphaMode::Mask(0.5);
	card.materials[0].base_color_texture = Some(TextureRef {
		image: 0,
		sampler: SamplerDesc::default(),
		tex_coord: 0,
	});
	let place = [ground(), card];
	let baked = LightProbes::bake(&standing(&place, &[]), &few());
	let under = bake(&place).share(Vec3::ZERO, Vec3::Y);
	assert!((0.4..0.6).contains(&under), "{under}");

	// Once the GPU has the only copy, the picture's file is read again.
	let [ground, mut card] = place;
	let texels: Vec<u8> = card.images[0].resident().unwrap().pixels.clone();
	let file = Ktx2Image::encode(64, 64, Ktx2Format::Rgba8Unorm, &[&texels]);
	let read_again = file.clone();
	let reader = Arc::new(move |_: &str| Ok(read_again.clone()));
	let source = Some(("card.ktx2".to_owned(), reader as _));
	card.images = vec![NamedImage::new("card".to_owned(), &file, source).unwrap()];
	card.images[0].release();
	let place = [ground, card];
	assert_eq!(LightProbes::bake(&standing(&place, &[]), &few()), baked);
	assert!(
		place[1].images[0].resident().is_none(),
		"it is let go again"
	);
}

/// The mask of ground goes with its model.
#[test]
fn turned_ground_sends_on_the_colour_that_is_seen_there() {
	let image = |texels: &[[u8; 4]]| {
		let pixels = texels.concat();
		NamedImage::from(Image::from_pixels(texels.len() as u32, 1, pixels))
	};
	let (red, blue) = (image(&[[255, 0, 0, 0]]), image(&[[0, 0, 255, 0]]));
	let mut clay = sheet(2.0, 0.0);
	clay.materials[0].ground = Some(0);
	clay.grounds.push(Ground {
		// Dry toward -X, and silt toward +X.
		mask: image(&[[0; 4], [0, 255, 0, 0]]),
		colors: vec![red.clone(), red, blue],
		normals: Vec::new(),
		surfaces: Vec::new(),
		corner: [-2.0, 2.0],
		side: 4.0,
		normal_scale: 1.0,
		strength: [1.0; 2],
		wet_roughness: 1.0,
		wet_color: [1.0; 3],
	});
	let turned = Mat4::from_translation(Vec3::new(30.0, 1.0, -7.0)) * Mat4::from_rotation_y(2.0);

	for place in [Mat4::IDENTITY, turned] {
		let things = [Standing {
			asset: &clay,
			place,
			moving: &[],
		}];
		let scene = Obstacles::new(&things);
		let mut random = Random::new(1);
		let mut spots = Vec::new();
		scene.spots(4.0, || random.next(), |spot| spots.push(spot));
		assert!(spots.len() > 50);

		for spot in spots {
			let on = place.inverse().transform_point3(spot.place);
			let Vec3 {
				x: red, z: blue, ..
			} = scene.color(&spot).back;
			assert_eq!(red > blue, on.x < 0.0, "{red} red and {blue} blue at {on}");
		}
	}
}

#[test]
fn what_can_move_leaves_nothing_behind() {
	let table = block([-0.5, 0.0, -0.5], [0.5, 1.0, 0.5]);
	let place = [ground(), table];
	let moving = ["block".to_owned()];
	let mut things = standing(&place, &[]);
	things[1].moving = &moving;

	let without = LightProbes::bake(&standing(&place[..1], &[]), &few());
	assert_eq!(LightProbes::bake(&things, &few()), without);
	things[1].moving = &[];
	assert_ne!(LightProbes::bake(&things, &few()), without);
}

#[test]
fn the_same_place_gives_the_same_bytes_on_any_number_of_threads() {
	let mut place = hut(true);
	place.push(ground());
	let on = |threads| {
		let settings = ProbeSettings {
			threads: NonZero::new(threads),
			..few()
		};
		LightProbes::bake(&standing(&place, &[]), &settings)
	};
	assert_eq!(on(1), on(5));
}

#[test]
fn files_that_are_not_whole_are_refused() {
	let bytes = LightProbes::bake(&standing(&[ground()], &[]), &few());
	assert!(
		LightProbes::from_bytes(&bytes)
			.unwrap()
			.describe()
			.contains("of 16 m")
	);
	let refused = |bytes: &[u8]| LightProbes::from_bytes(bytes).unwrap_err();

	assert_eq!(refused(b""), ProbesError::NotProbes);
	assert_eq!(refused(b"glTF and more"), ProbesError::NotProbes);
	assert_eq!(refused(&bytes[..10]), ProbesError::NotProbes);

	let mut newer = bytes.clone();
	newer[8] = 200;
	assert_eq!(refused(&newer), ProbesError::Version(200));

	for part in [1, 3, 7] {
		let end = 12 + (bytes.len() - 12) * part / 8;
		assert_eq!(refused(&bytes[..end]), ProbesError::Broken);
	}

	let mut changed = bytes;
	let middle = changed.len() / 2;
	changed[middle] ^= 0x55;
	assert_eq!(refused(&changed), ProbesError::Broken);
}

/// Without anything in it, a place has the open sky all over.
#[test]
fn an_empty_place_is_open() {
	let probes = bake(&[]);
	assert!((probes.share(Vec3::ZERO, Vec3::Y) - 1.0).abs() < 0.01);
}

/// A low sun shines over one wall and onto the next. Had it only been known to
/// about ten degrees, half of its light would be missing.
#[test]
fn a_low_sun_is_right_where_it_is_known() {
	let place = [
		ground(),
		block([-3.0, 0.0, -2.0], [-2.8, 1.0, 2.0]),
		block([1.0, 0.0, -2.0], [1.2, 1.6, 2.0]),
	];
	let sun = Vec3::new(-0.99, 0.09, 0.0).normalize();
	let settings = ProbeSettings {
		near: [Vec3::new(-3.2, 0.0, -2.0), Vec3::new(1.6, 2.0, 2.0)],
		suns: vec![sun, Vec3::new(-0.8, 0.6, 0.0)],
		..SETTINGS
	};
	let probes = bake_with(&place, &settings);
	assert!(probes.basis.suns[0].abs_diff_eq(sun, 1.0e-6));

	for (at, normal) in [
		(Vec3::ZERO, Vec3::Y),
		(Vec3::new(-0.5, 1.0, 0.0), Vec3::X),
		(Vec3::new(0.0, 1.0, 0.5), Vec3::X),
	] {
		let found = probes.bounced(at, normal, FIRST_SUN);
		let right = traced_to(&place, at, normal, |_| sun);
		assert!(
			(found - right).abs() < 0.004 + right * 0.3,
			"{found}, not {right}, at {at} facing {normal}"
		);
	}
}

/// Mud under a creek is dark from above. The sky still reaches it.
#[test]
fn nothing_comes_back_from_under_water() {
	let place = [ground()];
	let bed = Vec3::ZERO;
	let above = bed + Vec3::Y;
	let [dry, wet] = [None, Some(0.5)].map(|water| {
		let settings = ProbeSettings { water, ..few() };
		bake_with(&place, &settings)
	});
	let light = |probes: &LightProbes| probes.bounced(above, Vec3::NEG_Y, 8);
	assert!(light(&dry) > 0.1, "{}", light(&dry));
	assert!(light(&wet).abs() < 0.01, "{}", light(&wet));
	assert_eq!(dry.share(bed, Vec3::Y), wet.share(bed, Vec3::Y));
}

/// The ground in the sun lights what is above it, and walls and roofs in the
/// shade.
#[test]
fn light_comes_back_as_rays_find() {
	let place = [
		block([-20.0, -0.5, -20.0], [20.0, 0.0, 20.0]),
		block([-2.0, 2.0, -2.0], [2.0, 2.2, 2.0]),
	];
	let settings = ProbeSettings {
		near: [Vec3::new(-2.5, 0.0, -2.5), Vec3::new(4.5, 2.4, 2.5)],
		..SETTINGS
	};
	let probes = bake_with(&place, &settings);
	let under_roof = Vec3::new(0.0, 2.0, 0.0);
	let inside = Vec3::new(0.0, 1.0, 0.0);
	let outside = Vec3::new(4.0, 1.0, 0.0);
	// Surfaces are close to what rays find. In the air, all sides share four
	// numbers.
	const SURFACE: f32 = 0.2;
	const AIR: f32 = 0.35;

	// A sun high up, one halfway, and a low one, each from another side.
	for sun in [8, 48, 104] {
		for (at, normal, near) in [
			(under_roof, Vec3::NEG_Y, SURFACE),
			(under_roof + Vec3::X * 1.4, Vec3::NEG_Y, SURFACE),
			(inside, Vec3::NEG_Y, AIR),
			(inside, Vec3::X, AIR),
			(inside, Vec3::NEG_X, AIR),
			(Vec3::ZERO, Vec3::Y, SURFACE),
			(outside, Vec3::NEG_Y, AIR),
			(outside, Vec3::NEG_X, AIR),
			(under_roof + Vec3::Y * 0.2, Vec3::Y, SURFACE),
		] {
			let found = probes.bounced(at, normal, sun);
			let right = traced(&place, at, normal, sun);
			assert!(
				(found - right).abs() < 0.004 + right * near,
				"{found}, not {right}, at {at} facing {normal} with sun {sun}"
			);
		}
	}
}
