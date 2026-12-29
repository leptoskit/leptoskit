use glam::Mat4;
use glam::Vec2;

use super::*;

const SIZE: Vec2 = Vec2::new(640.0, 360.0);
const TOWARD_SUN: Vec3 = Vec3::new(0.6, 0.8, 0.0);
/// Places in the world that both cameras see.
const PLACES_SEEN: [Vec3; 3] = [
	Vec3::new(0.2, 0.1, 0.0),
	Vec3::new(-0.7, 0.9, -1.5),
	Vec3::new(0.4, -0.3, -20.0),
];

/// A camera at `eye`, its picture shifted by `shift` of its size.
fn view(eye: Vec3, shift: Vec2) -> ViewParams {
	let projection = glam::camera::rh::proj::directx::perspective(0.8, SIZE.x / SIZE.y, 0.05, 80.0);

	ViewParams {
		view: glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y),
		projection: Mat4::from_translation(shift.extend(0.0)) * projection,
		viewport: [0.0, 0.0, SIZE.x, SIZE.y],
	}
}

fn uniform(view: &ViewParams, last: Option<Seen>) -> Uniform {
	Uniform::new(view, 5, ContactShadows::natural(), TOWARD_SUN, last)
}

/// Where `view` shows a place, in pixels from the upper left, and its depth.
fn shown(view: &ViewParams, place: Vec3) -> (Vec2, f32) {
	let clip = (view.projection * view.view).project_point3(place);
	let across = clip.truncate() * Vec2::new(0.5, -0.5) + 0.5;
	(across * SIZE, clip.z)
}

/// The same place as the passes see it: y down, and z ahead.
fn seen_from(view: &ViewParams, place: Vec3) -> Vec3 {
	view.view.transform_point3(place) * Vec3::new(1.0, -1.0, -1.0)
}

#[test]
fn a_pixel_and_its_depth_give_back_the_place_it_shows() {
	let view = view(Vec3::new(0.5, 1.4, 3.0), Vec2::new(0.001, -0.0007));
	let uniform = uniform(&view, None);

	for place in PLACES_SEEN {
		let (pixel, depth) = shown(&view, place);
		let [x, y, z, w] = uniform.distance;
		let distance = (x - y * depth) / (z * depth - w);
		let across = Vec2::from_slice(&uniform.across[..2]);
		let corner = Vec2::from_slice(&uniform.across[2..]);
		let found = (pixel * across + corner).extend(1.0) * distance;
		let wanted = seen_from(&view, place);
		let off = (found - wanted).length() / wanted.z;
		assert!(off < 2.0e-4, "{found} is not {wanted}");
	}
}

#[test]
fn a_place_is_where_the_last_frame_saw_it() {
	let before = view(Vec3::new(0.4, 1.3, 3.1), Vec2::new(-0.0005, 0.001));
	let now = view(Vec3::new(0.5, 1.4, 3.0), Vec2::new(0.001, -0.0007));
	let uniform = uniform(&now, Some(Seen::new(&before, 4)));

	for place in PLACES_SEEN {
		let here = seen_from(&now, place).extend(1.0);
		let [x, y, distance] = uniform.last_rows.map(|row| here.dot(row.into()));
		let (pixel, _) = shown(&before, place);
		let off = (Vec2::new(x, y) / distance - pixel).length();
		assert!(off < 0.01, "{place} is {off} pixels off");
		let wanted = seen_from(&before, place).z;
		assert!((distance - wanted).abs() < 1.0e-4 * wanted);
	}

	assert_eq!(uniform.last, [0.0, 0.0, 1.0, 0.0]);
	assert_eq!(uniform.places, [1.0, 1.0, 3.0, 3.0]);
}

#[test]
fn a_first_frame_has_nothing_to_go_on_from() {
	let view = view(Vec3::new(0.5, 1.4, 3.0), Vec2::ZERO);
	assert_eq!(uniform(&view, None).last[2], 0.0);
}

#[test]
fn the_passes_look_toward_the_sun() {
	let view = view(Vec3::new(0.0, 0.0, 3.0), Vec2::ZERO);
	let settings = ContactShadows::natural();
	let [x, y, z, reach] = uniform(&view, None).sun;
	assert!((Vec3::new(x, y, z) - Vec3::new(0.6, -0.8, 0.0)).length() < 1.0e-6);
	assert_eq!(reach, settings.sun);
}

/// Four pixels in a row of frames read every pixel in 2 x 2, and eight read half of
/// those in 4 x 4, no two of them in the same place.
#[test]
fn every_pixel_gets_its_turn() {
	let places = |count: usize, part: f32, side: f32| {
		let mut places: Vec<f32> = PLACES[..count]
			.iter()
			.map(|[x, y]| (y * side + x) * part)
			.collect();
		places.sort_by(f32::total_cmp);
		places.dedup();
		places
	};
	assert_eq!(places(4, 0.5, 2.0), [0.0, 1.0, 2.0, 3.0]);
	assert_eq!(places(8, 1.0, 4.0).len(), 8);
}
