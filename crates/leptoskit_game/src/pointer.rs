//! [`Pointer`]: the mouse of a game that turns with it, held in the window and
//! read by how far it moves.

use glam::Vec2;

/// The mouse pointer, which a game can hold in its window to turn a camera with
/// the mouse. Nothing then stops the mouse, such as the edge of the window, and
/// the pointer is not drawn.
///
/// Every game in a [`GameWindow`](crate::GameWindow) or a `GameCanvas` has one
/// in its world.
///
/// ```
/// use leptoskit_game::GameApp;
/// use leptoskit_game::Pointer;
/// use leptoskit_game::Stage;
/// use leptoskit_game::glam::Vec2;
///
/// struct Look {
/// 	yaw: f32,
/// 	pitch: f32,
/// }
///
/// let mut app = GameApp::new();
/// app.insert_resource(Look { yaw: 0.0, pitch: 0.0 });
/// app.add_fn(Stage::Update, "look around", |world| {
/// 	let moved = world.get::<Pointer>().map_or(Vec2::ZERO, Pointer::motion);
/// 	let look = world.get_mut::<Look>().unwrap();
/// 	look.yaw -= moved.x * 0.002;
/// 	look.pitch = (look.pitch - moved.y * 0.002).clamp(-1.5, 1.5);
/// });
/// ```
///
/// # When it is held
///
/// [`Self::capture`] asks for it. A desktop window takes it as soon as the
/// window is the one in front. A browser wants the player to click first, so
/// call it when they click the canvas or a button that starts the game. Called
/// before that, it waits for a click on the canvas or for the next call.
///
/// The player can always have it back: Escape lets go of it, and so does going
/// to another window. That press of Escape does nothing else, as in a browser,
/// so the game does not hear of it. [`Self::is_captured`] is then `false`, which
/// is the moment to pause or to open a menu, and it stays so until the game asks
/// again.
///
/// While it is held, a click is the game's wherever the pointer was: no control
/// of the interface over the game takes it.
#[derive(Debug, Default)]
pub struct Pointer {
	/// How often the game has asked for it since anyone let go of it.
	requests: u32,
	captured: bool,
	/// What the mouse did since the last frame began.
	arriving: Vec2,
	motion: Vec2,
	/// What no fixed step has read yet. A frame may run none.
	unstepped: Vec2,
}

impl Pointer {
	/// Asks for the pointer. [`Self::is_captured`] says when the game has it.
	pub const fn capture(&mut self) {
		self.requests = self.requests.saturating_add(1);
	}

	/// Gives the pointer back, from the end of this frame.
	pub const fn release(&mut self) {
		self.requests = 0;
	}

	/// Whether the game has the pointer.
	#[must_use]
	pub const fn is_captured(&self) -> bool {
		self.captured
	}

	/// How far the mouse has moved, right and down, while the pointer was held.
	///
	/// In [`Stage::FixedUpdate`](crate::Stage::FixedUpdate) it is what no step
	/// has seen yet, and in the other stages what came since the last frame. So
	/// either can turn a camera, whatever the frame rate.
	///
	/// It is in the mouse's own units, each about a pixel. Windows, Linux, and
	/// Chromium leave out the system's pointer speed and acceleration. macOS,
	/// Firefox, and Safari have them in it. Offer a setting for how fast it turns.
	#[must_use]
	pub const fn motion(&self) -> Vec2 {
		self.motion
	}

	/// Starts a frame with what the mouse did since the last one.
	pub(crate) fn begin_frame(&mut self) {
		self.motion = std::mem::take(&mut self.arriving);
		self.unstepped += self.motion;
	}

	/// Shows the fixed step about to run what none has read.
	pub(crate) const fn before_step(&mut self) {
		std::mem::swap(&mut self.motion, &mut self.unstepped);
	}

	/// Shows the frame its own again.
	pub(crate) fn after_step(&mut self) {
		self.motion = std::mem::take(&mut self.unstepped);
	}
}

/// What a host tells it.
#[cfg_attr(
	not(any(
		all(
			feature = "window",
			any(target_os = "linux", target_os = "macos", windows)
		),
		all(feature = "web", target_arch = "wasm32")
	)),
	allow(dead_code)
)]
impl Pointer {
	pub(crate) const fn is_wanted(&self) -> bool {
		self.requests > 0
	}

	#[cfg(all(feature = "web", target_arch = "wasm32"))]
	pub(crate) const fn requests(&self) -> u32 {
		self.requests
	}

	/// The mouse moved, right and down. What it does while the pointer is free is
	/// not the game's.
	pub(crate) fn moved(&mut self, by: Vec2) {
		if self.captured {
			self.arriving += by;
		}
	}

	/// The host holds it for the game now.
	pub(crate) const fn hold(&mut self) {
		self.captured = true;
	}

	/// The host has let go of it, because the game asked or the player did. What
	/// the mouse did before is not for the next time it is held.
	pub(crate) fn let_go(&mut self) {
		*self = Self::default();
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::ecs::GameApp;
	use crate::ecs::Stage;
	use crate::world::World;

	/// What the two kinds of system have turned by.
	#[derive(Default)]
	struct Turned {
		in_frames: Vec2,
		in_steps: Vec2,
	}

	fn held() -> Pointer {
		let mut pointer = Pointer::default();
		pointer.capture();
		pointer.hold();
		pointer
	}

	#[test]
	fn frames_and_fixed_steps_each_read_every_move_once() {
		let read = |world: &World| world.get::<Pointer>().unwrap().motion();
		let mut app = GameApp::new();
		app.insert_resource(held());
		app.insert_resource(Turned::default());
		app.add_fn(Stage::Update, "turn", move |world| {
			let moved = read(world);
			world.get_mut::<Turned>().unwrap().in_frames += moved;
		});
		app.add_fn(Stage::FixedUpdate, "turn", move |world| {
			let moved = read(world);
			world.get_mut::<Turned>().unwrap().in_steps += moved;
		});
		let mut moved = Vec2::ZERO;

		// Frames without a step, with one, and with three.
		for seconds in [0.004, 0.004, 0.004, 0.02, 0.05, 0.004] {
			let by = Vec2::new(3.0, -1.0);
			let pointer = app.world_mut().get_mut::<Pointer>().unwrap();
			pointer.moved(by);
			pointer.moved(by);
			moved += by * 2.0;
			app.update(seconds);
			assert_eq!(app.world().get::<Turned>().unwrap().in_frames, moved);
		}

		app.update(0.02);
		let turned = app.world().get::<Turned>().unwrap();
		assert_eq!((turned.in_frames, turned.in_steps), (moved, moved));
	}

	#[test]
	fn only_a_mouse_that_is_held_moves_the_game() {
		let mut pointer = Pointer::default();
		pointer.moved(Vec2::ONE);
		pointer.capture();
		pointer.moved(Vec2::ONE);
		pointer.begin_frame();
		assert_eq!(pointer.motion(), Vec2::ZERO, "it is only asked for");

		pointer.hold();
		pointer.moved(Vec2::ONE);
		pointer.let_go();
		pointer.begin_frame();
		pointer.before_step();
		assert_eq!(pointer.motion(), Vec2::ZERO, "the player has it back");
		assert!(!pointer.is_wanted() && !pointer.is_captured());
	}
}
