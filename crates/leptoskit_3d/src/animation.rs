//! Sampling clips and blending them into a pose.

use glam::Quat;
use glam::Vec3;

use crate::asset::Asset;
use crate::asset::Channel;
use crate::asset::ChannelPath;
use crate::asset::Clip;
use crate::asset::Interpolation;
use crate::protocol::Easing;
use crate::protocol::LoopMode;
use crate::protocol::Play;

/// Every asset node's local transform and morph weights.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Pose {
	pub translation: Vec<Vec3>,
	pub rotation: Vec<Quat>,
	pub scale: Vec<Vec3>,
	/// Per node; empty for nodes without a mesh with targets.
	pub weights: Vec<Vec<f32>>,
}

impl Pose {
	/// The pose the file was authored in.
	pub fn rest(asset: &Asset) -> Self {
		Self {
			translation: asset.nodes.iter().map(|node| node.translation).collect(),
			rotation: asset.nodes.iter().map(|node| node.rotation).collect(),
			scale: asset.nodes.iter().map(|node| node.scale).collect(),
			weights: asset
				.nodes
				.iter()
				.map(|node| {
					node.mesh
						.map(|mesh| {
							let defaults = &asset.meshes[mesh].weights;
							let mut weights =
								node.weights.clone().unwrap_or_else(|| defaults.clone());
							weights.resize(defaults.len(), 0.0);
							weights
						})
						.unwrap_or_default()
				})
				.collect(),
		}
	}

	fn copy_from(&mut self, other: &Self) {
		self.copy_places_from(other);

		for (weights, source) in self.weights.iter_mut().zip(&other.weights) {
			weights.copy_from_slice(source);
		}
	}

	/// Puts every node where `other` has it, leaving the morph weights.
	pub fn copy_places_from(&mut self, other: &Self) {
		self.translation.copy_from_slice(&other.translation);
		self.rotation.copy_from_slice(&other.rotation);
		self.scale.copy_from_slice(&other.scale);
	}
}

/// Writes what `clip` shows at `time` over `pose`.
pub(crate) fn sample_clip(clip: &Clip, time: f32, pose: &mut Pose) {
	for channel in &clip.channels {
		apply_channel(channel, time, 1.0, pose);
	}
}

/// One clip playing.
#[derive(Clone, Debug, PartialEq)]
struct Track {
	clip: usize,
	/// Where in the clip it began, in seconds.
	start: f32,
	/// Seconds since then. A loop goes on for as long as a game does, so adding
	/// to them must not lose any.
	played: f64,
	speed: f32,
	mode: LoopMode,
	/// How far its fade in has come, from 0 to 1.
	weight: f32,
	/// Change in weight per second while fading in.
	fade_rate: f32,
	/// How the fade's progress becomes how much this track shows over the
	/// ones before it.
	fade_easing: Easing,
	finished: bool,
}

impl Track {
	/// How far it is in a clip of `duration` seconds, before that ends or starts
	/// over.
	fn time(&self, duration: f32) -> f32 {
		let time = f64::from(self.start) + self.played * f64::from(self.speed);

		if self.mode == LoopMode::Once || duration <= 0.0 {
			time as f32
		} else {
			// There and back again.
			time.rem_euclid(f64::from(duration) * 2.0) as f32
		}
	}
}

/// The clips playing on one instance, and the crossfades between them.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Animator {
	/// Oldest first. The newest fades in over the others; once it shows fully,
	/// the others are dropped.
	tracks: Vec<Track>,
	/// Fades every track out towards the rest pose after a stop.
	master: f32,
	master_rate: f32,
}

/// What advancing an animator did.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Advance {
	/// Clips played once that reached their end during this step.
	pub finished: Vec<usize>,
}

/// Where a clip's time lands for sampling.
fn local_time(time: f32, duration: f32, mode: LoopMode) -> f32 {
	if duration <= 0.0 {
		return 0.0;
	}

	match mode {
		LoopMode::Once => time.clamp(0.0, duration),
		LoopMode::Loop => time.rem_euclid(duration),
		LoopMode::PingPong => {
			let phase = time.rem_euclid(duration * 2.0);
			duration - (phase - duration).abs()
		}
	}
}

impl Animator {
	/// Whether any clip is playing or fading.
	pub fn is_active(&self) -> bool {
		!self.tracks.is_empty()
	}

	/// Whether the pose would change with time.
	pub fn is_moving(&self) -> bool {
		self.master_rate != 0.0
			|| self
				.tracks
				.iter()
				.any(|track| track.fade_rate != 0.0 || (!track.finished && track.speed != 0.0))
	}

	/// Starts clip `clip`, `duration` seconds long, as `play` asks. With a
	/// fade and something showing, the clip fades in over what plays;
	/// otherwise it cuts. It starts at its phase, or without one at its
	/// start, or its end for a clip played backwards once.
	pub fn play(&mut self, clip: usize, play: &Play, duration: f32) {
		let Play {
			speed,
			mode,
			fade,
			fade_easing,
			phase,
			..
		} = *play;

		let start = match phase {
			Some(phase) => phase.clamp(0.0, 1.0) * duration,

			None if speed < 0.0 && mode == LoopMode::Once => duration,
			None => 0.0,
		};

		if fade <= 0.0 || self.tracks.is_empty() || self.master <= 0.0 {
			self.tracks.clear();
		}

		let fading = !self.tracks.is_empty();
		// A stop in progress is cancelled: what is still showing fades into
		// the new clip.
		self.master = 1.0;

		self.master_rate = 0.0;
		self.tracks.push(Track {
			clip,
			start,
			played: 0.0,
			speed,
			mode,
			weight: if fading { 0.0 } else { 1.0 },
			fade_rate: if fading { 1.0 / fade } else { 0.0 },
			fade_easing,
			finished: false,
		});
		// Bound the tracks a guest can stack by crossfading repeatedly.
		if self.tracks.len() > 4 {
			self.tracks.drain(..self.tracks.len() - 4);
		}
	}

	pub fn stop(&mut self, fade: f32) {
		if fade <= 0.0 {
			self.tracks.clear();
			self.master_rate = 0.0;
		} else if !self.tracks.is_empty() {
			self.master_rate = -1.0 / fade;
		}
	}

	/// Moves time forward by `elapsed` seconds, and by `newest` for the clip that
	/// was played last.
	pub fn advance(&mut self, asset: &Asset, elapsed: f64, newest: f64) -> Advance {
		let mut advance = Advance::default();
		let last = self.tracks.len().saturating_sub(1);

		for (index, track) in self.tracks.iter_mut().enumerate() {
			let elapsed = if index == last { newest } else { elapsed };
			let duration = asset.clips[track.clip].duration;

			if !track.finished {
				track.played += elapsed;
				let time = track.time(duration);

				if track.mode == LoopMode::Once
					&& ((track.speed > 0.0 && time >= duration)
						|| (track.speed < 0.0 && time <= 0.0))
				{
					track.finished = true;
					advance.finished.push(track.clip);
				}
			}

			if track.fade_rate != 0.0 {
				track.weight = (track.weight + track.fade_rate * elapsed as f32).min(1.0);

				if track.weight >= 1.0 {
					track.fade_rate = 0.0;
				}
			}
		}

		if let Some(position) = self.tracks.iter().rposition(|track| track.weight >= 1.0) {
			self.tracks.drain(..position);
		}

		if self.master_rate != 0.0 {
			self.master += self.master_rate * elapsed as f32;

			if self.master <= 0.0 {
				self.tracks.clear();
				self.master = 1.0;
				self.master_rate = 0.0;
			}
		}

		advance
	}

	/// Writes the blended pose into `pose`, starting from `rest`.
	pub fn sample(&self, asset: &Asset, rest: &Pose, pose: &mut Pose, touched: &mut Vec<usize>) {
		pose.copy_from(rest);
		touched.clear();

		for (index, track) in self.tracks.iter().enumerate() {
			let clip = &asset.clips[track.clip];
			let time = local_time(track.time(clip.duration), clip.duration, track.mode);
			let weight = if index == 0 {
				1.0
			} else {
				track.fade_easing.apply(track.weight)
			};

			for channel in &clip.channels {
				apply_channel(channel, time, weight, pose);

				touched.push(channel.node);
			}
		}

		if self.master < 1.0 {
			let master = self.master.max(0.0);
			touched.sort_unstable();
			touched.dedup();

			for &node in touched.iter() {
				pose.translation[node] =
					rest.translation[node].lerp(pose.translation[node], master);
				pose.rotation[node] = rest.rotation[node].slerp(pose.rotation[node], master);
				pose.scale[node] = rest.scale[node].lerp(pose.scale[node], master);

				for (value, rest) in pose.weights[node].iter_mut().zip(&rest.weights[node]) {
					*value = rest + (*value - rest) * master;
				}
			}
		}
	}
}

/// The keys around `time` and how far between them it is.
fn keys(times: &[f32], time: f32) -> (usize, usize, f32, f32) {
	let last = times.len() - 1;

	if time <= times[0] {
		return (0, 0, 0.0, 0.0);
	}

	if time >= times[last] {
		return (last, last, 0.0, 0.0);
	}

	let next = times.partition_point(|key| *key <= time).min(last);
	let previous = next - 1;
	let span = times[next] - times[previous];

	let t = if span > 0.0 {
		(time - times[previous]) / span
	} else {
		0.0
	};

	(previous, next, t, span)
}

/// Samples `width` values from a channel at `time` into `output`.
fn sample(channel: &Channel, time: f32, output: &mut [f32]) {
	let width = channel.width;

	if channel.times.is_empty() {
		return;
	}

	let (previous, next, t, span) = keys(&channel.times, time);
	let values = &channel.values;

	match channel.interpolation {
		Interpolation::Step => {
			output.copy_from_slice(&values[previous * width..previous * width + width]);
		}
		Interpolation::Linear => {
			let a = &values[previous * width..previous * width + width];
			let b = &values[next * width..next * width + width];
			for (slot, (a, b)) in output.iter_mut().zip(a.iter().zip(b)) {
				*slot = a + (b - a) * t;
			}
		}
		Interpolation::CubicSpline => {
			// Each key holds an in tangent, a value, and an out tangent.
			let key = |index: usize, part: usize| {
				&values[(index * 3 + part) * width..(index * 3 + part + 1) * width]
			};
			let (p0, m0) = (key(previous, 1), key(previous, 2));
			let (p1, m1) = (key(next, 1), key(next, 0));
			let (t2, t3) = (t * t, t * t * t);
			let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
			let h10 = t3 - 2.0 * t2 + t;
			let h01 = -2.0 * t3 + 3.0 * t2;
			let h11 = t3 - t2;
			for index in 0..width {
				output[index] = h00 * p0[index]
					+ h10 * span * m0[index]
					+ h01 * p1[index]
					+ h11 * span * m1[index];
			}
		}
	}
}

/// Blends one channel's sample at `time` into the pose by `weight`:
/// translations, scales, and morph weights by lerping, rotations by
/// slerping. Linear rotation keys slerp between keys, as glTF requires,
/// rather than lerping their components.
fn apply_channel(channel: &Channel, time: f32, weight: f32, pose: &mut Pose) {
	let node = channel.node;

	match channel.path {
		ChannelPath::Translation | ChannelPath::Scale => {
			let mut value = [0.0; 3];
			sample(channel, time, &mut value);
			let value = Vec3::from(value);
			let slot = if channel.path == ChannelPath::Translation {
				&mut pose.translation[node]
			} else {
				&mut pose.scale[node]
			};
			*slot = if weight >= 1.0 {
				value
			} else {
				slot.lerp(value, weight)
			};
		}
		ChannelPath::Rotation => {
			let rotation = if channel.interpolation == Interpolation::Linear {
				let (previous, next, t, _) = keys(&channel.times, time);
				let at = |index: usize| Quat::from_slice(&channel.values[index * 4..index * 4 + 4]);
				at(previous).slerp(at(next), t)
			} else {
				let mut value = [0.0; 4];
				sample(channel, time, &mut value);
				Quat::from_array(value)
			};

			let rotation = rotation.try_normalize().unwrap_or(Quat::IDENTITY);
			let slot = &mut pose.rotation[node];
			*slot = if weight >= 1.0 {
				rotation
			} else {
				slot.slerp(rotation, weight)
			};
		}
		ChannelPath::Weights => {
			let weights = &mut pose.weights[node];
			if weights.len() != channel.width {
				return;
			}

			let mut value = [0.0; crate::sanitize::MAX_MORPH_TARGETS];
			let value = &mut value[..channel.width.min(crate::sanitize::MAX_MORPH_TARGETS)];
			sample(channel, time, value);
			for (slot, value) in weights.iter_mut().zip(value.iter()) {
				*slot += (value - *slot) * weight.min(1.0);
			}
		}
	}
}

trait QuatExt {
	fn try_normalize(self) -> Option<Quat>;
}

impl QuatExt for Quat {
	fn try_normalize(self) -> Option<Quat> {
		let length = self.length();
		(length > 1.0e-12 && length.is_finite()).then(|| self / length)
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::asset::AssetNode;
	use crate::asset::Clip;

	/// One node and two clips, each 2 seconds long: `rise` moves the node
	/// from 0 to 2 along x, a metre a second, and `hold` keeps it at 10.
	fn slider() -> Asset {
		let clip = |name: &str, values: Vec<f32>| Clip {
			name: name.into(),
			duration: 2.0,
			channels: vec![Channel {
				node: 0,
				path: ChannelPath::Translation,
				interpolation: Interpolation::Linear,
				times: vec![0.0, 2.0],
				values,
				width: 3,
			}],
			labels: Vec::new(),
		};

		Asset {
			nodes: vec![AssetNode {
				name: "slider".into(),
				parent: None,
				children: Vec::new(),
				translation: Vec3::ZERO,
				rotation: Quat::IDENTITY,
				scale: Vec3::ONE,
				mesh: None,
				skin: None,
				weights: None,
			}],
			clips: vec![
				clip("rise", vec![0.0, 0.0, 0.0, 2.0, 0.0, 0.0]),
				clip("hold", vec![10.0, 0.0, 0.0, 10.0, 0.0, 0.0]),
			],
			..Asset::default()
		}
	}

	/// Where the animator puts the slider along x.
	fn slid(animator: &Animator, asset: &Asset) -> f32 {
		let rest = Pose::rest(asset);
		let mut pose = rest.clone();
		animator.sample(asset, &rest, &mut pose, &mut Vec::new());
		pose.translation[0].x
	}

	#[test]
	fn clips_start_at_their_phase() {
		let asset = slider();
		let mut animator = Animator::default();
		let mut started = |play: Play| {
			animator.play(0, &play, 2.0);
			slid(&animator, &asset)
		};
		// Without a phase, at the start, or at the end played backwards once.
		assert_eq!(started(Play::new("rise")), 0.0);
		assert_eq!(started(Play::new("rise").once().speed(-1.0)), 2.0);
		// With one, that fraction of the clip in, whichever way it plays.
		assert_eq!(started(Play::new("rise").phase(0.25)), 0.5);
		assert_eq!(
			started(Play::new("rise").once().speed(-1.0).phase(0.25)),
			0.5
		);
		assert_eq!(started(Play::new("rise").once().phase(1.0)), 2.0);

		// A loop's end is its start again.
		assert_eq!(started(Play::new("rise").phase(1.0)), 0.0);

		// And it plays on from there.
		animator.play(0, &Play::new("rise").phase(0.25), 2.0);
		animator.advance(&asset, 0.5, 0.5);
		assert_eq!(slid(&animator, &asset), 1.0);
	}

	#[test]
	fn crossfades_ease_only_when_asked() {
		let asset = slider();
		// From `hold` at 10 to `rise` held at 0, a quarter of the way through
		// a one-second fade.
		let crossfade = |play: Play| {
			let mut animator = Animator::default();
			animator.play(1, &Play::new("hold"), 2.0);
			animator.play(0, &play.speed(0.0).fade(1.0), 2.0);
			animator.advance(&asset, 0.25, 0.25);
			let quarter = slid(&animator, &asset);
			animator.advance(&asset, 0.75, 0.75);
			(quarter, slid(&animator, &asset))
		};

		// By default at a steady rate, as it always was.
		assert_eq!(crossfade(Play::new("rise")), (7.5, 0.0));
		assert_eq!(
			crossfade(Play::new("rise").fade_easing(Easing::Linear)),
			(7.5, 0.0)
		);
		// Smoothstep: 3t² − 2t³ of the way, 5/32 at a quarter, and all of it
		// at the end.
		assert_eq!(
			crossfade(Play::new("rise").fade_easing(Easing::Smooth)),
			(10.0 - 10.0 * 5.0 / 32.0, 0.0)
		);
	}

	#[test]
	fn loop_modes_map_time_into_the_clip() {
		assert_eq!(local_time(2.5, 2.0, LoopMode::Loop), 0.5);
		assert_eq!(local_time(-0.5, 2.0, LoopMode::Loop), 1.5);
		assert_eq!(local_time(5.0, 2.0, LoopMode::Once), 2.0);
		assert_eq!(local_time(2.5, 2.0, LoopMode::PingPong), 1.5);
		assert_eq!(local_time(3.5, 2.0, LoopMode::PingPong), 0.5);
		assert_eq!(local_time(1.0, 0.0, LoopMode::Loop), 0.0);
	}

	#[test]
	fn keys_clamp_outside_the_range_and_interpolate_inside_it() {
		let times = [0.0, 1.0, 3.0];
		assert_eq!(keys(&times, -1.0), (0, 0, 0.0, 0.0));
		assert_eq!(keys(&times, 9.0), (2, 2, 0.0, 0.0));
		assert_eq!(keys(&times, 2.0), (1, 2, 0.5, 2.0));
		assert_eq!(keys(&times, 1.0), (1, 2, 0.0, 2.0));
	}

	fn channel(interpolation: Interpolation, values: Vec<f32>) -> Channel {
		Channel {
			node: 0,
			path: ChannelPath::Translation,
			interpolation,
			times: vec![0.0, 1.0],
			values,
			width: 1,
		}
	}

	#[test]
	fn step_linear_and_cubic_sampling() {
		let mut out = [0.0];
		sample(
			&channel(Interpolation::Step, vec![1.0, 3.0]),
			0.75,
			&mut out,
		);
		assert_eq!(out, [1.0]);
		sample(
			&channel(Interpolation::Linear, vec![1.0, 3.0]),
			0.75,
			&mut out,
		);
		assert_eq!(out, [2.5]);
		// Zero tangents: a smoothstep from 1 to 3.
		let cubic = channel(
			Interpolation::CubicSpline,
			vec![0.0, 1.0, 0.0, 0.0, 3.0, 0.0],
		);
		sample(&cubic, 0.5, &mut out);
		assert!((out[0] - 2.0).abs() < 1.0e-6);

		sample(&cubic, 1.0, &mut out);
		assert!((out[0] - 3.0).abs() < 1.0e-6);
	}
}
