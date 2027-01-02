//! Steady-state audio mixing and cached material impact playback perform zero
//! heap allocations per frame.
#![allow(unsafe_code)]

use std::alloc::GlobalAlloc;
use std::alloc::Layout;
use std::alloc::System;

use counters::ALLOCATIONS;
use counters::COUNTING;
use glam::Vec3;
use leptoskit_game::AudioClip;
use leptoskit_game::AudioMixer;
use leptoskit_game::ImpactMaterial;
use leptoskit_game::ImpactStrength;
use leptoskit_game::SpatialAudioSource;
use leptoskit_game::World;

struct CountingAllocator;

#[cfg_attr(
	target_os = "android",
	expect(
		clippy::missing_const_for_thread_local,
		reason = "Android fallback TLS: rust-clippy#13422"
	)
)]
mod counters {
	use std::cell::Cell;

	thread_local! {
		pub(super) static COUNTING: Cell<bool> = const { Cell::new(false) };
		pub(super) static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
	}
}

fn record_alloc() {
	if COUNTING.try_with(std::cell::Cell::get).unwrap_or(false) {
		let _ = ALLOCATIONS.try_with(|count| count.set(count.get() + 1));
	}
}

// SAFETY: Delegates directly to `System` with unchanged pointers and layouts;
// bookkeeping touches only non-allocating thread-local `Cell`s.
unsafe impl GlobalAlloc for CountingAllocator {
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		record_alloc();
		// SAFETY: Forward caller contract unchanged.
		unsafe { System.alloc(layout) }
	}

	unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
		// SAFETY: Forward caller contract unchanged.
		unsafe { System.dealloc(pointer, layout) }
	}

	unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
		record_alloc();
		// SAFETY: Forward caller contract unchanged.
		unsafe { System.realloc(pointer, layout, size) }
	}
}

#[global_allocator]
static ALLOCATOR: CountingAllocator = CountingAllocator;

#[test]
fn steady_state_impact_playback_and_mixing_allocate_zero_bytes() {
	let mut mixer = AudioMixer::new(48_000);
	mixer.prewarm_impacts();

	let tone = mixer.add_clip(AudioClip::sine(440.0, 1.0, 48_000));
	let mut world = World::new();
	world.spawn((SpatialAudioSource::new(tone)
		.at(Vec3::new(2.0, 0.0, -1.0))
		.looping(true),));

	let mut stereo = vec![0.0_f32; 800 * 2]; // 16.67 ms frame at 48 kHz
	// Warm up world scratch buffers once.
	mixer.mix_world_into(&mut world, &mut stereo);

	ALLOCATIONS.set(0);
	COUNTING.set(true);

	for frame in 0..120 {
		let mat_a = ImpactMaterial::ALL[frame % ImpactMaterial::ALL.len()];
		let mat_b = ImpactMaterial::ALL[(frame * 3 + 1) % ImpactMaterial::ALL.len()];
		let strength = match frame % 3 {
			0 => ImpactStrength::LIGHT,
			1 => ImpactStrength::MEDIUM,
			_ => ImpactStrength::HARD,
		};
		let pos = Vec3::new((frame % 7) as f32 - 3.0, 0.5, -2.0);
		mixer.play_impact(mat_a, mat_b, strength, pos);
		mixer.mix_world_into(&mut world, &mut stereo);
	}

	COUNTING.set(false);
	assert_eq!(
		ALLOCATIONS.get(),
		0,
		"steady-state impact triggers and world audio mixing must perform zero heap allocations"
	);
}
