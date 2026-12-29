//! Characters allocate nothing once they run, whatever they are told to play.
#![allow(unsafe_code)]

#[path = "support/figure.rs"]
mod figure;

use std::alloc::GlobalAlloc;
use std::alloc::Layout;
use std::alloc::System;
use std::sync::Arc;

use counters::ALLOCATIONS;
use counters::COUNTING;
use glam::Vec3;
use leptoskit_game::Body;
use leptoskit_game::Character;
use leptoskit_game::CharacterPlugin;
use leptoskit_game::Collider;
use leptoskit_game::Cue;
use leptoskit_game::GameApp;
use leptoskit_game::Hand;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Reach;
use leptoskit_game::Touch;
use leptoskit_game::Transform3d;

struct CountingAllocator;

mod counters {
	use std::cell::Cell;

	thread_local! {
		pub(super) static COUNTING: Cell<bool> = const { Cell::new(false) };
		pub(super) static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
	}
}

fn count() {
	if COUNTING.try_with(std::cell::Cell::get).unwrap_or(false) {
		let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
	}
}

// SAFETY: All operations delegate to System with unchanged arguments.
// The extra bookkeeping uses non-allocating thread-local Cells.
unsafe impl GlobalAlloc for CountingAllocator {
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		count();
		// SAFETY: Forward the caller's allocation contract unchanged.
		unsafe { System.alloc(layout) }
	}

	unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
		// SAFETY: Forward the original pointer and layout to the same
		// allocator.
		unsafe { System.dealloc(pointer, layout) }
	}

	unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
		count();
		// SAFETY: Forward the caller's reallocation contract unchanged.
		unsafe { System.realloc(pointer, layout, size) }
	}
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

/// Something ahead of the right hand, and its radius.
const AHEAD: Vec3 = Vec3::new(-0.2, 1.2, 0.35);
const HANDLE: f32 = 0.02;
/// The same for the left hand, which is on it for so many frames and then not.
const BESIDE: Vec3 = Vec3::new(0.2, 1.2, 0.35);
const HOLDS: usize = 45;

/// Has a left hand on its way to something, or back, most of the time.
fn reach_or_let_go(character: &mut Character, place: &Transform3d, frame: usize) {
	if (frame / HOLDS).is_multiple_of(2) {
		character.reach_for(Hand::Left, place.translation + place.rotation * BESIDE);
	} else {
		character.let_go(Hand::Left);
	}
}

/// The allocations of `frames` frames, in which each of `people` changes motion
/// every ten, and has one hand on something and the other on its way to or from
/// something that moves.
fn allocations(people: usize, frames: usize) -> usize {
	let body = Arc::new(Body::new(&figure::labelled(1.0)).unwrap());
	let motions = Arc::new(
		Motions::new()
			.with(&body, &Motion::new("stand"))
			.and_then(|motions| motions.with(&body, &Motion::new("walk").between(1.0, 2.0)))
			.unwrap(),
	);
	let mut app = GameApp::new();
	app.add_plugin(CharacterPlugin);
	let floor = Transform3d::from_xyz(0.0, -0.5, 0.0);
	app.world_mut()
		.spawn((floor, Collider::cuboid(Vec3::new(50.0, 0.5, 50.0))));

	for _ in 0..people {
		let mut character = Character::new(&body, &motions).playing("stand");
		character.look_at(Vec3::new(1.0, 1.5, 3.0));
		let collider = Collider::capsule(0.3, 0.5);
		let person = app
			.world_mut()
			.spawn((Transform3d::IDENTITY, collider, character));
		let handle = Touch::at(person).offset(AHEAD).grip(HANDLE);

		if let Some(character) = app.world_mut().get_component_mut::<Character>(person) {
			character.reach_for(Hand::Right, handle);
		}
	}

	let mut run = |frames: usize| {
		for frame in 0..frames {
			let motion = if frame / 10 % 2 == 0 { "walk" } else { "stand" };
			app.world_mut()
				.for_each::<(&mut Character, &mut Transform3d)>(|(character, place)| {
					character.play(Cue::new(motion).over(0.3));

					reach_or_let_go(character, place, frame);
					*place = character.stride(1.0 / 60.0).from_place(place);
				});
			app.step_fixed();
		}
	};

	// The first change of motion, and the first few metres, make room for all
	// that follow.
	run(600);
	ALLOCATIONS.set(0);
	COUNTING.set(true);
	run(frames);
	COUNTING.set(false);
	app.world_mut().for_each::<&mut Character>(|character| {
		assert_eq!(character.hand(Hand::Right), Reach::There);
	});

	ALLOCATIONS.get()
}

#[test]
fn a_running_character_allocates_nothing() {
	// The schedule allocates a little every frame, with or without characters.
	let empty = allocations(0, 600);
	assert_eq!(allocations(30, 600), empty);
}
