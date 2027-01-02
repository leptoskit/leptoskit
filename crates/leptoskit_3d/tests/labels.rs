//! What a tool that prepares models reads and writes: labels on a clip, and
//! the surface a part moves.
#![cfg(feature = "renderer")]

mod support;

use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ClipLabel;
use support::fixture;

fn label(name: &str, start: f32, end: f32) -> ClipLabel {
	ClipLabel {
		name: name.to_owned(),
		start,
		end,
	}
}

#[test]
fn labels_are_stored_with_their_clip_and_leave_the_rest_alone() {
	let file = fixture::rig();
	let plain = Asset::from_slice(&file).unwrap();
	assert!(plain.clip_labels("raise").is_empty());

	let labels = [label("heel_l", 0.5, 0.75), label("ball_l", 0.25, 1.0)];
	let labelled = Asset::label_clip(&file, "raise", &labels).unwrap();
	let model = Asset::from_slice(&labelled).unwrap();
	assert_eq!(
		model.clip_labels("raise"),
		[labels[1].clone(), labels[0].clone()],
		"in order of their start"
	);
	assert!(model.clip_labels("bob").is_empty());
	assert!(model.clip_labels("no such clip").is_empty());
	assert_eq!(model.vertex_count(), plain.vertex_count());
	assert_eq!(model.clip_pose("raise", 0.4), plain.clip_pose("raise", 0.4));

	assert_eq!(model.morph_target_names(), plain.morph_target_names());

	let again = Asset::label_clip(&labelled, "raise", &labels[..1]).unwrap();
	let model = Asset::from_slice(&again).unwrap();
	assert_eq!(model.clip_labels("raise"), &labels[..1], "they replace");

	let error = Asset::label_clip(&file, "rise", &labels).unwrap_err();
	assert!(error.to_string().contains("\"rise\""), "{error}");
	assert!(Asset::label_clip(b"not a model", "raise", &labels).is_err());
}

/// A `.gltf` whose one clip has these `extras`, and no name.
fn text(extras: &str) -> Vec<u8> {
	format!(
		r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
"nodes":[{{"name":"root"}}],"animations":[{{"channels":[],"samplers":[]{extras}}}]}}"#
	)
	.into_bytes()
}

#[test]
fn a_file_of_text_keeps_its_other_extras() {
	let file = text(r#","extras":{"tool":"hand"}"#);
	let labelled = Asset::label_clip(&file, "animation0", &[label("a", 0.0, 1.0)]).unwrap();
	let document = String::from_utf8(labelled.clone()).unwrap();
	assert!(document.contains(r#""tool":"hand""#), "{document}");
	let model = Asset::from_slice(&labelled).unwrap();
	assert_eq!(model.clip_labels("animation0"), [label("a", 0.0, 1.0)]);

	// Extras may be anything. Then there was nothing to keep.
	let labelled = Asset::label_clip(&text(r#","extras":7"#), "animation0", &[]).unwrap();
	let model = Asset::from_slice(&labelled).unwrap();
	assert!(model.clip_labels("animation0").is_empty());
}

#[test]
fn what_is_not_a_label_is_passed_over() {
	for (labels, read) in [
		(r#"{"name":"a","start":0,"end":1}"#, 1),
		(r#"{"name":"a","start":1,"end":1}"#, 1),
		(r#"{"name":"a","start":1,"end":0.5}"#, 0),
		(r#"{"name":"a","start":1}"#, 0),
		(r#"{"name":5,"start":0,"end":1}"#, 0),
		(r#""a", 5, null, {"name":"a","start":0,"end":1}"#, 1),
	] {
		let file = text(&format!(r#","extras":{{"labels":[{labels}]}}"#));
		let model = Asset::from_slice(&file).unwrap();
		assert_eq!(model.clip_labels("animation0").len(), read, "{labels}");
	}

	let model = Asset::from_slice(&text(r#","extras":{"labels":3}"#)).unwrap();
	assert!(model.clip_labels("animation0").is_empty());
}

#[test]
fn a_parts_points_are_the_surface_it_moves_most() {
	let model = Asset::from_slice(&fixture::rig()).unwrap();
	let part = |name: &str| model.parts().position(|part| part.name == name).unwrap();
	let bounds = |name: &str| {
		let points = model.part_points(part(name));
		let least = points.iter().copied().reduce(Vec3::min);
		let most = points.iter().copied().reduce(Vec3::max);
		(points.len(), least, most)
	};

	// The skinned body: its lower half hangs from the hip, its upper half from
	// the arm, both where they are on the model at rest.
	let low = (
		12,
		Some(Vec3::new(-0.3, 0.0, -0.2)),
		Some(Vec3::new(0.3, 0.0, 0.2)),
	);
	let high = (
		12,
		Some(Vec3::new(-0.3, 1.6, -0.2)),
		Some(Vec3::new(0.3, 1.6, 0.2)),
	);
	assert_eq!(bounds("hip"), low);
	assert_eq!(bounds("arm"), high);
	assert_eq!(
		bounds("body").0,
		0,
		"a skin does not move with its own node"
	);
	assert_eq!(bounds("head").0, 24);
	assert_eq!(bounds("socket").0, 0);
}
