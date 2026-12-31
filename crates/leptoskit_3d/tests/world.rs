//! The retained scene, driven by ops alone and checked through events and
//! raycasts. None of it needs a GPU.
#![cfg(feature = "renderer")]

mod support;

use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;
use leptoskit_3d::*;
use support::fixture;

const RIG: AssetId = AssetId(1);
const FIGURE: NodeId = NodeId(10);

/// A scene with the rig loaded and spawned at the origin.
fn scene() -> World {
	let mut world = World::new();
	world.apply([
		Op::LoadAsset {
			asset: RIG,
			path: "models/rig.glb".into(),
		},
		Op::Spawn {
			node: FIGURE,
			asset: Some(RIG),
			parent: None,
		},
	]);
	assert_eq!(world.take_loads(), [(RIG, "models/rig.glb".to_owned())]);
	let asset = Asset::from_slice(&fixture::rig()).unwrap();
	world.asset_loaded(RIG, Ok(Arc::new(asset)));
	world.advance(0.0);
	world.take_events();
	world
}

/// The hits of a ray along -z towards the rig, through (x, y).
fn hits(world: &mut World, x: f32, y: f32) -> Vec<Hit> {
	world.apply([Op::Raycast {
		request: RequestId(1),
		origin: [x, y, 5.0],
		direction: [0.0, 0.0, -1.0],
		max_distance: 100.0,
	}]);

	match world.take_events().pop() {
		Some(Event::RaycastHits { request, hits }) => {
			assert_eq!(request, RequestId(1));
			hits
		}
		other => panic!("expected raycast hits, got {other:?}"),
	}
}

/// Advances `seconds` in display frames: one step of `advance` is at most a
/// quarter of a second, so a suspended app does not jump.
fn run(world: &mut World, seconds: f32) {
	let mut left = seconds;

	while left > 0.0 {
		let step = left.min(1.0 / 60.0);
		world.advance(step);
		left -= step;
	}
}

fn parts(hits: &[Hit]) -> Vec<&str> {
	hits.iter().map(|hit| hit.part.as_str()).collect()
}

#[test]
fn the_fixture_loads_with_its_names_clips_and_targets() {
	let asset = Asset::from_slice(&fixture::rig()).unwrap();
	assert_eq!(
		asset.node_names().collect::<Vec<_>>(),
		["rig", "hip", "arm", "body", "head", "socket"]
	);
	assert_eq!(
		asset.clip_names().collect::<Vec<_>>(),
		["raise", "bob", "swell", "nod"]
	);
	assert_eq!(asset.morph_target_names(), ["grow", "shrink"]);
	assert_eq!(asset.skin_count(), 1);
	assert_eq!(asset.mesh_count(), (2, 2));
	assert_eq!(asset.vertex_count(), 48);
	assert_eq!(asset.triangle_count(), 24);

	assert_eq!(asset.clip_duration("raise"), Some(1.0));
}

#[test]
fn loading_reports_the_clips_and_instances_appear() {
	let mut world = World::new();
	world.apply([
		Op::Spawn {
			node: FIGURE,
			asset: Some(RIG),
			parent: None,
		},
		Op::LoadAsset {
			asset: RIG,
			path: "models/rig.glb".into(),
		},
		// Played before the asset loads: it starts when it does.
		Op::Play {
			node: FIGURE,
			play: Play::new("raise").once(),
		},
	]);
	world.advance(0.0);
	assert!(
		hits(&mut world, 0.0, 1.0).is_empty(),
		"nothing draws before loading"
	);
	let loads = world.take_loads();
	assert_eq!(loads.len(), 1);
	world.asset_loaded(
		RIG,
		Ok(Arc::new(Asset::from_slice(&fixture::rig()).unwrap())),
	);
	assert_eq!(
		world.take_events(),
		[Event::AssetLoaded {
			asset: RIG,
			clips: vec!["raise".into(), "bob".into(), "swell".into(), "nod".into()],
		}]
	);

	run(&mut world, 2.0);
	assert!(world.take_events().contains(&Event::AnimationFinished {
		node: FIGURE,
		clip: "raise".into(),
	}));
	// A second answer for the same asset is ignored.
	world.asset_loaded(RIG, Err("late".into()));
	assert_eq!(world.take_events(), [] as [Event; 0]);
}

#[test]
fn failures_and_unsafe_paths_are_reported_without_loading() {
	let mut world = World::new();
	world.apply([
		Op::LoadAsset {
			asset: AssetId(1),
			path: "../outside.glb".into(),
		},
		Op::LoadAsset {
			asset: AssetId(2),
			path: "models/broken.glb".into(),
		},
	]);
	assert_eq!(
		world.take_loads(),
		[(AssetId(2), "models/broken.glb".to_owned())]
	);
	world.asset_loaded(AssetId(2), Err("the file is not valid glTF".into()));
	let events = world.take_events();
	assert!(matches!(
		&events[0],
		Event::AssetFailed {
			asset: AssetId(1),
			..
		}
	));
	assert_eq!(
		events[1],
		Event::AssetFailed {
			asset: AssetId(2),
			message: "the file is not valid glTF".into(),
		}
	);
}

#[test]
fn raycasts_meet_parts_nearest_first() {
	let mut world = scene();
	let hits = hits(&mut world, 0.0, 1.0);
	assert_eq!(parts(&hits), ["body"]);
	assert!((hits[0].distance - 4.8).abs() < 1.0e-4, "{:?}", hits[0]);
	assert_eq!(hits[0].normal, [0.0, 0.0, 1.0]);
	assert_eq!(hits[0].node, FIGURE);
	assert_eq!(parts(&self::hits(&mut world, 0.0, 1.8)), ["head"]);
	assert_eq!(self::hits(&mut world, 2.0, 1.0), [] as [Hit; 0]);
}

#[test]
fn hidden_parts_and_nodes_are_not_hit() {
	let mut world = scene();
	world.apply([Op::SetPartVisible {
		node: FIGURE,
		part: "body".into(),
		visible: false,
	}]);
	assert_eq!(hits(&mut world, 0.0, 1.0), [] as [Hit; 0]);
	world.apply([
		Op::SetPartVisible {
			node: FIGURE,
			part: "body".into(),
			visible: true,
		},
		Op::SetVisible {
			node: FIGURE,
			visible: false,
		},
	]);
	assert_eq!(hits(&mut world, 0.0, 1.0), [] as [Hit; 0]);
	world.apply([Op::SetVisible {
		node: FIGURE,
		visible: true,
	}]);
	assert_eq!(parts(&hits(&mut world, 0.0, 1.0)), ["body"]);
	// Parts that do not exist are ignored.
	world.apply([Op::SetPartVisible {
		node: FIGURE,
		part: "tail".into(),
		visible: false,
	}]);

	assert_eq!(parts(&hits(&mut world, 0.0, 1.0)), ["body"]);
}

#[test]
fn transforms_move_instances() {
	let mut world = scene();
	world.apply([Op::SetTransform {
		node: FIGURE,
		transform: Transform::from_translation(2.0, 0.0, 0.0),
	}]);
	assert_eq!(hits(&mut world, 0.0, 1.0), [] as [Hit; 0]);
	assert_eq!(parts(&hits(&mut world, 2.0, 1.0)), ["body"]);
	world.apply([Op::SetTransform {
		node: FIGURE,
		transform: Transform::from_translation(0.0, 0.0, 0.0).with_scale(2.0),
	}]);
	// Twice the size: the head now reaches 4 m.
	assert_eq!(parts(&hits(&mut world, 0.0, 3.6)), ["head"]);
}

#[test]
fn skinning_follows_the_joints_and_once_clips_finish() {
	let mut world = scene();
	// The arm turns the body's top 90° about z around (0, 0.8): the top face
	// ends up upright at x = -0.8, between y = 0.5 and 1.1, so the bent box
	// covers (-0.65, 0.8), which is outside it at rest.
	assert_eq!(hits(&mut world, -0.65, 0.8), [] as [Hit; 0]);
	world.apply([Op::Play {
		node: FIGURE,
		play: Play::new("raise").once(),
	}]);
	assert!(world.needs_frame());
	run(&mut world, 0.5);
	assert_eq!(world.take_events(), [] as [Event; 0]);
	run(&mut world, 0.6);
	assert_eq!(
		world.take_events(),
		[Event::AnimationFinished {
			node: FIGURE,
			clip: "raise".into(),
		}]
	);

	assert_eq!(parts(&hits(&mut world, -0.65, 0.8)), ["body"]);
	// It holds its last pose and asks for no more frames.
	run(&mut world, 0.1);
	assert!(!world.needs_frame());
	assert_eq!(parts(&hits(&mut world, -0.65, 0.8)), ["body"]);
}

/// The rig's arm turned `degrees` about z, as a host that poses it would.
fn raised(world: &mut World, degrees: f32) -> bool {
	let asset = Asset::from_slice(&fixture::rig()).unwrap();
	let arm = asset.parts().position(|part| part.name == "arm").unwrap();
	let rest = asset.parts().nth(arm).unwrap().rest;
	let turn = PartPose {
		rotation: Quat::from_rotation_z(degrees.to_radians()),
		..rest
	};
	// The part after the last there is is left out.
	world.pose_model(FIGURE, [(arm, turn), (asset.parts().len(), turn)])
}

#[test]
fn a_host_reads_a_models_parts_and_where_a_clip_puts_them() {
	let asset = Asset::from_slice(&fixture::rig()).unwrap();
	let parts: Vec<Part<'_>> = asset.parts().collect();
	assert_eq!(parts[2].name, "arm");
	assert_eq!(parts[2].parent, Some(1));
	assert_eq!(parts[0].parent, None);
	assert_eq!(parts[2].rest.translation, Vec3::new(0.0, 0.8, 0.0));

	let end = asset.clip_pose("raise", 1.0).unwrap();
	assert_eq!(end.len(), parts.len());
	let quarter = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
	assert!(end[2].rotation.dot(quarter).abs() > 0.999_999);
	assert_eq!(end[1], parts[1].rest);
	let tip = end[2].to_matrix().transform_point3(Vec3::X);
	assert!(tip.distance(Vec3::new(0.0, 1.8, 0.0)) < 1.0e-5, "{tip}");
	assert_eq!(asset.clip_pose("rise", 1.0), None);
}

#[test]
fn a_host_holds_a_model_in_its_own_pose_until_it_lets_go() {
	let mut world = scene();
	assert!(!world.pose_model(NodeId(99), []), "there is no such node");
	assert!(raised(&mut world, 90.0));
	assert!(world.needs_frame());
	world.advance(0.0);
	assert_eq!(parts(&hits(&mut world, -0.65, 0.8)), ["body"]);
	assert!(!world.needs_frame(), "a pose that is held asks for nothing");

	// A clip that moves the same arm does not take it over.
	world.apply([Op::Play {
		node: FIGURE,
		play: Play::new("bob").once(),
	}]);
	run(&mut world, 1.1);
	assert_eq!(parts(&hits(&mut world, -0.65, 0.8)), ["body"]);

	world.release_model(FIGURE);
	assert!(world.needs_frame());
	world.advance(0.0);
	assert!(hits(&mut world, -0.65, 0.8).is_empty());
}

#[test]
fn a_host_reads_a_models_morph_targets_and_what_a_clip_makes_of_them() {
	let asset = Asset::from_slice(&fixture::rig()).unwrap();
	let targets = asset.morph_targets();
	assert_eq!(targets.len(), 2);
	assert_eq!((targets[0].name, targets[1].name), ("grow", "shrink"));
	assert!(targets.iter().all(|target| target.rest == 0.0));
	assert_eq!(asset.clip_weights("swell", 0.25), Some(vec![0.25, 0.0]));
	assert_eq!(asset.clip_weights("raise", 0.25), None, "it moves an arm");
	assert_eq!(asset.clip_weights("swelling", 0.25), None);
}

#[test]
fn a_morph_target_moves_what_hangs_from_a_part_or_something_else() {
	let part = |model: &Asset, name: &str| model.parts().position(|part| part.name == name);
	let reach = |model: &Asset, name: &str| model.morph_reach(part(model, name).unwrap());

	// Both shapes of the rig's head take each of its 24 corners out by half of
	// how far it is from the middle.
	let rig = Asset::from_slice(&fixture::rig()).unwrap();
	let all = 24.0 * 0.1 * std::f32::consts::SQRT_2;
	for (name, expected) in [
		("head", [all, 0.0]),
		("rig", [all, 0.0]),
		("hip", [0.0, all]),
	] {
		for reach in reach(&rig, name) {
			for (reach, expected) in reach.into_iter().zip(expected) {
				assert!((reach - expected).abs() < 1.0e-4, "{name}: {reach}");
			}
		}
	}

	// A skin goes with its joints, wherever its own node hangs. `tall` moves a
	// vertex by a tenth of how high it is, so the upper half does three quarters
	// and what is just below it a little more.
	let tube = Asset::from_slice(&fixture::character(8)).unwrap();
	let [above, below] = reach(&tube, "joint4")[1];
	let all = above + below;
	assert!((0.75..0.82).contains(&(above / all)), "{above} {below}");
	let [all_of_it, nothing] = reach(&tube, "joint0")[1];
	assert!((all_of_it - all).abs() < 0.01 && nothing == 0.0);
	assert_eq!(reach(&tube, "skin")[1], [0.0, all_of_it]);
}

#[test]
fn a_host_holds_morph_targets_until_it_lets_go() {
	let mut world = scene();
	// The head is 0.4 m wide at rest, and grows past x = 0.25.
	let grown = |world: &mut World| {
		world.advance(0.0);
		!hits(world, 0.25, 1.8).is_empty()
	};
	assert!(!world.shape_model(NodeId(99), [(0, 1.0)]));
	assert!(world.shape_model(FIGURE, [(0, 1.0), (7, 1.0)]));
	assert!(world.needs_frame());
	assert!(grown(&mut world));
	assert!(
		!world.needs_frame(),
		"a shape that is held asks for nothing"
	);

	// A clip that starts at 0 does not take the target over, and a weight that
	// is not a number changes nothing.
	world.apply([Op::Play {
		node: FIGURE,
		play: Play::new("swell"),
	}]);
	world.shape_model(FIGURE, [(0, f32::NAN)]);
	assert!(grown(&mut world));
	world.release_shapes(FIGURE);
	assert!(world.needs_frame());
	assert!(!grown(&mut world), "the clip has it again");

	// A target left out is the clip's, and a guest's own setting goes first.
	world.shape_model(FIGURE, [(1, 0.0)]);
	run(&mut world, 0.9);
	assert!(!hits(&mut world, 0.25, 1.8).is_empty());
	world.apply([Op::Stop {
		node: FIGURE,
		fade: 0.0,
	}]);
	world.shape_model(FIGURE, [(0, 1.0)]);
	world.apply([Op::SetMorphWeight {
		node: FIGURE,
		part: None,
		target: "grow".into(),
		weight: 0.0,
	}]);
	assert!(!grown(&mut world));
}

#[test]
fn letting_go_of_a_model_lets_go_of_its_shapes() {
	let mut world = scene();
	world.shape_model(FIGURE, [(0, 1.0)]);
	world.advance(0.0);
	world.release_model(FIGURE);
	world.advance(0.0);
	assert_eq!(hits(&mut world, 0.25, 1.8), [] as [Hit; 0]);
}

#[test]
fn another_model_stands_in_until_the_node_has_its_own_again() {
	let model = || Arc::new(Asset::from_slice(&fixture::rig()).unwrap());
	let (one, other) = (model(), model());
	let mut world = scene();
	let own = Arc::clone(world.model(FIGURE).unwrap());
	let is_raised = |world: &mut World| {
		world.advance(0.0);
		!hits(world, -0.65, 0.8).is_empty()
	};
	assert!(!world.swap_model(NodeId(99), &one), "there is no such node");
	world.apply([Op::SetPartVisible {
		node: FIGURE,
		part: "head".into(),
		visible: false,
	}]);
	raised(&mut world, 90.0);
	assert!(is_raised(&mut world));

	assert!(world.swap_model(FIGURE, &one));
	assert!(world.needs_frame());
	assert!(Arc::ptr_eq(world.model(FIGURE).unwrap(), &one));
	assert!(!is_raised(&mut world), "nobody holds the new one yet");
	let top = hits(&mut world, 0.0, 1.8);
	assert_eq!(top, [] as [Hit; 0], "its head is hidden like the other");

	raised(&mut world, 90.0);
	assert!(world.swap_model(FIGURE, &one), "it is that one already");
	assert!(is_raised(&mut world));
	assert!(!world.needs_frame());

	world.apply([Op::Play {
		node: FIGURE,
		play: Play::new("bob"),
	}]);
	assert!(world.swap_model(FIGURE, &other));
	world.advance(0.0);
	assert!(!world.needs_frame(), "its clip has stopped");

	raised(&mut world, 90.0);
	world.release_model(FIGURE);
	assert!(Arc::ptr_eq(world.model(FIGURE).unwrap(), &own));
	assert!(!is_raised(&mut world));
}

#[test]
fn something_takes_less_of_the_view_the_further_away_it_is() {
	let mut world = scene();
	let camera = |z: f32, fov_y: f32| Op::SetCamera {
		transform: Transform::from_translation(0.0, 0.0, z),
		fov_y,
		near: 0.1,
		far: 100.0,
	};
	let quarter = std::f32::consts::FRAC_PI_2;
	world.apply([camera(10.0, quarter)]);
	// At 10 m a right angle takes in 20 m.
	assert!((world.share_of_view(FIGURE, 2.0) - 0.1).abs() < 1.0e-5);
	world.apply([camera(-20.0, quarter)]);
	assert!((world.share_of_view(FIGURE, 2.0) - 0.05).abs() < 1.0e-5);
	world.apply([camera(-20.0, quarter / 2.0)]);
	assert!(world.share_of_view(FIGURE, 2.0) > 0.12);
	assert_eq!(world.share_of_view(NodeId(99), 2.0), 0.0);

	// A model twice as large is twice as high.
	let large = Transform {
		scale: [2.0; 3],
		..Transform::default()
	};
	world.apply([
		camera(10.0, quarter),
		Op::SetTransform {
			node: FIGURE,
			transform: large,
		},
	]);
	world.advance(0.0);
	assert!((world.share_of_view(FIGURE, 2.0) - 0.2).abs() < 1.0e-5);

	// Without perspective, distance does not count.
	let flat = |z: f32| Op::SetCameraMatrices {
		view: Mat4::from_translation(Vec3::Z * z).to_cols_array(),
		projection: Mat4::from_scale(Vec3::new(0.1, 0.1, 0.01)).to_cols_array(),
	};
	world.apply([flat(-10.0)]);
	let near = world.share_of_view(FIGURE, 2.0);
	world.apply([flat(-50.0)]);
	assert_eq!(world.share_of_view(FIGURE, 2.0), near);
	assert!((near - 0.2).abs() < 1.0e-5, "{near}");
}

#[test]
fn a_model_is_as_large_as_where_it_is_closest() {
	let mut world = scene();
	let mut share = |from: [f32; 3], to: Transform| {
		world.apply([
			Op::SetCamera {
				transform: Transform::from_translation(from[0], from[1], from[2]),
				fov_y: std::f32::consts::FRAC_PI_2,
				near: 0.1,
				far: 100.0,
			},
			Op::SetTransform {
				node: FIGURE,
				transform: to,
			},
		]);
		world.share_of_model(FIGURE, 2.0)
	};
	let here = Transform::IDENTITY;

	// 10 m before its feet, its middle, and its head, over it, and under it.
	for from in [
		[0.0, 0.0, 10.0],
		[0.0, 1.0, 10.0],
		[10.0, 2.0, 0.0],
		[0.0, 12.0, 0.0],
		[0.0, -10.0, 0.0],
	] {
		let share = share(from, here);
		assert!((share - 0.1).abs() < 1.0e-5, "{share} from {from:?}");
	}

	// It counts where it is now, before the scene goes on.
	let away = Transform::from_translation(0.0, 0.0, -10.0);
	assert!((share([0.0, 1.0, 10.0], away) - 0.05).abs() < 1.0e-5);
	let large = here.with_scale(2.0);
	assert!((share([0.0, 14.0, 0.0], large) - 0.2).abs() < 1.0e-5);
	assert_eq!(world.share_of_model(NodeId(99), 2.0), 0.0);
}

#[test]
fn step_keys_hold_and_loops_keep_asking_for_frames() {
	let mut world = scene();
	// Step interpolation: the rig jumps up 0.5 m at the clip's last key.
	world.apply([Op::Play {
		node: FIGURE,
		play: Play::new("bob").once(),
	}]);
	run(&mut world, 0.9);
	assert_eq!(parts(&hits(&mut world, 0.0, 0.1)), ["body"]);
	run(&mut world, 0.2);
	assert!(
		hits(&mut world, 0.0, 0.1).is_empty(),
		"the rig jumped to the last key"
	);
	world.apply([Op::Play {
		node: FIGURE,
		play: Play::new("bob"),
	}]);
	run(&mut world, 3.0);

	assert!(world.needs_frame(), "a loop never settles");
	assert_eq!(parts(&hits(&mut world, 0.0, 0.1)), ["body"]);
	world.apply([Op::Stop {
		node: FIGURE,
		fade: 0.0,
	}]);
	world.advance(0.0);
	assert_eq!(parts(&hits(&mut world, 0.0, 0.1)), ["body"]);
	assert!(!world.needs_frame());
}

#[test]
fn crossfades_blend_and_fading_stops_settle() {
	let mut world = scene();
	world.apply([Op::Play {
		node: FIGURE,
		play: Play::new("raise").once(),
	}]);
	run(&mut world, 1.0);
	world.take_events();
	// Fading into a clip that does not move the arm brings it back over 1 s.
	world.apply([Op::Play {
		node: FIGURE,
		play: Play::new("swell").fade(1.0),
	}]);
	run(&mut world, 0.5);
	assert!(world.needs_frame());
	run(&mut world, 0.6);

	world.apply([Op::Stop {
		node: FIGURE,
		fade: 0.5,
	}]);
	run(&mut world, 0.3);
	assert!(world.needs_frame());
	run(&mut world, 0.3);
	assert!(!world.needs_frame(), "the stop has faded out");
	assert!(hits(&mut world, -0.65, 0.8).is_empty(), "back at rest");
}

#[test]
fn morph_weights_change_the_shape() {
	let mut world = scene();
	// The head is 0.4 m wide; at x = 0.25 a ray misses it.
	assert_eq!(hits(&mut world, 0.25, 1.8), [] as [Hit; 0]);
	world.apply([Op::SetMorphWeight {
		node: FIGURE,
		part: None,
		target: "grow".into(),
		weight: 1.0,
	}]);
	world.advance(0.0);
	assert_eq!(parts(&hits(&mut world, 0.25, 1.8)), ["head"]);
	// The manual weight replaces what a clip sets for that target.
	world.apply([Op::Play {
		node: FIGURE,
		play: Play::new("swell"),
	}]);
	world.advance(0.0);
	assert_eq!(parts(&hits(&mut world, 0.25, 1.8)), ["head"]);

	world.apply([Op::SetMorphWeight {
		node: FIGURE,
		part: Some("head".into()),
		target: "grow".into(),
		weight: 0.0,
	}]);
	world.advance(0.0);
	assert_eq!(hits(&mut world, 0.25, 1.8), [] as [Hit; 0]);
	// Targets on other parts, and unknown targets, change nothing.
	world.apply([
		Op::SetMorphWeight {
			node: FIGURE,
			part: Some("body".into()),
			target: "grow".into(),
			weight: 1.0,
		},
		Op::SetMorphWeight {
			node: FIGURE,
			part: None,
			target: "missing".into(),
			weight: 1.0,
		},
	]);
	world.advance(0.0);
	assert_eq!(hits(&mut world, 0.25, 1.8), [] as [Hit; 0]);
}

#[test]
fn part_offsets_move_parts_and_ease_between_ticks() {
	let mut world = scene();
	// The head is a 0.4 m box from y = 1.6 to 2; the body stops at 1.6.
	assert_eq!(parts(&hits(&mut world, 0.0, 1.8)), ["head"]);
	world.apply([Op::SetPartOffset {
		node: FIGURE,
		part: "head".into(),
		offset: Transform::from_translation(1.0, 0.0, 0.0),
		seconds: 0.0,
	}]);
	world.advance(0.0);
	assert_eq!(hits(&mut world, 0.0, 1.8), [] as [Hit; 0]);
	assert_eq!(parts(&hits(&mut world, 1.0, 1.8)), ["head"]);
	assert!(!world.needs_frame());

	// Released over a second: halfway there after half of it, still asking
	// for frames, and home at the end, when it stops asking.
	world.apply([Op::SetPartOffset {
		node: FIGURE,
		part: "head".into(),
		offset: Transform::IDENTITY,
		seconds: 1.0,
	}]);
	run(&mut world, 0.5);
	assert!(world.needs_frame());
	assert_eq!(parts(&hits(&mut world, 0.5, 1.8)), ["head"]);
	assert_eq!(hits(&mut world, 0.0, 1.8), [] as [Hit; 0]);
	run(&mut world, 0.6);
	assert_eq!(parts(&hits(&mut world, 0.0, 1.8)), ["head"]);
	assert!(!world.needs_frame());
}

#[test]
fn part_offsets_bend_skins_and_ride_on_clips() {
	let mut world = scene();
	// Turning the arm joint 90° about z bends the body's top over, as the
	// `raise` clip does.
	assert_eq!(hits(&mut world, -0.65, 0.8), [] as [Hit; 0]);
	let half = std::f32::consts::FRAC_1_SQRT_2;
	world.apply([Op::SetPartOffset {
		node: FIGURE,
		part: "arm".into(),
		offset: Transform::IDENTITY.with_rotation([0.0, 0.0, half, half]),
		seconds: 0.0,
	}]);
	world.advance(0.0);
	assert_eq!(parts(&hits(&mut world, -0.65, 0.8)), ["body"]);

	// `nod` turns the head 45° about x, which lowers it to about y = 1.27;
	// the offset then moves it 1 m along its own x, which the turn keeps.
	world.apply([
		Op::Play {
			node: FIGURE,
			play: Play::new("nod").once(),
		},
		Op::SetPartOffset {
			node: FIGURE,
			part: "head".into(),
			offset: Transform::from_translation(1.0, 0.0, 0.0),
			seconds: 0.0,
		},
		// A part the model does not have changes nothing.
		Op::SetPartOffset {
			node: FIGURE,
			part: "tail".into(),
			offset: Transform::from_translation(5.0, 0.0, 0.0),
			seconds: 0.0,
		},
	]);
	run(&mut world, 1.1);
	assert_eq!(parts(&hits(&mut world, 1.0, 1.27)), ["head"]);
	assert_eq!(hits(&mut world, 0.0, 1.27), [] as [Hit; 0]);
	assert_eq!(hits(&mut world, 1.0, 1.8), [] as [Hit; 0]);
}

#[test]
fn a_part_the_model_has_can_be_changed_however_many_it_lacks_were() {
	let mut world = scene();
	let lacking = (0..2_000).map(|index| format!("lacking {index}"));
	world.apply(lacking.flat_map(|part| {
		[
			Op::SetPartVisible {
				node: FIGURE,
				part: part.clone(),
				visible: false,
			},
			Op::SetPartOffset {
				node: FIGURE,
				part,
				offset: Transform::from_translation(5.0, 0.0, 0.0),
				seconds: 0.0,
			},
		]
	}));
	world.apply([
		Op::SetPartVisible {
			node: FIGURE,
			part: "body".into(),
			visible: false,
		},
		Op::SetPartOffset {
			node: FIGURE,
			part: "head".into(),
			offset: Transform::from_translation(1.0, 0.0, 0.0),
			seconds: 0.0,
		},
	]);
	world.advance(0.0);
	assert_eq!(hits(&mut world, 0.0, 0.8), [] as [Hit; 0]);
	assert_eq!(parts(&hits(&mut world, 1.0, 1.8)), ["head"]);
}

#[test]
fn part_offsets_sent_before_the_model_loads_apply_when_it_does() {
	let mut world = World::new();
	world.apply([
		Op::LoadAsset {
			asset: RIG,
			path: "models/rig.glb".into(),
		},
		Op::Spawn {
			node: FIGURE,
			asset: Some(RIG),
			parent: None,
		},
		Op::SetPartOffset {
			node: FIGURE,
			part: "head".into(),
			offset: Transform::from_translation(1.0, 0.0, 0.0),
			seconds: 0.0,
		},
	]);
	world.take_loads();
	let asset = Asset::from_slice(&fixture::rig()).unwrap();
	world.asset_loaded(RIG, Ok(Arc::new(asset)));
	world.advance(0.0);
	world.take_events();
	assert_eq!(parts(&hits(&mut world, 1.0, 1.8)), ["head"]);
}

#[test]
fn attached_nodes_follow_their_part() {
	let mut world = scene();
	let cube = AssetId(2);
	let sword = NodeId(20);
	world.apply([
		Op::LoadAsset {
			asset: cube,
			path: "models/cube.glb".into(),
		},
		Op::Spawn {
			node: sword,
			asset: Some(cube),
			parent: None,
		},
		Op::SetTransform {
			node: sword,
			transform: Transform::IDENTITY.with_scale(0.2),
		},
		Op::Attach {
			node: sword,
			target: FIGURE,
			bone: "socket".into(),
		},
	]);
	world.asset_loaded(
		cube,
		Ok(Arc::new(
			Asset::from_slice(&fixture::unlit_cube([1.0; 4], false)).unwrap(),
		)),
	);
	world.advance(0.0);
	world.take_events();
	// The socket is at (0.5, 1); the cube is 0.2 m across around it.
	let hits = hits(&mut world, 0.55, 1.0);

	assert_eq!(hits.len(), 1);
	assert_eq!(hits[0].node, sword);
	assert_eq!(hits[0].part, "cube");
	world.apply([Op::SetTransform {
		node: FIGURE,
		transform: Transform::from_translation(3.0, 0.0, 0.0),
	}]);
	assert_eq!(self::hits(&mut world, 0.55, 1.0), [] as [Hit; 0]);
	assert_eq!(self::hits(&mut world, 3.55, 1.0)[0].node, sword);
	// Hiding the part hides what is attached to it.
	world.apply([Op::SetPartVisible {
		node: FIGURE,
		part: "socket".into(),
		visible: false,
	}]);
	assert_eq!(self::hits(&mut world, 3.55, 1.0), [] as [Hit; 0]);
}

#[test]
fn attaching_refuses_cycles_and_removing_takes_the_subtree() {
	let mut world = scene();
	world.apply([
		Op::Spawn {
			node: NodeId(1),
			asset: None,
			parent: None,
		},
		Op::Spawn {
			node: NodeId(2),
			asset: None,
			parent: Some(NodeId(1)),
		},
		Op::Spawn {
			node: NodeId(3),
			asset: None,
			parent: Some(NodeId(2)),
		},
		// Would put 1 under its own grandchild.
		Op::Attach {
			node: NodeId(1),
			target: NodeId(3),
			bone: String::new(),
		},
		Op::Attach {
			node: NodeId(1),
			target: NodeId(1),
			bone: String::new(),
		},
		// A duplicate id is ignored.
		Op::Spawn {
			node: NodeId(2),
			asset: None,
			parent: None,
		},
	]);
	world.advance(0.0);
	assert_eq!(world.node_count(), 4);
	world.apply([Op::Remove { node: NodeId(1) }]);
	assert_eq!(world.node_count(), 1);
	world.apply([Op::Attach {
		node: FIGURE,
		target: NodeId(3),
		bone: "socket".into(),
	}]);
	world.advance(0.0);

	assert_eq!(world.node_count(), 1);
}

#[test]
fn scenes_hold_a_bounded_number_of_nodes_and_events() {
	let mut world = World::new();
	let spawns: Vec<Op> = (0..MAX_NODES as u32 + 10)
		.map(|id| Op::Spawn {
			node: NodeId(id),
			asset: None,
			parent: None,
		})
		.collect();
	world.apply(spawns);
	assert_eq!(world.node_count(), MAX_NODES);

	let raycasts: Vec<Op> = (0..MAX_PENDING_EVENTS as u32 + 5)
		.map(|request| Op::Raycast {
			request: RequestId(request),
			origin: [0.0; 3],
			direction: [0.0, 0.0, -1.0],
			max_distance: 1.0,
		})
		.collect();
	world.apply(raycasts);
	let events = world.take_events();
	assert_eq!(events.len(), MAX_PENDING_EVENTS);
	assert_eq!(world.dropped_events(), 5);
	assert!(
		matches!(events.last(), Some(Event::RaycastHits { request, .. }) if request.0 as usize == MAX_PENDING_EVENTS + 4)
	);
}

#[test]
fn screen_raycasts_go_through_the_camera() {
	let mut world = scene();
	world.apply([Op::SetCamera {
		transform: Transform::from_translation(0.0, 1.0, 5.0),
		fov_y: 0.8,
		near: 0.1,
		far: 100.0,
	}]);
	world.set_aspect(1.0);
	world.apply([
		Op::RaycastScreen {
			request: RequestId(7),
			x: 0.5,
			y: 0.5,
		},
		Op::RaycastScreen {
			request: RequestId(8),
			x: 0.0,
			y: 0.0,
		},
	]);
	let events = world.take_events();
	let Event::RaycastHits { request, hits } = &events[0] else {
		panic!("{events:?}")
	};
	assert_eq!(*request, RequestId(7));

	assert_eq!(parts(hits), ["body"]);
	// The ray starts on the near plane, 0.1 m in front of the camera.
	assert!((hits[0].distance - 4.7).abs() < 1.0e-3, "{:?}", hits[0]);
	assert_eq!(
		events[1],
		Event::RaycastHits {
			request: RequestId(8),
			hits: Vec::new(),
		}
	);
}

#[test]
fn operations_on_missing_nodes_are_ignored() {
	let mut world = World::new();
	world.apply([
		Op::SetTransform {
			node: NodeId(5),
			transform: Transform::IDENTITY,
		},
		Op::Play {
			node: NodeId(5),
			play: Play::new("idle"),
		},
		Op::SetMaterial {
			node: NodeId(5),
			part: None,
			material: MaterialOverride::default(),
		},
		Op::Remove { node: NodeId(5) },
		Op::UnloadAsset { asset: AssetId(9) },
	]);
	world.advance(0.0);
	assert_eq!(world.node_count(), 0);
	assert_eq!(world.take_events(), [] as [Event; 0]);
}
