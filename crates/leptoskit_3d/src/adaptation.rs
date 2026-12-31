//! The settings for an exposure that follows the light, as an eye does.

/// Exposure that follows the light: under a roof or inside a house, the picture
/// opens up as an eye does, and closes again outside.
///
/// The exposure that the scene sets, with [`Sky::ev100`](crate::Sky::ev100) or
/// [`Op::SetExposure`](crate::Op::SetExposure), stays the one that everything starts
/// from. A meter looks at the middle of each picture before its tone curve. It leaves
/// out the darkest and the brightest fifth, so neither the sun nor a small lamp counts
/// for much. While what it finds is within [`band`](Self::band), the picture is exactly
/// the one without this. Outside of it, the exposure follows.
///
/// All of it is counted in stops. Each doubles the light. Brightness is counted from
/// middle grey, which is 0.18 with the scene's own exposure.
///
/// The first picture, and the first after a cut, is shown as its own light asks for.
/// A camera that turns, moves, or zooms far in one frame makes a cut, and so does
/// [`Renderer::cut`](crate::Renderer::cut).
///
/// It needs one view that fills the target, and a background that hides all behind it.
/// Pictures in a print style go without it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Adaptation {
	/// How dark and how bright the middle of the picture may be before anything
	/// changes. What an open view reads belongs inside.
	pub band: [f32; 2],
	/// How much of what lies outside the band is made up for, from 0 to 1. With less
	/// than 1, shade still looks like shade.
	pub follow: f32,
	/// The most stops that it changes: how far down, and how far up.
	pub limits: [f32; 2],
	/// How many seconds it takes to open up in the dark: 95% of the way.
	pub opening: f32,
	/// How many seconds it takes to close again in the light.
	pub closing: f32,
	/// A place in the world to look at besides the middle of the picture, such as the
	/// face of the person it is about. It counts while it is in the picture and close:
	/// in full where a metre fills half of the picture's height, and not at all where
	/// it fills a quarter.
	pub point: Option<[f32; 3]>,
	/// How much [`point`](Self::point) counts, from 0 to 1. The middle has the rest.
	pub point_share: f32,
}

impl Adaptation {
	/// An open view at any hour stays as it is, a face under a roof can be seen, and
	/// a room by day is dim. It opens in a second and a half, and closes in less than
	/// half of one.
	#[must_use]
	pub const fn natural() -> Self {
		Self {
			band: [-1.5, 1.5],
			follow: 0.8,
			limits: [-0.5, 5.0],
			opening: 1.5,
			closing: 0.4,
			point: None,
			point_share: 0.5,
		}
	}
}

impl Default for Adaptation {
	/// [`Adaptation::natural`].
	fn default() -> Self {
		Self::natural()
	}
}
