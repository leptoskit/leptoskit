//! The edit that brings a failed size check back to its target. Every candidate is
//! built and measured the way the check measures before it is offered, so advice that
//! is given has already passed, and when nothing passes the advice says so.
use crate::{
	kernel, package,
	recipe::{MAX_METRES, Profile, Resolved, Revolve, SizeCheck},
};

const AXES: [&str; 3] = ["x", "y", "z"];
/// A value is offered with the fewest decimals that still pass, within these.
const DECIMALS: std::ops::RangeInclusive<usize> = 3..=9;
const STEPS: usize = 16;

/// The one number of a profile that moves a size.
#[derive(Clone, Copy, PartialEq)]
enum Knob {
	/// `halfSizeM` of an axis, in metres.
	HalfSize(usize),
	/// A factor on every `radiusM` of a level.
	Radius,
	/// A factor on every `heightM` of a level.
	Height,
}

/// A knob value that passed, as it would be typed, and the sizes it gives.
struct Found {
	value: f64,
	decimals: usize,
	size_mm: [f64; 3],
}

fn written(value: f64, decimals: usize) -> Option<f64> {
	format!("{value:.decimals$}").parse().ok()
}

fn size_mm(shape: &Revolve, level: usize) -> [f64; 3] {
	package::size_mm(kernel::bounds(shape.points(level)))
}

impl Knob {
	fn of(shape: &Revolve, axis: usize) -> Self {
		match (&shape.profile, axis) {
			(Profile::Superellipse(_), axis) => Self::HalfSize(axis),
			(Profile::Rows(_), 1) => Self::Height,
			(Profile::Rows(_), _) => Self::Radius,
		}
	}

	fn moves(self, axis: usize) -> bool {
		match self {
			Self::HalfSize(own) => own == axis,
			Self::Radius => axis != 1,
			Self::Height => axis == 1,
		}
	}

	fn start(self, shape: &Revolve) -> f64 {
		match (&shape.profile, self) {
			(Profile::Superellipse(solid), Self::HalfSize(axis)) => solid.half_size_m[axis],
			_ => 1.,
		}
	}

	fn field(self) -> String {
		match self {
			Self::HalfSize(axis) => format!("`profile.halfSizeM[{axis}]`"),
			Self::Radius => "a factor on `radiusM`".into(),
			Self::Height => "a factor on `heightM`".into(),
		}
	}

	// The shape as it would be after the advice, typed with `decimals` decimals. None
	// when the advice would leave the ranges that a recipe allows.
	fn turned(self, shape: &Revolve, level: usize, value: f64, decimals: usize) -> Option<Revolve> {
		let value = written(value, decimals)?;
		let mut shape = shape.clone();

		match (&mut shape.profile, self) {
			(Profile::Superellipse(solid), Self::HalfSize(axis)) => {
				solid.half_size_m[axis] = value;
				(value > 0. && value <= MAX_METRES).then_some(shape)
			}
			(Profile::Rows(rings), Self::Radius | Self::Height) => {
				for row in &mut rings.levels[level].rows {
					let number = if self == Self::Radius {
						&mut row.radius_m
					} else {
						&mut row.height_m
					};
					*number = written(*number * value, decimals)?;

					if number.abs() > MAX_METRES {
						return None;
					}
				}

				(value > 0.).then_some(shape)
			}
			_ => None,
		}
	}

	// A secant walk on the real builder. Most sizes are proportional to their knob and
	// land on the first step; the rest are close to a line and land on the next.
	fn solve(
		self,
		(shape, level): (&Revolve, usize),
		axis: usize,
		check: SizeCheck,
		from: f64,
	) -> Option<Found> {
		let target = check.target[axis];
		let (mut behind, mut size_behind) = (self.start(shape), from);
		let mut value = behind * target / from;

		for _ in 0..STEPS {
			if !(value.is_finite() && value > 0.) {
				return None;
			}

			for decimals in DECIMALS {
				let Some(shape) = self.turned(shape, level, value, decimals) else {
					continue;
				};
				let size_mm = size_mm(&shape, level);

				if (size_mm[axis] - target).abs() <= check.tolerance {
					return Some(Found {
						value: written(value, decimals)?,
						decimals,
						size_mm,
					});
				}
			}

			let size = size_mm(&self.turned(shape, level, value, 15)?, level)[axis];

			if size == size_behind {
				return None;
			}

			let next = value + (target - size) * (value - behind) / (size - size_behind);
			(behind, size_behind, value) = (value, size, next);
		}

		None
	}
}

/// What to change so that `part` meets its size check on `axis`, its worst axis.
pub fn rescale(part: &Resolved, check: SizeCheck, measured: [f64; 3], axis: usize) -> String {
	let (level, step) = (part.node.level, &part.node.mesh);
	let Some(shape) = part.shape.revolve() else {
		return format!(
			"the size of step `{step}` follows from its traces: correct `cameraDistanceM` or the \
			 traces if it is wrong, or the target of `checks.sizeMm` if it is right"
		);
	};
	let knob = Knob::of(shape, axis);
	let within = |axis: usize, size: f64| (size - check.target[axis]).abs() <= check.tolerance;
	let none = |why: String| {
		format!(
			"no value of {} satisfies `checks.sizeMm` of `{}`: {why}",
			knob.field(),
			part.output.file
		)
	};
	let Some(found) = knob.solve((shape, level), axis, check, measured[axis]) else {
		return none(format!(
			"the {} size cannot reach {} mm within {} mm that way. Change another field of \
			 step `{step}` that moves it, or the target or tolerance",
			AXES[axis], check.target[axis], check.tolerance
		));
	};

	// One knob can move two axes, and may have to stand in two places to please both.
	let clash = (0..3)
		.find(|&other| other != axis && knob.moves(other) && !within(other, found.size_mm[other]));

	if let Some(other) = clash {
		let wanted = knob
			.solve((shape, level), other, check, measured[other])
			.map_or_else(
				|| "a value that does not exist".into(),
				|f| f.value.to_string(),
			);
		return none(format!(
			"{} needs {} and {} needs {wanted}. Change the shape so that both can hold, or \
			 the target",
			AXES[axis], found.value, AXES[other]
		));
	}

	let Found {
		value, decimals, ..
	} = found;

	match knob {
		Knob::HalfSize(axis) => {
			format!("set `profile.halfSizeM[{axis}]` of step `{step}` to {value:.decimals$}")
		}
		Knob::Radius | Knob::Height => format!(
			"multiply every `{}` in level {level} of step `{step}` by {value:.decimals$} and \
			 write each product to {decimals} decimals",
			if knob == Knob::Radius {
				"radiusM"
			} else {
				"heightM"
			},
		),
	}
}
