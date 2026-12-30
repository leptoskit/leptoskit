//! The settings for shade where things are close together.

/// Shade where things are close together: under a foot, beneath a basket, in the
/// folds of clothes. Without it, whatever stands in the shade seems to float.
///
/// What's close to a surface keeps some of the sky's light from it, and of the light
/// that a room or a street gives back. A shiny surface doesn't mirror the sky where
/// something close is in the way. It has nothing to do with the sun, whose
/// shadows [`Op::SetShadows`](crate::Op::SetShadows) draws, apart from
/// [`sun`](Self::sun).
///
/// It needs [`AntiAliasing::OverTime`](crate::AntiAliasing::OverTime), which mixes
/// what several frames find, and a camera with perspective. Scenes in a toon or a
/// print style go without it, and so do pictures that are drawn in another way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ContactShadows {
	/// How close something has to be to shade a surface from the sky, in metres.
	pub sky: f32,
	/// How far each surface looks toward the sun for something in between, in metres.
	/// That finds the shadows that are too small for a shadow map, right where a
	/// thing touches the ground. With 0, nothing looks.
	pub sun: f32,
}

impl ContactShadows {
	/// For people and what they hold: half a metre around, and 20 cm toward the sun.
	#[must_use]
	pub const fn natural() -> Self {
		Self { sky: 0.5, sun: 0.2 }
	}
}

impl Default for ContactShadows {
	/// [`ContactShadows::natural`].
	fn default() -> Self {
		Self::natural()
	}
}
