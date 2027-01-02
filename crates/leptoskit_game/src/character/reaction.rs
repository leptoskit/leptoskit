//! Layered physical reactions: stumbles, shoves, and hit stings that make a
//! body give way on top of whatever motion plays.
//!
//! Each kind runs on its own critically-damped springs, so a sharp sting can
//! snap over a heavy stumble without popping or replacing the base clip.
//! Displacements are applied in model space after idle motion and before foot
//! placement, gaze, and hand reaches so planted feet stay grounded and held
//! hands keep their grip.

use std::f32::consts::E;

use glam::Vec3;

use super::arm::Arm;
use super::blend::Spring;
use super::blend::rotation;
use super::body::Body;
use super::body::Leg;
use super::idle::turn_by;
use super::leg::Limb;
use super::pose::Pose;
use super::stand::level;
use super::stand::smooth;
use crate::hierarchy::Transform3d;

/// How many [`ReactionKind`] channels run side by side.
const KINDS: usize = 3;
/// Critically-damped settling factor: at `w * t = 5.5` a single impulse has
/// returned ~97% of the way to rest.
const SETTLE_PRODUCT: f32 = 5.5;
/// Bounds on a caller-supplied recovery duration, in seconds.
const DURATION_BOUNDS: (f32, f32) = (0.08, 5.0);
/// Below this displacement and scaled speed a channel snaps cleanly to rest.
const SETTLED: f32 = 2.5e-3;
/// Ceiling on stacked displacement in one channel under repeated impacts.
const MAX_STACK: f32 = 1.25;
/// Leg reach ceiling when preserving ankles under hip yield, matching idle.
const LEG_REACH: f32 = 0.99;
/// Maximum extra hip drop to keep legs within reach, in leg lengths.
const MAX_SINK: f32 = 0.14;
/// Upright hip-over-ankle ratio range for shifting hips while keeping feet.
const UPRIGHT: (f32, f32) = (0.72, 0.88);
/// Overall anatomical ceilings across all combined reaction channels.
const MAX_HIP_SHIFT: f32 = 0.08;
const MAX_HIP_DROP: f32 = 0.07;
const MAX_PELVIS_TURN: f32 = 0.22;
const MAX_SPINE_TURN: f32 = 0.55;
const MAX_HEAD_TURN: f32 = 0.38;
const MAX_SHRUG: f32 = 0.22;
const MAX_ARM_TURN: f32 = 0.65;
const MAX_FOREARM_TURN: f32 = 0.45;
/// Coupling scales for vertical push, shoulder asymmetry, arm counter-swing,
/// and soft-saturation knee.
const BODY_VERTICAL_PITCH: f32 = 0.65;
const HEAD_VERTICAL_PITCH: f32 = 0.75;
const DOWN_DROP_GAIN: f32 = 0.6;
const PELVIS_TWIST_SHARE: f32 = 0.5;
const UP_SHRUG_GAIN: f32 = 0.5;
const SEATED_PELVIS_SHARE: f32 = 0.5;
const SHOULDER_SIDE_BIAS: f32 = 0.35;
const SHOULDER_ROLL_GAIN: f32 = 0.6;
const ARM_SIDE_BIAS: f32 = 0.4;
const ARM_SIDE_FLOOR: f32 = -0.5;
const FORWARD_SWING_SHARE: f32 = 0.55;
const SOFT_CAP_KNEE: f32 = 0.8;
const SOFT_CAP_HEAD: f32 = 0.2;
const SOFT_CAP_EPS: f32 = 1.0e-6;
const MIN_TURN_SQ: f32 = 1.0e-10;
const MIN_FOREARM_BEND: f32 = 1.0e-5;
const ARM_WEIGHT_SHARE: f32 = 0.7;
const MIN_DIRECTION_SQ: f32 = 1.0e-12;
const MIN_INTENSITY_FLOOR: f32 = 1.0e-4;
const MIN_COMBINED_LENGTH: f32 = 1.0e-6;
const SPINE_UPPER_BIAS: f32 = 0.5;

/// The physical character of a [`Reaction`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReactionKind {
	/// A heavy, off-balance lurch from tripping or brushing an obstacle:
	/// deeper hip drop, wider arm flare for balance, and a slower recovery.
	Stumble,
	/// A forceful push from another body or hazard: strong torso and hip
	/// recoil with counter-balancing arm swing and medium recovery.
	Shove,
	/// A sharp, short-duration strike flinch: snappy upper-body, shoulder, and
	/// head recoil with crisp twist, minimal hip shift, and quick recovery.
	Sting,
}

impl ReactionKind {
	const ALL: [Self; KINDS] = [Self::Stumble, Self::Shove, Self::Sting];

	const fn index(self) -> usize {
		match self {
			Self::Stumble => 0,
			Self::Shove => 1,
			Self::Sting => 2,
		}
	}

	const fn profile(self) -> Profile {
		match self {
			Self::Stumble => Profile {
				duration: 0.85,
				head_ratio: 0.82,
				arm_ratio: 0.78,
				hip_shift: 0.055,
				hip_drop: 0.045,
				pelvis_tilt: 0.14,
				spine_lean: 0.34,
				spine_twist: 0.22,
				lateral_twist: 0.55,
				shrug: 0.10,
				head_lean: 0.18,
				head_twist: 0.12,
				arm_flare: 0.38,
				arm_swing: 0.22,
				forearm_bend: 0.28,
			},
			Self::Shove => Profile {
				duration: 0.58,
				head_ratio: 0.78,
				arm_ratio: 0.84,
				hip_shift: 0.050,
				hip_drop: 0.025,
				pelvis_tilt: 0.11,
				spine_lean: 0.28,
				spine_twist: 0.24,
				lateral_twist: 0.65,
				shrug: 0.08,
				head_lean: 0.22,
				head_twist: 0.16,
				arm_flare: 0.24,
				arm_swing: 0.30,
				forearm_bend: 0.22,
			},
			Self::Sting => Profile {
				duration: 0.32,
				head_ratio: 0.85,
				arm_ratio: 0.90,
				hip_shift: 0.012,
				hip_drop: 0.012,
				pelvis_tilt: 0.04,
				spine_lean: 0.18,
				spine_twist: 0.26,
				lateral_twist: 0.80,
				shrug: 0.14,
				head_lean: 0.24,
				head_twist: 0.22,
				arm_flare: 0.14,
				arm_swing: 0.16,
				forearm_bend: 0.26,
			},
		}
	}
}

/// Biomechanical response curve and joint amplitudes for one [`ReactionKind`].
#[derive(Clone, Copy, Debug)]
struct Profile {
	/// Default recovery time, in seconds.
	duration: f32,
	/// Head spring frequency relative to body frequency (< 1 lags slightly).
	head_ratio: f32,
	/// Arm spring frequency relative to body frequency.
	arm_ratio: f32,
	/// Horizontal pelvis yield, in leg lengths.
	hip_shift: f32,
	/// Downward pelvis crouch, in leg lengths.
	hip_drop: f32,
	/// Pelvis pitch/roll toward the impact direction, in radians.
	pelvis_tilt: f32,
	/// Total spine pitch/roll toward the impact direction, in radians.
	spine_lean: f32,
	/// Total spine yaw twist for full twist input, in radians.
	spine_twist: f32,
	/// How much lateral push induces natural yaw twist.
	lateral_twist: f32,
	/// Clavicle upward shrug, in radians.
	shrug: f32,
	/// Neck and head pitch/roll toward the impact direction, in radians.
	head_lean: f32,
	/// Neck and head yaw twist, in radians.
	head_twist: f32,
	/// Outward upper-arm balance flare, in radians.
	arm_flare: f32,
	/// Forward/backward counter-balancing upper-arm swing, in radians.
	arm_swing: f32,
	/// Protective elbow bend on impact, in radians.
	forearm_bend: f32,
}

impl Profile {
	fn pull(&self, duration: Option<f32>) -> f32 {
		let seconds = duration.unwrap_or(self.duration);
		SETTLE_PRODUCT / seconds.clamp(DURATION_BOUNDS.0, DURATION_BOUNDS.1)
	}
}

/// A sudden physical push, trip, or strike that a [`Character`](super::Character)
/// gives way to on top of whatever motion plays: see
/// [`Character::react`](super::Character::react).
///
/// `direction` is the way the impulse pushes the body (for instance, `-Z` when
/// shoved backwards while facing `+Z`, or `+Z` when stumbling forward). It is
/// in world space unless [`Self::in_local_space`] says otherwise.
///
/// ```
/// use glam::Vec3;
/// use leptoskit_game::Character;
/// use leptoskit_game::character::Reaction;
///
/// fn knock_back(character: &mut Character, push: Vec3) {
/// 	character.react(Reaction::shove(push, 0.8).twist(0.3));
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reaction {
	kind: ReactionKind,
	direction: Vec3,
	intensity: f32,
	twist: f32,
	duration: Option<f32>,
	local: bool,
}

impl Reaction {
	/// A reaction of `kind`, pushing along `direction` with `intensity` in
	/// `0..=1`.
	#[must_use]
	pub const fn new(kind: ReactionKind, direction: Vec3, intensity: f32) -> Self {
		Self {
			kind,
			direction,
			intensity,
			twist: 0.0,
			duration: None,
			local: false,
		}
	}

	/// A heavy stumble toward `direction`, such as tripping or brushing an
	/// obstacle.
	#[must_use]
	pub const fn stumble(direction: Vec3, intensity: f32) -> Self {
		Self::new(ReactionKind::Stumble, direction, intensity)
	}

	/// A forceful shove pushing the body toward `direction`.
	#[must_use]
	pub const fn shove(direction: Vec3, intensity: f32) -> Self {
		Self::new(ReactionKind::Shove, direction, intensity)
	}

	/// A sharp, short-duration hit sting flinching along `direction`.
	#[must_use]
	pub const fn sting(direction: Vec3, intensity: f32) -> Self {
		Self::new(ReactionKind::Sting, direction, intensity)
	}

	/// Scales how strongly the body gives way, from `0` to `1`. Values above
	/// `1` are clamped to `1`, and zero, negative, or non-finite values do
	/// nothing.
	#[must_use]
	pub const fn intensity(mut self, intensity: f32) -> Self {
		self.intensity = intensity;
		self
	}

	/// Adds an explicit rotational torque about `+Y`, from `-1` (turns right)
	/// to `+1` (turns left), for an off-center blow to a shoulder.
	#[must_use]
	pub const fn twist(mut self, twist: f32) -> Self {
		self.twist = twist;
		self
	}

	/// Recovers in roughly `seconds` instead of the default for this kind.
	#[must_use]
	pub const fn over(mut self, seconds: f32) -> Self {
		self.duration = Some(seconds);
		self
	}

	/// Reads `direction` in the character's own space (`+Z` ahead, `+X` left,
	/// `+Y` up) instead of the world's space.
	#[must_use]
	pub const fn in_local_space(mut self) -> Self {
		self.local = true;
		self
	}

	/// Validates and normalizes the reaction, returning `None` for zero,
	/// negative, or non-finite inputs.
	fn sanitize(self) -> Option<CleanReaction> {
		if !self.direction.is_finite() || !self.intensity.is_finite() || self.intensity <= 0.0 {
			return None;
		}

		let length_sq = self.direction.length_squared();

		if length_sq <= MIN_DIRECTION_SQ || !length_sq.is_finite() {
			return None;
		}

		let direction = self.direction / length_sq.sqrt();
		let intensity = self.intensity.clamp(0.0, 1.0);
		let twist = if self.twist.is_finite() {
			self.twist.clamp(-1.0, 1.0)
		} else {
			0.0
		};
		let duration = self
			.duration
			.filter(|seconds| seconds.is_finite() && *seconds > 0.0)
			.map(|seconds| seconds.clamp(DURATION_BOUNDS.0, DURATION_BOUNDS.1));

		Some(CleanReaction {
			kind: self.kind,
			direction,
			intensity,
			twist,
			duration,
			local: self.local,
		})
	}
}

#[derive(Clone, Copy, Debug)]
struct CleanReaction {
	kind: ReactionKind,
	direction: Vec3,
	intensity: f32,
	twist: f32,
	duration: Option<f32>,
	local: bool,
}

/// Read-only summary of a [`Character`](super::Character)'s active physical
/// reaction after the last step: see
/// [`Character::reaction`](super::Character::reaction).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ReactionState {
	/// Overall strength of the current displacement, from `0` at rest to `1`
	/// at a full reaction.
	pub weight: f32,
	/// The kind of the strongest active reaction, or `None` when settled.
	pub kind: Option<ReactionKind>,
	/// Whether any reaction is still active or recovering.
	pub active: bool,
}

/// Three independent critically-damped springs tracking a 3D recoil vector.
#[derive(Clone, Copy, Debug, Default)]
struct Spring3([Spring; 3]);

impl Spring3 {
	const fn at(&self) -> Vec3 {
		Vec3::new(self.0[0].at, self.0[1].at, self.0[2].at)
	}

	const fn speed(&self) -> Vec3 {
		Vec3::new(self.0[0].speed, self.0[1].speed, self.0[2].speed)
	}

	fn set_speed(&mut self, velocity: Vec3) {
		for (spring, value) in self.0.iter_mut().zip(velocity.to_array()) {
			spring.speed = value;
		}
	}

	/// Adds an impulse velocity while keeping the projected peak displacement
	/// smoothly bounded within `max_peak`.
	fn kick(&mut self, velocity: Vec3, pull: f32, max_peak: f32) {
		let scale = E * pull;
		let projected = self.at() + (self.speed() + velocity) / scale;
		let capped = soft_cap_vec(projected, max_peak);
		self.set_speed((capped - self.at()) * scale);
	}

	fn follow_zero(&mut self, pull: f32, step: f32) {
		for spring in &mut self.0 {
			spring.follow(0.0, pull, step);
		}
	}

	fn is_settled(&self, pull: f32) -> bool {
		self.at().length_squared() < SETTLED * SETTLED
			&& self.speed().length_squared() < (SETTLED * pull) * (SETTLED * pull)
	}

	const fn zero(&mut self) {
		*self = Self([Spring::still(0.0); 3]);
	}
}

/// One independent spring channel for a single [`ReactionKind`].
#[derive(Clone, Copy, Debug)]
struct Channel {
	active: bool,
	pull: f32,
	body: Spring3,
	head: Spring3,
	arm: Spring3,
	twist: Spring,
}

impl Channel {
	const fn for_kind(kind: ReactionKind) -> Self {
		let profile = kind.profile();

		Self {
			active: false,
			pull: SETTLE_PRODUCT / profile.duration,
			body: Spring3([Spring::still(0.0); 3]),
			head: Spring3([Spring::still(0.0); 3]),
			arm: Spring3([Spring::still(0.0); 3]),
			twist: Spring::still(0.0),
		}
	}

	/// Injects a velocity impulse so the critically-damped oscillator arcs
	/// smoothly from 0 to a peak of `intensity` without a position pop.
	fn inject(
		&mut self,
		dir: Vec3,
		intensity: f32,
		twist: f32,
		duration: Option<f32>,
		profile: &Profile,
	) {
		self.pull = profile.pull(duration);
		let body_pull = self.pull;
		let head_pull = body_pull * profile.head_ratio;
		let arm_pull = body_pull * profile.arm_ratio;

		self.body
			.kick(dir * (intensity * E * body_pull), body_pull, MAX_STACK);
		self.head
			.kick(dir * (intensity * E * head_pull), head_pull, MAX_STACK);
		self.arm
			.kick(dir * (intensity * E * arm_pull), arm_pull, MAX_STACK);

		let scale = E * body_pull;
		let projected_twist =
			self.twist.at + (self.twist.speed + twist * intensity * scale) / scale;
		let capped_twist = soft_cap_scalar(projected_twist, MAX_STACK);
		self.twist.speed = (capped_twist - self.twist.at) * scale;
		self.active = true;
	}

	/// Advances the channel by `step` seconds. Returns whether it remains active.
	fn step(&mut self, step: f32, profile: &Profile) -> bool {
		if !self.active {
			return false;
		}

		let body_pull = self.pull;
		let head_pull = body_pull * profile.head_ratio;
		let arm_pull = body_pull * profile.arm_ratio;

		self.body.follow_zero(body_pull, step);
		self.head.follow_zero(head_pull, step);
		self.arm.follow_zero(arm_pull, step);
		self.twist.follow(0.0, body_pull, step);

		let twist_settled =
			self.twist.at.abs() < SETTLED && self.twist.speed.abs() < SETTLED * body_pull;

		if self.body.is_settled(body_pull)
			&& self.head.is_settled(head_pull)
			&& self.arm.is_settled(arm_pull)
			&& twist_settled
		{
			self.body.zero();
			self.head.zero();
			self.arm.zero();
			self.twist = Spring::still(0.0);
			self.active = false;
		}

		self.active
	}

	/// Current normalized strength of this channel, in `0..=1`.
	fn weight(&self) -> f32 {
		if !self.active {
			return 0.0;
		}

		self.body
			.at()
			.length()
			.max(self.head.at().length())
			.max(self.arm.at().length() * ARM_WEIGHT_SHARE)
			.max(self.twist.at.abs())
			.clamp(0.0, 1.0)
	}
}

/// Impulses queued during `FixedUpdate` before the next character step.
#[derive(Clone, Copy, Debug, Default)]
struct Pending {
	world: Vec3,
	local: Vec3,
	twist: f32,
	duration: Option<f32>,
	has_any: bool,
}

impl Pending {
	fn add(&mut self, clean: CleanReaction) {
		let weighted = clean.direction * clean.intensity;

		if clean.local {
			self.local += weighted;
		} else {
			self.world += weighted;
		}

		self.twist = (self.twist + clean.twist * clean.intensity).clamp(-1.0, 1.0);

		if clean.duration.is_some() {
			self.duration = clean.duration;
		}

		self.has_any = true;
	}

	/// Resolves world + local impulses into model space and clears the slot.
	fn take_in_model(&mut self, place: &Transform3d) -> Option<(Vec3, f32, f32, Option<f32>)> {
		if !self.has_any {
			return None;
		}

		let pending = std::mem::take(self);
		let inv_rot = place.rotation.normalize().conjugate();
		let combined = inv_rot * pending.world + pending.local;
		let length = combined.length();

		if !length.is_finite() || length <= MIN_COMBINED_LENGTH {
			return None;
		}

		let dir = combined / length;
		let intensity = length.clamp(0.0, 1.0);
		let twist = (pending.twist / intensity.max(MIN_INTENSITY_FLOOR)).clamp(-1.0, 1.0);

		Some((dir, intensity, twist, pending.duration))
	}
}

/// All layered physical reactions on one [`Character`](super::Character).
#[derive(Clone, Copy, Debug)]
pub(super) struct Reactions {
	channels: [Channel; KINDS],
	pending: [Pending; KINDS],
	state: ReactionState,
}

impl Default for Reactions {
	fn default() -> Self {
		Self {
			channels: ReactionKind::ALL.map(Channel::for_kind),
			pending: [Pending::default(); KINDS],
			state: ReactionState::default(),
		}
	}
}

impl Reactions {
	/// Queues a physical reaction for the next fixed step.
	pub fn push(&mut self, reaction: Reaction) {
		if let Some(clean) = reaction.sanitize() {
			self.pending[clean.kind.index()].add(clean);
		}
	}

	pub const fn state(&self) -> ReactionState {
		self.state
	}

	pub const fn weight(&self) -> f32 {
		self.state.weight
	}

	fn is_idle(&self) -> bool {
		!self.state.active
			&& self.pending.iter().all(|pending| !pending.has_any)
			&& self.channels.iter().all(|channel| !channel.active)
	}

	/// Advances every reaction channel and layers the combined recoil onto
	/// `pose`. Leaves `pose` untouched when no reaction is active.
	pub fn step(
		&mut self,
		seconds: f32,
		place: &Transform3d,
		grounded: Option<bool>,
		body: &Body,
		pose: &mut Pose,
	) {
		if self.is_idle() || !seconds.is_finite() || seconds <= 0.0 {
			return;
		}

		let mut strongest = (0.0_f32, None);
		let mut any_active = false;

		for kind in ReactionKind::ALL {
			if let Some(weight) = self.step_channel(kind, seconds, place) {
				any_active = true;

				if weight > strongest.0 || strongest.1.is_none() {
					strongest = (weight, Some(kind));
				}
			}
		}

		self.state = ReactionState {
			weight: strongest.0,
			kind: strongest.1.filter(|_| any_active),
			active: any_active,
		};

		if !any_active {
			return;
		}

		let frame = Frame::from_pose(body, pose);
		let effect = Effect::combine(&self.channels, &frame);
		apply_hips(body, pose, grounded, &effect);
		apply_spine(body, pose, &effect);
		apply_shoulders(body, pose, &frame, &effect);
		apply_head(body, pose, &effect);
		apply_arms(body, pose, &frame, &effect);
	}

	fn step_channel(
		&mut self,
		kind: ReactionKind,
		seconds: f32,
		place: &Transform3d,
	) -> Option<f32> {
		let index = kind.index();
		let profile = kind.profile();

		if let Some((dir, intensity, twist, duration)) = self.pending[index].take_in_model(place) {
			self.channels[index].inject(dir, intensity, twist, duration, &profile);
		}

		self.channels[index]
			.step(seconds, &profile)
			.then(|| self.channels[index].weight())
	}
}

/// Horizontal facing axes of the body in model space.
#[derive(Clone, Copy, Debug)]
struct Frame {
	ahead: Vec3,
	left: Vec3,
}

impl Frame {
	fn from_pose(body: &Body, pose: &Pose) -> Self {
		let ahead = pose.turns[0] * body.hips_turn.conjugate() * Vec3::Z;
		let ahead = level(ahead).normalize_or(Vec3::Z);

		Self {
			ahead,
			left: Vec3::Y.cross(ahead),
		}
	}
}

/// Combined, anatomically bounded offsets to apply across the skeleton.
#[derive(Clone, Copy, Debug, Default)]
struct Effect {
	/// Pelvis horizontal shift, in leg lengths.
	hip_shift: Vec3,
	/// Pelvis vertical drop (positive = down), in leg lengths.
	hip_drop: f32,
	/// Pelvis axis-angle turn in model space.
	pelvis_turn: Vec3,
	/// Spine axis-angle turn in model space.
	spine_turn: Vec3,
	/// Neck + head axis-angle turn in model space.
	head_turn: Vec3,
	/// Upward clavicle shrug, in radians.
	shrug: f32,
	/// Signed lateral push bias (`+` pushed left, `-` pushed right).
	lateral: f32,
	/// Forward/backward push bias (`+` pushed forward, `-` pushed backward).
	forward: f32,
	/// Outward upper-arm balance flare, in radians.
	arm_flare: f32,
	/// Forward/backward arm counter-swing magnitude, in radians.
	arm_swing: f32,
	/// Protective elbow bend, in radians.
	forearm_bend: f32,
}

impl Effect {
	fn combine(channels: &[Channel; KINDS], frame: &Frame) -> Self {
		let mut out = Self::default();

		for kind in ReactionKind::ALL {
			let channel = &channels[kind.index()];

			if !channel.active {
				continue;
			}

			out.accumulate(channel, &kind.profile(), frame);
		}

		out.clamp()
	}

	fn accumulate(&mut self, channel: &Channel, profile: &Profile, frame: &Frame) {
		let body = channel.body.at();
		let head = channel.head.at();
		let arm = channel.arm.at();
		let body_xz = level(body);
		let head_xz = level(head);
		let body_mag = body.length();
		let arm_mag = arm.length();

		let side = body_xz.dot(frame.left);
		let ahead = body_xz.dot(frame.ahead);
		let twist = channel.twist.at + side * profile.lateral_twist;

		// `Vec3::Y.cross(dir_xz)` tilts `+Y` directly toward `dir_xz` in 360 deg.
		let body_tilt = Vec3::Y.cross(body_xz) - frame.left * (body.y * BODY_VERTICAL_PITCH);
		let head_tilt = Vec3::Y.cross(head_xz) - frame.left * (head.y * HEAD_VERTICAL_PITCH);

		self.hip_shift += body_xz * profile.hip_shift;
		self.hip_drop += (body_mag + (-body.y).max(0.0) * DOWN_DROP_GAIN) * profile.hip_drop;
		self.pelvis_turn += body_tilt * profile.pelvis_tilt
			+ Vec3::Y * (twist * profile.pelvis_tilt * PELVIS_TWIST_SHARE);
		self.spine_turn += body_tilt * profile.spine_lean + Vec3::Y * (twist * profile.spine_twist);
		self.head_turn += head_tilt * profile.head_lean + Vec3::Y * (twist * profile.head_twist);
		self.shrug += (body_mag + body.y.max(0.0) * UP_SHRUG_GAIN) * profile.shrug;
		self.lateral += side;
		self.forward += ahead;
		self.arm_flare += arm_mag * profile.arm_flare;
		self.arm_swing += arm_mag * profile.arm_swing;
		self.forearm_bend += arm_mag * profile.forearm_bend;
	}

	fn clamp(mut self) -> Self {
		self.hip_shift = soft_cap_vec(self.hip_shift, MAX_HIP_SHIFT);
		self.hip_drop = soft_cap_scalar(self.hip_drop, MAX_HIP_DROP).max(0.0);
		self.pelvis_turn = soft_cap_vec(self.pelvis_turn, MAX_PELVIS_TURN);
		self.spine_turn = soft_cap_vec(self.spine_turn, MAX_SPINE_TURN);
		self.head_turn = soft_cap_vec(self.head_turn, MAX_HEAD_TURN);
		self.shrug = soft_cap_scalar(self.shrug, MAX_SHRUG).max(0.0);
		self.lateral = self.lateral.clamp(-1.0, 1.0);
		self.forward = self.forward.clamp(-1.0, 1.0);
		self.arm_flare = soft_cap_scalar(self.arm_flare, MAX_ARM_TURN).max(0.0);
		self.arm_swing = soft_cap_scalar(self.arm_swing, MAX_ARM_TURN).max(0.0);
		self.forearm_bend = soft_cap_scalar(self.forearm_bend, MAX_FOREARM_TURN).max(0.0);
		self
	}
}

/// Shifts and tilts the pelvis while preserving foot positions when upright on
/// legs.
fn apply_hips(body: &Body, pose: &mut Pose, grounded: Option<bool>, effect: &Effect) {
	let shift = (effect.hip_shift + Vec3::NEG_Y * effect.hip_drop) * body.leg_length;

	let Some(legs) = &body.legs else {
		pose.hips += shift;
		pose.turns[0] = (rotation(effect.pelvis_turn) * pose.turns[0]).normalize();
		return;
	};

	if grounded == Some(false) {
		pose.turns[0] =
			(rotation(effect.pelvis_turn * SEATED_PELVIS_SHARE) * pose.turns[0]).normalize();
		return;
	}

	let limbs = [0, 1].map(|side| Limb::read(body, &legs[side], pose));
	let support = upright_support(&limbs);

	if support <= 0.0 {
		pose.turns[0] =
			(rotation(effect.pelvis_turn * SEATED_PELVIS_SHARE) * pose.turns[0]).normalize();
		return;
	}

	shift_hips_with_legs(
		body.leg_length,
		(legs, &limbs),
		pose,
		shift * support,
		effect.pelvis_turn * support,
	);
}

fn shift_hips_with_legs(
	leg: f32,
	(legs, limbs): (&[Leg; 2], &[Limb; 2]),
	pose: &mut Pose,
	shift: Vec3,
	turn: Vec3,
) {
	let spin = rotation(turn);
	let mut moved = limbs.map(|limb| limb.carried(pose.hips, spin, shift));
	let extra_down = moved
		.iter()
		.zip(limbs)
		.map(|(moved, limb)| moved.too_high(limb.ankle, limb.stretch().max(LEG_REACH)))
		.fold(0.0_f32, f32::max)
		.min(MAX_SINK * leg);
	let down = Vec3::NEG_Y * extra_down;

	pose.hips += shift + down;
	pose.turns[0] = (spin * pose.turns[0]).normalize();

	for ((moved, limb), leg) in moved.iter_mut().zip(limbs).zip(legs) {
		moved.place(leg, down, limb.ankle, limb.foot, limb.toes);
		moved.write(leg, pose);
	}
}

/// How much at least one leg stands upright (distinguishes standing/walking
/// from sitting).
fn upright_support(limbs: &[Limb; 2]) -> f32 {
	let [left, right] =
		limbs.map(|limb| (limb.hip.y - limb.ankle.y) / limb.reach().max(MIN_INTENSITY_FLOOR));
	let best = left.max(right);
	smooth((best - UPRIGHT.0) / (UPRIGHT.1 - UPRIGHT.0))
}

/// Progressive spine bend and twist, weighting upper chest slightly more than
/// lower lumbar bones.
fn apply_spine(body: &Body, pose: &mut Pose, effect: &Effect) {
	let spine = &body.upper.spine;

	if spine.is_empty() || effect.spine_turn.length_squared() < MIN_TURN_SQ {
		return;
	}

	let count = spine.len();
	let denom = (count.saturating_sub(1)).max(1) as f32;
	let total: f32 = (0..count)
		.map(|index| 1.0 + SPINE_UPPER_BIAS * (index as f32 / denom))
		.sum();

	for (index, bone) in spine.iter().enumerate() {
		let share = (1.0 + SPINE_UPPER_BIAS * (index as f32 / denom)) / total;
		turn_by(body, pose, *bone, effect.spine_turn * share);
	}
}

/// Clavicle shrug and asymmetric shoulder roll under impact.
fn apply_shoulders(body: &Body, pose: &mut Pose, frame: &Frame, effect: &Effect) {
	let Some(shoulders) = &body.upper.shoulders else {
		return;
	};

	for (shoulder, side) in shoulders.iter().zip([1.0_f32, -1.0]) {
		// The side struck or pushed away lifts slightly higher for balance.
		let bias = 1.0 + SHOULDER_SIDE_BIAS * (side * effect.lateral);
		let shrug = frame.ahead * (side * effect.shrug * bias);
		// Shove from front rolls shoulders slightly forward; from back pulls them back.
		let roll = Vec3::Y * (-side * effect.forward * effect.shrug * SHOULDER_ROLL_GAIN);
		turn_by(body, pose, shoulder.bone, shrug + roll);
	}
}

/// Neck and head whip/flinch on top of spine lean.
fn apply_head(body: &Body, pose: &mut Pose, effect: &Effect) {
	let neck = &body.upper.neck;

	if neck.is_empty() || effect.head_turn.length_squared() < MIN_TURN_SQ {
		return;
	}

	let share = 1.0 / neck.len() as f32;

	for bone in neck {
		turn_by(body, pose, *bone, effect.head_turn * share);
	}
}

/// Counter-balancing arm flare, swing, and protective forearm bend.
fn apply_arms(body: &Body, pose: &mut Pose, frame: &Frame, effect: &Effect) {
	let Some(arms) = &body.arms else {
		return;
	};

	for (arm, side) in arms.pair.iter().zip([1.0_f32, -1.0]) {
		if let Some(arm) = arm {
			apply_arm(body, pose, frame, arm, side, effect);
		}
	}
}

fn apply_arm(body: &Body, pose: &mut Pose, frame: &Frame, arm: &Arm, side: f32, effect: &Effect) {
	// Arm on the push side flares wider for balance.
	let flare_bias = 1.0 + ARM_SIDE_BIAS * (side * effect.lateral).max(ARM_SIDE_FLOOR);
	let flare = frame.ahead * (side * effect.arm_flare * flare_bias);
	// Negative rotation around `+X` (`left`) swings hanging arms forward (`+Z`).
	let forward_bias = if effect.forward < 0.0 {
		1.0
	} else {
		FORWARD_SWING_SHARE
	};
	let swing = -frame.left * (effect.arm_swing * forward_bias);
	turn_by(body, pose, arm.upper, flare + swing);

	if effect.forearm_bend > MIN_FOREARM_BEND {
		turn_by(body, pose, arm.fore, -frame.left * effect.forearm_bend);
	}
}

/// Smoothly saturates `value` to `(-limit, limit)` while staying linear up to
/// 80% of `limit` (so single full-intensity impulses hit their exact peak).
fn soft_cap_scalar(value: f32, limit: f32) -> f32 {
	let knee = limit * SOFT_CAP_KNEE;
	let head = limit * SOFT_CAP_HEAD;

	if value.abs() <= knee || head <= SOFT_CAP_EPS {
		return value;
	}

	let excess = (value.abs() - knee) / head;
	value.signum() * (knee + head * excess.tanh())
}

/// Smoothly saturates vector magnitude to `limit` while preserving direction.
fn soft_cap_vec(value: Vec3, limit: f32) -> Vec3 {
	let length = value.length();

	if length <= limit * SOFT_CAP_KNEE || limit <= SOFT_CAP_EPS {
		return value;
	}

	value * (soft_cap_scalar(length, limit) / length)
}

#[cfg(test)]
mod tests {
	use super::*;

	const STEP: f32 = 1.0 / 60.0;
	const TEST_INTENSITY: f32 = 0.8;
	const PEAK_TOLERANCE: f32 = 0.04;
	const MAX_SETTLE_STEPS: usize = 300;
	const BARRAGE_STEPS: usize = 60;
	const STACK_MARGIN: f32 = 0.05;
	const EXTREME_INTENSITY: f32 = 99.0;
	const LONG_VECTOR_SCALE: f32 = 10.0;
	const NEGATIVE_INTENSITY: f32 = -0.5;
	const MIN_SETTLE_SHARE: f32 = 0.5;

	fn settle_seconds(kind: ReactionKind) -> f32 {
		let profile = kind.profile();
		let mut channel = Channel::for_kind(kind);
		channel.inject(Vec3::NEG_Z, 1.0, 0.0, None, &profile);

		for step in 1..=MAX_SETTLE_STEPS {
			if !channel.step(STEP, &profile) {
				return step as f32 * STEP;
			}
		}

		panic!("{kind:?} did not settle");
	}

	#[test]
	fn invalid_inputs_are_safely_ignored() {
		let bad = [
			Reaction::shove(Vec3::ZERO, 1.0),
			Reaction::shove(Vec3::NAN, 1.0),
			Reaction::shove(Vec3::splat(f32::INFINITY), 1.0),
			Reaction::shove(Vec3::NEG_Z, 0.0),
			Reaction::shove(Vec3::NEG_Z, NEGATIVE_INTENSITY),
			Reaction::shove(Vec3::NEG_Z, f32::NAN),
			Reaction::shove(Vec3::NEG_Z, f32::INFINITY),
		];

		for reaction in bad {
			assert!(reaction.sanitize().is_none(), "{reaction:?}");
		}

		let clean = Reaction::stumble(Vec3::Z * LONG_VECTOR_SCALE, EXTREME_INTENSITY)
			.twist(f32::NAN)
			.over(f32::INFINITY)
			.sanitize()
			.unwrap();
		assert_eq!(clean.intensity, 1.0);
		assert_eq!(clean.twist, 0.0);
		assert_eq!(clean.duration, None);
		assert!((clean.direction - Vec3::Z).length() < SOFT_CAP_EPS);
	}

	#[test]
	fn critically_damped_impulse_peaks_at_intensity_and_settles_to_zero() {
		for kind in ReactionKind::ALL {
			let profile = kind.profile();
			let mut channel = Channel::for_kind(kind);
			channel.inject(Vec3::NEG_Z, TEST_INTENSITY, 0.0, None, &profile);

			let mut peak = 0.0_f32;
			let mut settled_at = None;

			for step in 1..=MAX_SETTLE_STEPS {
				let active = channel.step(STEP, &profile);
				let length = channel.body.at().length();
				assert!(length.is_finite());
				peak = peak.max(length);

				if !active && settled_at.is_none() {
					settled_at = Some(step as f32 * STEP);
					break;
				}
			}

			assert!(
				(peak - TEST_INTENSITY).abs() < PEAK_TOLERANCE,
				"{kind:?}: {peak}"
			);
			let settled_at = settled_at.expect("channel settles within window");
			assert!(
				settled_at > profile.duration * MIN_SETTLE_SHARE,
				"{kind:?}: {settled_at}"
			);
			assert_eq!(channel.weight(), 0.0);
			assert_eq!(channel.body.at(), Vec3::ZERO);
		}
	}

	#[test]
	fn sting_recovers_faster_than_shove_and_shove_faster_than_stumble() {
		let sting = settle_seconds(ReactionKind::Sting);
		let shove = settle_seconds(ReactionKind::Shove);
		let stumble = settle_seconds(ReactionKind::Stumble);
		assert!(
			sting < shove && shove < stumble,
			"{sting} < {shove} < {stumble}"
		);
	}

	#[test]
	fn repeated_impulses_stay_bounded_and_finite() {
		let profile = ReactionKind::Shove.profile();
		let mut channel = Channel::for_kind(ReactionKind::Shove);

		for _ in 0..BARRAGE_STEPS {
			channel.inject(Vec3::NEG_Z, 1.0, 1.0, None, &profile);
			channel.step(STEP, &profile);
			assert!(channel.body.at().is_finite());
			assert!(channel.body.at().length() <= MAX_STACK + STACK_MARGIN);
			assert!(channel.weight() <= 1.0);
		}
	}

	#[test]
	fn reactions_state_is_copy_and_heap_free() {
		fn assert_copy<T: Copy>() {}

		assert_copy::<Reactions>();
		assert_copy::<Reaction>();
		assert_copy::<ReactionState>();
	}
}
