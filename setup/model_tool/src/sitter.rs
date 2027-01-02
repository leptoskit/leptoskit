//! A made-up person to fit: a head of bumps on a ball, twelve ways in which such heads
//! differ, and what four cameras see of one whose numbers are known. Nobody's face is in
//! it, so it needs no rights, and because the answer is known a fit can be held to it.
//!
//! The seven numbers of every camera differ from what the traces declare, every traced
//! place is up to a quarter of a pixel off, and the truth has a part that the basis cannot
//! reach. So a fit has something to find, something to forgive, and something to leave to
//! the warp.
use crate::{
	basis::{Basis, Parts},
	bvh::Tree,
	kernel::{self, Mesh},
	lens::{Lens, Stand},
	strict::Fault,
	trace::{Traces, View},
};
use glam::{DVec2, DVec3, Vec3};
use libm::{atan2, cos, exp, floor, sin, sqrt};
use std::{
	collections::BTreeMap,
	f64::consts::{PI, TAU},
};

/// Columns and rows of the head that the measurement uses: 20,000 points.
pub const FULL: [usize; 2] = [198, 102];
/// Of the one that tests and Wasm use: 2,576 points.
pub const SMALL: [usize; 2] = [66, 40];
pub const BASIS_FILE: &str = "sitter.basis";
pub const TRACES_FILE: &str = "sitter.traces.json";

const HALF_M: [f64; 3] = [0.075, 0.115, 0.095];
const SIDE_PX: u32 = 1600;
const OUTLINE: usize = 256;
/// Traced places are this far off at most, in pixels along each axis.
const SHAKE_PX: f64 = 0.25;
/// A mark that the surface turns away from the eye more than this is not traced.
const GRAZING: f32 = 0.12;
/// How many standard deviations of each mode the sitter is.
pub const AMOUNTS: [f64; 12] = [
	1.4, -0.9, 1.1, 1.7, -1.3, 0.8, -1.6, 0.6, 1.2, -0.7, 0.9, -1.5,
];
/// The farthest that one standard deviation of each mode moves a point.
const PEAK_M: [f64; 12] = [
	0.0032, 0.0034, 0.003, 0.003, 0.0026, 0.0016, 0.0018, 0.002, 0.0016, 0.0024, 0.0016, 0.0036,
];

const EYE: [f64; 3] = [0.33, 0.12, 0.93];
const EAR: [f64; 3] = [1., 0.02, -0.05];
const LIPS: [f64; 3] = [0., -0.42, 0.91];
const NOSE: [f64; 3] = [0., -0.05, 1.];
const CHIN: [f64; 3] = [0., -0.8, 0.6];
/// The jaw is what is below this, and its pins let go over `LET_GO` above it.
const JAW_TOP: f64 = -0.62;
const EYE_REACH: f64 = 0.13;
const EAR_REACH: f64 = 0.2;
const LET_GO: f64 = 0.22;

/// A push that is greatest at one place on the ball and dies away around it.
type Push = ([f64; 3], f64, [f64; 3]);

const FEATURES: [Push; 14] = [
	(NOSE, 0.13, [0., -0.002, 0.021]),
	([0., 0.15, 1.], 0.11, [0., 0., 0.008]),
	([0.3, 0.3, 0.9], 0.17, [0., 0., 0.005]),
	([-0.3, 0.3, 0.9], 0.17, [0., 0., 0.005]),
	(EYE, 0.13, [0., 0., -0.008]),
	([-0.33, 0.12, 0.93], 0.13, [0., 0., -0.008]),
	([0.5, -0.15, 0.8], 0.22, [0.003, 0., 0.004]),
	([-0.5, -0.15, 0.8], 0.22, [-0.003, 0., 0.004]),
	(LIPS, 0.13, [0., 0., 0.006]),
	([0., -0.6, 0.8], 0.1, [0., 0., -0.003]),
	(CHIN, 0.2, [0., -0.003, 0.012]),
	(EAR, 0.13, [0.013, 0., -0.002]),
	([-1., 0.02, -0.05], 0.13, [-0.013, 0., -0.002]),
	([0., 0.15, -1.], 0.5, [0., 0., -0.008]),
];

/// What no mode holds: the sitter's own face. Left and right differ.
const OWN: [Push; 5] = [
	([0.62, -0.18, 0.72], 0.17, [0.0016, 0., 0.0018]),
	([-0.55, -0.22, 0.76], 0.15, [0.0008, 0., -0.0016]),
	([0.06, -0.06, 1.], 0.11, [0.0016, 0., 0.0008]),
	([0.05, -0.38, 0.92], 0.11, [0., 0.0006, 0.0022]),
	([-0.1, 0.55, 0.82], 0.2, [0., 0., 0.0016]),
];

/// A sitter with everything that was traced of them and everything that is true.
pub struct Sitter {
	pub parts: Parts,
	pub traces: Traces,
	/// The points of the sitter.
	pub truth: Vec<DVec3>,
}

fn near(place: DVec3, centre: [f64; 3], width: f64) -> f64 {
	let apart = (place - DVec3::from_array(centre).normalize()).length_squared();
	exp(-apart / (2. * width * width))
}

fn pushed(place: DVec3, pushes: &[Push]) -> DVec3 {
	pushes
		.iter()
		.fold(DVec3::ZERO, |sum, &(centre, width, way)| {
			sum + DVec3::from_array(way) * near(place, centre, width)
		})
}

fn rising(value: f64, from: f64, to: f64) -> f64 {
	let share = ((value - from) / (to - from)).clamp(0., 1.);
	share * share * (3. - 2. * share)
}

fn head(place: DVec3) -> DVec3 {
	let narrow = 1. - 0.3 * rising(-place.y, 0.1, 1.);
	let round = DVec3::new(place.x * narrow, place.y, place.z * (0.92 + 0.08 * narrow));
	round * DVec3::from_array(HALF_M) + pushed(place, &FEATURES)
}

// Before they are made square to one another and to every way of moving or scaling a head.
fn ways(place: DVec3) -> [DVec3; 12] {
	let [x, y, z] = place.to_array();
	let both = |[across, up, front]: [f64; 3], width: f64| {
		[1., -1.].map(|side| near(place, [side * across, up, front], width))
	};
	let sum = |[left, right]: [f64; 2]| left + right;
	let out = |[left, right]: [f64; 2]| left - right;
	let low = rising(-y, 0.2, 0.8);
	[
		DVec3::X * x,
		DVec3::Z * z,
		DVec3::X * (x * low),
		DVec3::new(0., -1., 0.3) * near(place, CHIN, 0.35),
		DVec3::new(0., -0.3, 1.) * near(place, NOSE, 0.16),
		DVec3::X * (x * 6. * near(place, NOSE, 0.18)),
		DVec3::Z * sum(both([0.3, 0.3, 0.9], 0.2)),
		DVec3::X * out(both([0.6, -0.1, 0.75], 0.25)),
		DVec3::new(0., 0., 1.) * near(place, LIPS, 0.17),
		DVec3::Z * near(place, [0., 0.65, 0.75], 0.3),
		DVec3::Z * sum(both(EYE, 0.17)),
		DVec3::new(0., 0.3, -1.) * near(place, [0., 0.3, -1.], 0.45),
	]
}

fn inner(a: &[DVec3], b: &[DVec3]) -> f64 {
	a.iter().zip(b).fold(0., |sum, (a, b)| sum + a.dot(*b))
}

// Gram and Schmidt, twice over, so that what rounding leaves is taken out too.
fn square(places: &[DVec3], points: &[DVec3]) -> Vec<Vec<DVec3>> {
	let field = |way: &dyn Fn(DVec3) -> DVec3| points.iter().map(|&at| way(at)).collect();
	let mut done: Vec<Vec<DVec3>> = Vec::new();
	let axes = [DVec3::X, DVec3::Y, DVec3::Z];
	let mut fields: Vec<Vec<DVec3>> = axes.iter().map(|&axis| field(&|_| axis)).collect();
	fields.extend(axes.iter().map(|axis| field(&|at| axis.cross(at))));
	fields.push(field(&|at| at));
	let rigid = fields.len();
	let all: Vec<_> = places.iter().map(|&place| ways(place)).collect();
	fields.extend((0..AMOUNTS.len()).map(|mode| all.iter().map(|ways| ways[mode]).collect()));

	for mut field in fields {
		for _ in 0..2 {
			for earlier in &done {
				let share = inner(&field, earlier);

				for (way, along) in field.iter_mut().zip(earlier) {
					*way -= *along * share;
				}
			}
		}

		let length = sqrt(inner(&field, &field));
		done.push(field.into_iter().map(|way| way / length).collect());
	}

	done.split_off(rigid)
}

/// A direction by its angle from the front towards +X, in degrees, and its height.
fn towards(azimuth: f64, height: f64) -> DVec3 {
	let across = sqrt(1. - height * height);
	let angle = azimuth.to_radians();
	DVec3::new(across * sin(angle), height, across * cos(angle))
}

// 68 marks in the usual order of jaw, brows, nose, eyes and mouth, and 13 more that say how
// deep and how tall the skull is.
fn marks() -> Vec<DVec3> {
	let even = |count: usize, index: usize| 2. * index as f64 / (count - 1) as f64 - 1.;
	let round = |count: usize, [azimuth, height]: [f64; 2], [wide, tall]: [f64; 2]| {
		(0..count).map(move |index| {
			let angle = PI - TAU * index as f64 / count as f64;
			towards(azimuth + wide * cos(angle), height + tall * sin(angle))
		})
	};
	let mut found: Vec<_> = (0..17)
		.map(|index| even(17, index))
		.map(|t| towards(80. * t, 0.8 * t * t - 0.85))
		.collect();

	for side in [-1., 1.] {
		found.extend((0..5).map(|index| {
			let t = even(5, index);
			towards(side * 25. + 14. * t, 0.36 - 0.04 * t * t)
		}));
	}

	found.extend([0.24, 0.15, 0.06, -0.03].map(|height| towards(0., height)));
	found.extend((0..5).map(|index| towards(12. * even(5, index), -0.18)));
	found.extend(round(6, [-20., 0.12], [8., 0.045]));
	found.extend(round(6, [20., 0.12], [8., 0.045]));
	found.extend(round(12, [0., -0.42], [18., 0.09]));
	found.extend(round(8, [0., -0.42], [10., 0.035]));
	found.extend(
		[
			[0., 0.72],
			[-25., 0.56],
			[25., 0.56],
			[-45., -0.12],
			[45., -0.12],
			[-68., 0.3],
			[68., 0.3],
			[-92., 0.14],
			[92., 0.14],
			[-92., -0.14],
			[92., -0.14],
			[0., 0.94],
			[180., 0.],
		]
		.map(|[azimuth, height]| towards(azimuth, height)),
	);
	found
}

fn apart(place: DVec3, [across, up, front]: [f64; 3]) -> f64 {
	let side = DVec3::new(across, up, front).normalize();
	let other = DVec3::new(-side.x, side.y, side.z);
	(place - side).length().min((place - other).length())
}

// One where the sitter's own face shows, and zero on everything that the recipe pins.
fn loose(place: DVec3) -> f64 {
	rising(apart(place, EYE), EYE_REACH, EYE_REACH + LET_GO)
		* rising(apart(place, EAR), EAR_REACH, EAR_REACH + LET_GO)
		* rising(place.y, JAW_TOP, JAW_TOP + LET_GO)
}

fn regions(places: &[DVec3]) -> BTreeMap<String, Vec<u32>> {
	let region = |name: &str, inside: &dyn Fn(DVec3) -> bool| {
		let members = (0_u32..).zip(places).filter(|(_, place)| inside(**place));
		(name.to_owned(), members.map(|(point, _)| point).collect())
	};
	[
		region("eyes", &|place| apart(place, EYE) < EYE_REACH),
		region("ears", &|place| apart(place, EAR) < EAR_REACH),
		region("jaw", &|place| place.y < JAW_TOP),
		region("lips", &|place| apart(place, LIPS) < 0.16),
		region("nose", &|place| apart(place, NOSE) < 0.16),
	]
	.into()
}

// A number from -1 to 1 that depends on nothing but its seed.
fn shake(seed: u64) -> f64 {
	let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15);
	state = (state ^ (state >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
	state = (state ^ (state >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
	2. * ((state ^ (state >> 31)) >> 11) as f64 / (1_u64 << 53) as f64 - 1.
}

/// A camera as it stood and as its trace declares it.
struct Shot {
	name: &'static str,
	stood: Stand,
	distance: f64,
	declared_yaw: f64,
}

const fn shot(
	name: &'static str,
	[yaw_deg, pitch_deg, roll_deg, fov_y_deg]: [f64; 4],
	distance: f64,
	target_m: [f64; 3],
	declared_yaw: f64,
) -> Shot {
	Shot {
		name,
		stood: Stand {
			yaw_deg,
			pitch_deg,
			roll_deg,
			fov_y_deg,
			target_m: Some(target_m),
		},
		distance,
		declared_yaw,
	}
}

const FITTED: [Shot; 3] = [
	shot("front", [3.2, 1.8, 0.9, 14.6], 1.36, [0.004, 0.003, 0.], 0.),
	shot(
		"threeQuarter",
		[40.5, -2.6, -1.4, 13.5],
		1.29,
		[-0.003, 0.005, 0.002],
		45.,
	),
	shot(
		"profile",
		[93.5, 1.4, 0.7, 14.2],
		1.34,
		[0., -0.004, 0.003],
		90.,
	),
];
const HELD_OUT: [Shot; 1] = [shot(
	"otherThreeQuarter",
	[-37.5, 8.5, 1.2, 14.1],
	1.33,
	[0.002, 0.002, -0.004],
	-40.,
)];

// The farthest place that the surface reaches in each of many directions from its middle.
fn outline(basis: &Basis, places: &[DVec2]) -> Vec<DVec2> {
	let (low, high) = places.iter().fold(
		(DVec2::INFINITY, DVec2::NEG_INFINITY),
		|(low, high), &place| (low.min(place), high.max(place)),
	);
	let middle = low.midpoint(high);
	let step = TAU / OUTLINE as f64;
	let mut far = vec![0_f64; OUTLINE];

	for edge in &basis.edges {
		let [a, b] = edge.ends.map(|end| places[end as usize] - middle);
		let [from, mut to] = [a, b].map(|way| atan2(way.y, way.x) / step);
		let half = OUTLINE as f64 / 2.;

		if to - from > half {
			to -= OUTLINE as f64;
		} else if from - to > half {
			to += OUTLINE as f64;
		}

		let first = floor(from.min(to)) as i64 + 1;

		for index in first..=floor(from.max(to)) as i64 {
			let angle = index as f64 * step;
			let way = DVec2::new(cos(angle), sin(angle));
			let along = b - a;
			let reach = a.perp_dot(along) / way.perp_dot(along);
			let slot = &mut far[index.rem_euclid(OUTLINE as i64) as usize];

			if reach.is_finite() {
				*slot = slot.max(reach);
			}
		}
	}

	let places = far.iter().enumerate();
	places
		.map(|(index, &reach)| {
			let angle = index as f64 * step;
			middle + DVec2::new(cos(angle), sin(angle)) * reach
		})
		.collect()
}

impl Shot {
	fn view(&self, basis: &Basis, truth: &[DVec3], mesh: &Mesh, tree: &Tree) -> View {
		let lens: Lens = self.stood.lens(self.distance, DVec3::ZERO);
		let eye = lens.eye().as_vec3();
		let seed = self.name.bytes().fold(7, |seed: u64, byte| {
			seed.wrapping_mul(131).wrapping_add(u64::from(byte))
		});
		let side = f64::from(SIDE_PX);
		let pixel = |place: DVec2, index: usize| {
			let shaken = |axis: u64| {
				SHAKE_PX
					* shake(
						seed.wrapping_mul(8191)
							.wrapping_add(2 * index as u64 + axis),
					)
			};
			let places = [
				(place.x + 0.5) * side + shaken(0),
				(0.5 - place.y) * side + shaken(1),
			];
			// To the hundredth of a pixel, which is all that a trace would write down.
			places.map(|value| floor(value * 100. + 0.5) / 100.)
		};
		let shown = |point: usize| {
			let (at, normal) = (mesh.points[point], mesh.normals[point]);
			let way = (eye - at).normalize();
			normal.dot(way) > GRAZING && !tree.blocks(at + normal * 5e-4, way)
		};
		let places: Vec<_> = truth
			.iter()
			.map(|&point| lens.place(point).unwrap_or_default())
			.collect();
		let marks = basis.marks.iter().enumerate();
		let line = outline(basis, &places);
		View {
			name: self.name.to_owned(),
			size_px: [SIDE_PX; 2],
			camera: Stand {
				yaw_deg: self.declared_yaw,
				pitch_deg: 0.,
				roll_deg: 0.,
				fov_y_deg: 14.,
				target_m: None,
			},
			marks_px: marks
				.map(|(mark, &point)| {
					let point = point as usize;
					shown(point).then(|| pixel(places[point], mark))
				})
				.collect(),
			outline_px: (1000..)
				.zip(line)
				.map(|(index, place)| pixel(place, index))
				.collect(),
		}
	}
}

impl Sitter {
	/// The same sitter on a lattice of so many columns and rows.
	pub fn of([columns, rows]: [usize; 2]) -> anyhow::Result<Self> {
		let place = |around: f64, up: f64| {
			let (height, width) = (-cos(PI * up), sin(PI * up));
			DVec3::new(width * cos(around), height, -width * sin(around))
		};
		let sphere = kernel::rings(columns, rows, |around, up| place(around, up).as_vec3())?;
		let places: Vec<_> = sphere
			.points
			.iter()
			.map(|point| point.as_dvec3().normalize())
			.collect();
		let points: Vec<_> = places.iter().map(|&place| head(place)).collect();
		let modes = square(&places, &points);
		let peaks = modes.iter().map(|mode| {
			mode.iter()
				.fold(0., |peak: f64, way| peak.max(way.length()))
		});
		let nearest = |wanted: DVec3| {
			let best = (0..places.len())
				.max_by(|&a, &b| places[a].dot(wanted).total_cmp(&places[b].dot(wanted)));
			best.unwrap_or(0) as u32
		};
		let single = |values: &[DVec3]| values.iter().map(|value| value.as_vec3()).collect();
		let parts = Parts {
			points: single(&points),
			faces: sphere.faces,
			sigma: peaks
				.zip(PEAK_M)
				.map(|(peak, sigma)| sigma / peak)
				.collect(),
			modes: modes.iter().map(|mode| single(mode)).collect(),
			marks: marks().into_iter().map(nearest).collect(),
			// From the hairline to the chin.
			span: [68, 8],
			regions: regions(&places),
		};
		let basis = Basis::read(&parts.to_bytes()).map_err(|Fault { path, message }| {
			anyhow::anyhow!("the sitter's basis has a fault at `{path}`: {message}")
		})?;
		let truth: Vec<_> = basis
			.shape(&AMOUNTS)
			.into_iter()
			.zip(&places)
			.map(|(point, &place)| point + pushed(place, &OWN) * loose(place))
			.collect();
		let mesh = basis.mesh(&truth).map_err(anyhow::Error::msg)?;
		let triangles: Vec<[Vec3; 3]> = mesh
			.faces
			.iter()
			.map(|face| face.map(|corner| mesh.points[corner.point]))
			.collect();
		let tree = Tree::new(&triangles);
		let views = |shots: &[Shot]| {
			let view = |shot: &Shot| shot.view(&basis, &truth, &mesh, &tree);
			shots.iter().map(view).collect()
		};
		Ok(Self {
			traces: Traces::new(views(&FITTED), views(&HELD_OUT)),
			parts,
			truth,
		})
	}

	/// The two files that a recipe reads, by name.
	pub fn files(&self) -> [(&'static str, Vec<u8>); 2] {
		let traces = serde_json::to_vec(&self.traces).expect("traces serialise to JSON");
		[(BASIS_FILE, self.parts.to_bytes()), (TRACES_FILE, traces)]
	}
}
