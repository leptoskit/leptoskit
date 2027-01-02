//! Measures how far feet slide, from the skin of the sole and without asking
//! the character.

use std::sync::Arc;

use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::ClipLabel;
use leptoskit_game::Body;
use leptoskit_game::Character;
use leptoskit_game::CharacterPlugin;
use leptoskit_game::GameApp;
use leptoskit_game::Motion;
use leptoskit_game::Motions;
use leptoskit_game::Transform3d;

use crate::STEP;
use crate::Watch;
use crate::terrain::Terrain;

/// Skin up to this high on a model that stands on the ground is its sole.
const SOLE: f32 = 0.016;
/// Half the length of the ball of the foot.
const BALL: f32 = 0.025;
/// Contacts shorter than this many steps are not measured.
const LEAST: usize = 4;

/// A patch of the sole: points in the spaces of the bones that move them.
struct Patch {
	label: String,
	points: Vec<(String, Vec3)>,
}

/// The patches of both feet, as the study of these takes chose them.
fn patches(model: &Asset) -> Vec<Patch> {
	let parts: Vec<String> = model.parts().map(|part| part.name.to_owned()).collect();
	let find = |name: &str| parts.iter().position(|part| part == name);
	let rest = |part: usize| {
		let mut to_model = glam::Mat4::IDENTITY;
		let mut next = Some(part);

		while let Some(part) = next.and_then(|part| model.parts().nth(part)) {
			to_model = part.rest.to_matrix() * to_model;
			next = part.parent;
		}

		to_model
	};
	let mut patches = Vec::new();

	for side in ["l", "r"] {
		let names = [format!("foot_{side}"), format!("ball_{side}")];
		let bones: Vec<_> = names
			.iter()
			.filter_map(|name| find(name))
			.map(|bone| (bone, rest(bone)))
			.collect();
		let [(_, ankle), (_, ball)] = bones[..] else {
			continue;
		};
		let is_heel = |point: Vec3| point.z < ankle.w_axis.z + 0.01;
		let is_ball = |point: Vec3| (point.z - ball.w_axis.z).abs() < BALL;
		let patch = |label: &str, chosen: &dyn Fn(Vec3) -> bool| Patch {
			label: format!("{label}_{side}"),
			points: bones
				.iter()
				.zip(&names)
				.flat_map(|((bone, place), name)| {
					let points = model.part_points(*bone).into_iter();
					points
						.filter(|point| point.y < SOLE && chosen(*point))
						.map(|point| (name.clone(), place.inverse().transform_point3(point)))
				})
				.collect(),
		};

		patches.push(patch("heel", &is_heel));
		patches.push(patch("ball", &is_ball));
	}

	patches
}

/// What a walk over some ground came to.
#[derive(Default)]
pub struct Tally {
	/// How far each contact slid, in millimetres, the shortest first.
	slides: Vec<f32>,
	/// How far a sole went under the ground, in metres.
	sunk: f32,
	watch: Watch,
}

/// A walk that is being measured.
struct Walk {
	patches: Vec<Patch>,
	/// Where each patch has been in the contact it is in.
	paths: Vec<Vec<Vec3>>,
	labels: Vec<ClipLabel>,
	ground: Terrain,
	tally: Tally,
}

/// Plays the whole of `clip` on `ground` and measures every contact that its
/// labels say there is.
pub fn walk(
	body: &Arc<Body>,
	clip: &str,
	ground: Terrain,
	hold: bool,
) -> Result<Tally, leptoskit_game::Error> {
	let take = Motion::new("take").clip(clip.to_owned()).once();
	let motions = Arc::new(Motions::new().with(body, &take)?);
	let length = motions.duration("take").unwrap_or_default();
	let mut app = GameApp::new();
	app.add_plugin(CharacterPlugin);
	ground.build(app.world_mut());

	let character = Character::new(body, &motions)
		.hold_feet(hold)
		.playing("take");
	let person = app.world_mut().spawn((Transform3d::IDENTITY, character));
	let patches = patches(body.model());
	let mut walk = Walk {
		paths: vec![Vec::new(); patches.len()],
		patches,
		labels: body.model().clip_labels(clip).to_vec(),
		ground,
		tally: Tally::default(),
	};

	for step in 0.. {
		app.world_mut()
			.for_each::<(&mut Character, &mut Transform3d)>(|(character, place)| {
				*place = character.stride(STEP).from_place(place);
				place.translation.y = ground.height(place.translation);
			});
		app.step_fixed();
		let world = app.world();
		let (Some(character), Some(place)) = (
			world.get_component::<Character>(person),
			world.get_component::<Transform3d>(person),
		) else {
			break;
		};

		walk.look(character, place, length);

		if step > 2 {
			walk.tally.watch.look(body, character, place, false);
		}

		if character.is_finished() {
			break;
		}
	}

	Ok(walk.finish())
}

impl Walk {
	/// Notes where every patch is after a step.
	fn look(&mut self, character: &Character, place: &Transform3d, length: f32) {
		let time = character.phase() * length;

		for (patch, path) in self.patches.iter().zip(&mut self.paths) {
			let middle = patch.middle(character, place);
			let under = self.ground.height(middle) - middle.y;
			let stands = self.labels.iter().any(|label| {
				label.name == patch.label && (label.start..=label.end).contains(&time)
			});
			self.tally.sunk = self.tally.sunk.max(under);

			if stands {
				path.push(middle);
			} else {
				self.tally.slides.extend(slide(path));
				path.clear();
			}
		}
	}

	fn finish(mut self) -> Tally {
		let last = self.paths.iter().filter_map(|path| slide(path));
		self.tally.slides.extend(last);
		self.tally.slides.sort_by(f32::total_cmp);

		self.tally
	}
}

/// The furthest a contact got from where it landed, without its first and last
/// step, in millimetres over the ground.
fn slide(path: &[Vec3]) -> Option<f32> {
	let path = path.get(1..path.len().checked_sub(1)?)?;

	if path.len() < LEAST {
		return None;
	}

	let away = path.iter().map(|at| (*at - path[0]).with_y(0.0).length());
	Some(away.fold(0.0, f32::max) * 1000.0)
}

impl Patch {
	/// The middle of the patch in the world.
	fn middle(&self, character: &Character, place: &Transform3d) -> Vec3 {
		let bone = |name: &str| character.bone(name).unwrap_or_default();
		let bones = [&self.points[0].0, &self.points[self.points.len() - 1].0];
		let bones = bones.map(|name| (name, bone(name)));
		let points = self.points.iter().map(|(name, point)| {
			let (_, bone) = bones
				.iter()
				.find(|(other, _)| *other == name)
				.unwrap_or(&bones[0]);
			bone.translation + bone.rotation * (*point * bone.scale)
		});
		let middle = points.sum::<Vec3>() / self.points.len() as f32;
		place.translation + place.rotation * (middle * place.scale)
	}
}

impl Tally {
	pub fn report(&self, what: &str) {
		let slides = &self.slides;
		let median = slides.get(slides.len() / 2).copied().unwrap_or_default();
		println!(
			"{what:32} {:>2} contacts slid {median:4.1} mm at the median, {:4.1} at worst; soles {:4.1} mm under the ground; a joint swerved {:4.1} mm in a step ({})",
			slides.len(),
			slides.last().copied().unwrap_or_default(),
			self.sunk * 1000.0,
			self.watch.swerved.0 * 1000.0,
			self.watch.swerved.1,
		);
	}
}
