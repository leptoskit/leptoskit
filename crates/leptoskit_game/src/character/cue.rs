//! What to play next, and how to get there.

use std::borrow::Cow;

/// Seconds a change of motion takes unless the cue says otherwise.
const FADE: f32 = 0.25;

/// A motion to play, by name, and how to change to it. A name alone is a cue
/// too.
///
/// ```
/// use leptoskit_game::Cue;
///
/// let brisk = Cue::new("walk").speed(1.2).over(0.4).from(0.5);
/// let plain: Cue = "walk".into();
/// # let _ = (brisk, plain);
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
	pub(super) motion: Cow<'static, str>,
	pub(super) speed: f32,
	pub(super) fade: f32,
	pub(super) phase: f32,
	pub(super) again: bool,
}

impl Cue {
	/// The motion called `motion` from its start, at its own speed, changed to
	/// over a quarter of a second.
	#[must_use]
	pub fn new(motion: impl Into<Cow<'static, str>>) -> Self {
		Self {
			motion: motion.into(),
			speed: 1.0,
			fade: FADE,
			phase: 0.0,
			again: false,
		}
	}

	/// Plays `speed` times as fast. A motion that travels takes `speed` times
	/// as many steps over the same ground.
	#[must_use]
	pub const fn speed(mut self, speed: f32) -> Self {
		self.speed = speed;
		self
	}

	/// Changes to the motion over `seconds`. Zero cuts to it.
	///
	/// Between a fifth and half a second suits people. Much longer, and a limb
	/// can pass through poses that neither motion has.
	#[must_use]
	pub const fn over(mut self, seconds: f32) -> Self {
		self.fade = seconds;
		self
	}

	/// Starts part of the way in: `0` is the motion's start and `1` its end. A
	/// crowd that starts at different phases does not march in step, and a run
	/// that starts at the walk's [`phase`](super::Character::phase) keeps its
	/// feet.
	#[must_use]
	pub const fn from(mut self, phase: f32) -> Self {
		self.phase = phase;
		self
	}

	/// Starts the motion over when it is the one that plays already.
	/// Otherwise asking for it again changes only its speed.
	#[must_use]
	pub const fn again(mut self) -> Self {
		self.again = true;
		self
	}
}

impl From<&'static str> for Cue {
	fn from(motion: &'static str) -> Self {
		Self::new(motion)
	}
}

impl From<String> for Cue {
	fn from(motion: String) -> Self {
		Self::new(motion)
	}
}
