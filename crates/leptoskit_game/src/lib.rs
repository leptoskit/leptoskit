//! <!-- {=gameSummary|trim|linePrefix:"//! ":true} -->
//!
//! High-performance 3D and 2D game engine for leptoskit combining a safe-Rust Archetype
//! ECS, modular `GameApp` schedules, physics, and `wgpu` rendering in a desktop window or a
//! browser canvas with ordinary leptoskit builder components (`View`, `Text`, `Button`,
//! Tailwind) as HUDs and menus over the game world.
//!
//! <!-- {/gameSummary} -->
//!
//! A high-performance 3D and 2D game engine for leptoskit.
//!
//! Gameplay stays pure Rust, powered by a cache-friendly, safe-Rust Archetype
//! ECS ([`ecs`]), modular [`GameApp`] schedules and [`GamePlugin`]s,
//! double-buffered [`Events`], and Godot-style names, groups, and synchronous
//! signal observers.
//!
//! Menus and HUDs are ordinary leptoskit components (`View`, `Text`, `Button`,
//! Tailwind classes). Each frame the host commits that tree through
//! [`leptoskit_native::NativeSurface`], the same mutation plan the native
//! backends apply, and draws the resulting interface over the game world.
//! There is no second UI language and no second compiler.
//!
//! Quick-start gameplay can also implement [`Game`] with [`Game::setup`] and
//! [`Game::tick`]; messages a button posts with [`post`] arrive on the
//! following tick.

pub mod anim_ik;
pub mod audio;
mod camera_cut;
pub mod character;
mod collider_index;
#[cfg(test)]
mod dice;
pub mod ecs;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod font;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod frame_bench;
pub mod hierarchy;
#[cfg(not(target_arch = "wasm32"))]
mod host;
mod inbox;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod interpolate;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod overlay;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod parts;
pub mod parts_bodies;
pub mod physics;
mod pointer;
mod project;
mod propagate;
#[cfg(test)]
mod random_world;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod raster;
#[cfg(any(
	all(feature = "web", target_arch = "wasm32"),
	all(
		feature = "window",
		any(target_os = "linux", target_os = "macos", windows)
	)
))]
mod realtime;
pub mod render3d;
mod render_stats;
#[cfg(not(target_arch = "wasm32"))]
mod scene;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod scene_sync;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod sim;
pub mod triangle_mesh;
#[cfg_attr(all(target_arch = "wasm32", not(feature = "web")), allow(dead_code))]
mod water;
mod world;

#[allow(deprecated)]
pub use anim_ik::BlendSpace1D;
#[allow(deprecated)]
pub use anim_ik::BlendSpace2D;
#[allow(deprecated)]
pub use anim_ik::FabrikSolver;
#[allow(deprecated)]
pub use anim_ik::PoseTransform;
#[allow(deprecated)]
pub use anim_ik::SkeletonPose;
#[allow(deprecated)]
pub use anim_ik::TwoBoneIkResult;
#[allow(deprecated)]
pub use anim_ik::solve_two_bone_ik;
pub use audio::AudioClip;
pub use audio::AudioClipId;
pub use audio::AudioListener;
pub use audio::AudioMixer;
pub use audio::AudioPlugin;
pub use audio::SpatialAudioSource;
pub use audio::SpatialGain;
pub use audio::compute_spatial_gain;
pub use audio::sync_spatial_audio;
pub use camera_cut::CameraCut;
pub use character::ArmNames;
pub use character::Body;
pub use character::BodyNames;
pub use character::Character;
pub use character::CharacterPlugin;
pub use character::Cue;
pub use character::Footing;
pub use character::Gaze;
pub use character::Hand;
pub use character::LegNames;
pub use character::Letter;
pub use character::Motion;
pub use character::Motions;
pub use character::Reach;
pub use character::ShapeCap;
pub use character::Speech;
pub use character::Stride;
pub use character::Touch;
pub use character::TwistNames;
pub use ecs::Added;
pub use ecs::ArchetypeId;
pub use ecs::Bundle;
pub use ecs::Changed;
pub use ecs::Commands;
pub use ecs::Component;
pub use ecs::ComponentId;
pub use ecs::ComponentTicks;
pub use ecs::EcsReadView;
pub use ecs::Entity;
pub use ecs::EventCursor;
pub use ecs::EventId;
pub use ecs::Events;
pub use ecs::GameApp;
pub use ecs::GamePlugin;
pub use ecs::Mut;
pub use ecs::NextState;
pub use ecs::ObserverId;
pub use ecs::QueryFilter;
pub use ecs::QueryPlan;
pub use ecs::ReadQuery;
pub use ecs::Schedule;
pub use ecs::Stage;
pub use ecs::State;
pub use ecs::SystemAccess;
pub use ecs::SystemConfig;
pub use ecs::Time;
pub use ecs::Trigger;
pub use ecs::With;
pub use ecs::Without;
pub use ecs::WriteQuery;
/// The vector and rotation types in this API, so a game needs no version of its
/// own to match.
pub use glam;
pub use hierarchy::Children;
pub use hierarchy::GlobalTransform;
pub use hierarchy::Parent;
pub use hierarchy::Transform3d;
pub use hierarchy::TransformHierarchyPlugin;
pub use hierarchy::detach_parent;
pub use hierarchy::propagate_transforms;
pub use hierarchy::set_parent;
#[cfg(not(target_arch = "wasm32"))]
pub use host::Options;
#[cfg(not(target_arch = "wasm32"))]
pub use host::Painter;
#[cfg(not(target_arch = "wasm32"))]
pub use host::Report;
#[cfg(not(target_arch = "wasm32"))]
pub use host::run;
#[cfg(not(target_arch = "wasm32"))]
pub use host::run_with;
pub use inbox::GameSender;
pub use inbox::clear_posts;
pub use inbox::post;
pub use interpolate::Interpolation;
pub use leptoskit_3d;
pub use leptoskit_3d::TextureStats;
pub use parts::Part3d;
pub use parts::Parts3d;
pub use parts_bodies::DEFAULT_WAKE_IMPACT_SPEED;
pub use parts_bodies::FractureError;
pub use parts_bodies::FractureGroup;
pub use parts_bodies::FractureOptions;
pub use parts_bodies::FractureReport;
pub use parts_bodies::FractureState;
pub use parts_bodies::PartBody;
pub use parts_bodies::PartBodyPlugin;
pub use parts_bodies::PartBodyState;
pub use parts_bodies::PartColliderSpec;
pub use parts_bodies::PartSettledEvent;
pub use parts_bodies::PartSpec;
pub use parts_bodies::PartWokenEvent;
pub use parts_bodies::PartsFracturedEvent;
pub use parts_bodies::PreviousTransform;
pub use parts_bodies::SleepPolicy;
pub use parts_bodies::break_into_parts;
pub use parts_bodies::despawn_fracture_group;
pub use parts_bodies::reabsorb_sleeping_parts;
pub use parts_bodies::settle_part_body;
pub use parts_bodies::snapshot_previous_transforms;
pub use parts_bodies::wake_fracture_group;
pub use parts_bodies::wake_part_body;
pub use parts_bodies::wake_struck_still_parts;
pub use physics::BodyKind;
pub use physics::CharacterController;
pub use physics::CharacterMoveResult;
pub use physics::Collider;
pub use physics::ColliderShape;
pub use physics::CollisionEvent;
pub use physics::CompoundCollider;
pub use physics::CompoundPart;
pub use physics::PhysicsConfig;
pub use physics::PhysicsPlugin;
pub use physics::PhysicsRaycastHit;
pub use physics::RigidBody;
pub use physics::apply_impulse_at_point;
pub use physics::body_center_of_mass;
pub use physics::is_body_sleeping;
pub use physics::move_character;
pub use physics::physics_raycast;
pub use physics::physics_sphere_cast;
pub use physics::step_physics;
pub use physics::wake_body;
pub use pointer::Pointer;
pub use project::Camera;
#[cfg(all(feature = "web", target_arch = "wasm32"))]
pub use realtime::web::GameCanvas;
#[cfg(all(feature = "web", target_arch = "wasm32"))]
pub use realtime::web::RunningGame;
#[cfg(all(
	feature = "window",
	any(target_os = "linux", target_os = "macos", windows)
))]
pub use realtime::window::CloseWindow;
#[cfg(all(
	feature = "window",
	any(target_os = "linux", target_os = "macos", windows)
))]
pub use realtime::window::GameWindow;
pub use render_stats::RenderStats;
pub use render3d::Animation3d;
pub use render3d::Camera3d;
pub use render3d::DirectionalLight3d;
#[cfg(not(target_arch = "wasm32"))]
pub use render3d::GameRenderer3d;
#[cfg(not(target_arch = "wasm32"))]
pub use render3d::GameSession;
pub use render3d::LightProbes3d;
pub use render3d::Mesh3d;
pub use render3d::PointLight3d;
pub use render3d::Render3dSettings;
pub use render3d::SpotLight3d;
pub use render3d::WorldUiHit;
pub use render3d::WorldUiPanelId;
pub use render3d::WorldUiQuad;
pub use render3d::WorldUiStore;
pub use render3d::WorldUiSurface;
pub use render3d::intersect_world_ui_quad;
pub use render3d::raycast_world_ui;
pub use scene_sync::SceneSync;
pub use sim::Game;
pub use sim::Input;
pub use sim::Sim;
pub use triangle_mesh::MeshCollider;
pub use triangle_mesh::TriangleMesh;
pub use triangle_mesh::TriangleMeshError;
/// The winit [`GameWindow`] is built on, for the events
/// [`GameWindow::on_event`] hands over.
#[cfg(all(
	feature = "window",
	any(target_os = "linux", target_os = "macos", windows)
))]
pub use winit;
pub use world::Mesh;
pub use world::Prop;
pub use world::TICK_HZ;
pub use world::Transform;
pub use world::Value;
pub use world::World;
pub use world::parse_hex;

/// A failure while parsing arguments, painting, or writing a frame.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
	/// A zero frame count or a zero edge.
	#[error("frames, width, and height must be greater than zero")]
	Empty,
	/// The frame is larger than the host allows.
	#[error("width and height must be at most 4096")]
	TooLarge,
	/// `--tap` needs a later tick to deliver the press.
	#[error("`--tap` needs at least two frames so the press reaches a tick")]
	TapFrames,
	/// An argument this host does not recognise.
	#[error("unknown argument `{0}`")]
	Argument(String),
	/// A flag that needs a value was the last argument.
	#[error("missing value for `{0}`")]
	Missing(&'static str),
	/// A numeric flag was not a whole number.
	#[error("`{flag}` expected a whole number, got `{value}`")]
	Number {
		/// The flag.
		flag: &'static str,
		/// The text that was passed.
		value: String,
	},
	/// `--painter` was not `auto`, `gpu`, or `cpu`.
	#[error("unknown painter `{0}` (expected auto, gpu, or cpu)")]
	Painter(String),
	/// No committed control has this text or accessibility label.
	#[error("no control labeled `{0}`")]
	Label(String),
	/// The control has no clickable frame.
	#[error("the control labeled `{0}` has no frame")]
	Frame(String),
	/// wgpu refused to draw, and the caller asked for the GPU painter only.
	#[error("gpu painter failed: {0}")]
	Gpu(String),
	/// The window or canvas the game runs in could not be opened or watched.
	#[error("the game's window failed: {0}")]
	Window(String),
	/// The file of a font is not one the interface can be drawn in.
	#[error("the font cannot be used: {0}")]
	Font(#[from] leptoskit_canvas::FontError),
	/// The 3D scene refused a model.
	#[error("the scene refused a model: {0}")]
	Scene(String),
	/// A [`Parts3d`] asks for what its entity's model cannot do.
	#[error("entity {entity} cannot change the part `{part}` of its model: {why}")]
	Part {
		/// The entity with the model.
		entity: Entity,
		/// The name of the part.
		part: String,
		/// What is wrong with it.
		why: &'static str,
	},
	/// A model's skeleton or clips do not fit what a character needs.
	#[error("the character could not be made: {0}")]
	Character(String),
	/// The PNG could not be created.
	#[error("could not write {path}: {source}")]
	Write {
		/// The destination.
		path: std::path::PathBuf,
		/// The filesystem error.
		#[source]
		source: std::io::Error,
	},
	/// The PNG encoder rejected the pixels.
	#[error("could not encode {path}: {message}")]
	Encode {
		/// The destination.
		path: std::path::PathBuf,
		/// The encoder's message.
		message: String,
	},
}
