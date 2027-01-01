//! The fixed step, and the actions and messages a tick reads.

use std::collections::BTreeSet;
use std::marker::PhantomData;

use crate::inbox::GameSender;
use crate::inbox::deliver;
use crate::world::World;

/// What a tick can read: held and newly pressed actions, and messages posted
/// since the last tick.
#[derive(Debug, Default, Clone)]
pub struct Input {
	held: BTreeSet<String>,
	pressed: BTreeSet<String>,
	messages: Vec<String>,
	/// Messages no fixed step has read yet. A frame may run none.
	unstepped: Vec<String>,
}

impl Input {
	/// Whether `action` is down at the end of this tick.
	pub fn held(&self, action: &str) -> bool {
		self.held.contains(action)
	}

	/// Whether `action` went down since the previous tick.
	pub fn pressed(&self, action: &str) -> bool {
		self.pressed.contains(action)
	}

	/// Messages posted since the previous tick, in arrival order.
	pub fn messages(&self) -> &[String] {
		&self.messages
	}

	#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
	pub(crate) fn set_held(&mut self, actions: &[String]) {
		let desired: BTreeSet<String> = actions.iter().cloned().collect();

		for action in &desired {
			if self.held.insert(action.clone()) {
				self.pressed.insert(action.clone());
			}
		}

		self.held.retain(|action| desired.contains(action));
		self.pressed.retain(|action| self.held.contains(action));
	}

	/// Starts a frame with the messages posted since the last one. The frame's
	/// own stages read them now; the next fixed step reads them once, in this
	/// frame or a later one.
	pub(crate) fn receive(&mut self, messages: Vec<String>) {
		self.unstepped.extend_from_slice(&messages);
		self.messages = messages;
	}

	/// Carries on from the input `previous` frame left, keeping the messages
	/// its fixed steps never read.
	#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
	pub(crate) fn carry_on(&mut self, previous: &mut Self) {
		self.unstepped = std::mem::take(&mut previous.unstepped);
	}

	/// Shows the fixed step about to run the messages it has yet to read.
	pub(crate) fn before_step(&mut self) {
		std::mem::swap(&mut self.messages, &mut self.unstepped);
	}

	/// Shows the frame its own messages again.
	pub(crate) fn after_step(&mut self) {
		self.messages = std::mem::take(&mut self.unstepped);
	}
}

/// Gameplay. The body of `setup` and `tick` is ordinary Rust; it does not go
/// through the UI compiler.
pub trait Game {
	/// A short name printed by the run report.
	const ID: &'static str;

	/// Builds the world once.
	fn setup(world: &mut World);

	/// Advances one fixed step.
	fn tick(world: &mut World, input: &Input);
}

/// A running game. Rendering never changes it.
pub struct Sim<G: Game> {
	world: World,
	input: Input,
	game: PhantomData<G>,
}

impl<G: Game> Sim<G> {
	/// Runs [`Game::setup`].
	pub fn new() -> Self {
		let mut world = World::new();
		GameSender::open(&mut world);
		G::setup(&mut world);
		Self {
			world,
			input: Input::default(),
			game: PhantomData,
		}
	}

	/// The world `setup` and `tick` have built.
	pub fn world(&self) -> &World {
		&self.world
	}

	/// Holds `action` from now on. The next tick sees [`Input::pressed`] as
	/// well as [`Input::held`].
	pub fn hold(&mut self, action: impl Into<String>) {
		let action = action.into();

		if self.input.held.insert(action.clone()) {
			self.input.pressed.insert(action);
		}
	}

	/// Replaces the held set. Newly held names are also pressed for the next
	/// tick.
	pub fn set_held(&mut self, actions: &[String]) {
		let desired: BTreeSet<String> = actions.iter().cloned().collect();

		for action in &desired {
			if self.input.held.insert(action.clone()) {
				self.input.pressed.insert(action.clone());
			}
		}

		self.input.held.retain(|action| desired.contains(action));
		self.input
			.pressed
			.retain(|action| self.input.held.contains(action));
	}

	/// Releases `action` without a tick.
	pub fn release(&mut self, action: &str) {
		self.input.held.remove(action);
		self.input.pressed.remove(action);
	}

	/// One fixed step. Messages posted since the previous step arrive here.
	pub fn step(&mut self) {
		let input = &mut self.input;
		let _speaking = deliver(&mut self.world, |_, messages| input.messages = messages);
		G::tick(&mut self.world, &self.input);
		self.input.pressed.clear();
		self.input.messages.clear();
		self.world.advance();
	}

	/// Runs every step that fits in `milliseconds`.
	pub fn run(&mut self, milliseconds: f32) {
		let steps = (milliseconds * crate::world::TICK_HZ as f32 / 1000.0).floor();
		let steps = steps.max(0.0) as u32;

		for _ in 0..steps {
			self.step();
		}
	}
}

impl<G: Game> Default for Sim<G> {
	fn default() -> Self {
		Self::new()
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::clear_posts;
	use crate::post;

	struct Drift;

	/// Counts the messages it has read.
	struct Heard;

	impl Game for Heard {
		const ID: &'static str = "heard";

		fn setup(world: &mut World) {
			world.publish("messages", 0.0);
		}

		fn tick(world: &mut World, input: &Input) {
			let before = world.number("messages").unwrap_or(0.0);
			world.publish("messages", before + input.messages().len() as f64);
		}
	}

	impl Game for Drift {
		const ID: &'static str = "drift";

		fn setup(world: &mut World) {
			let _ = world.cube("player").at(0.0, 0.0, 0.0);
		}

		fn tick(world: &mut World, input: &Input) {
			if input.messages().iter().any(|message| message == "restart") {
				world.position_mut("player").unwrap()[0] = 0.0;
			} else if input.held("move") {
				world.position_mut("player").unwrap()[0] += world.dt();
			}

			if input.pressed("jump") {
				let jumps = world.number("jumps").unwrap_or(0.0);
				world.publish("jumps", jumps + 1.0);
			}
		}
	}

	#[test]
	fn a_message_reaches_one_fixed_step_and_one_frame() {
		use std::cell::RefCell;
		use std::rc::Rc;

		use crate::ecs::GameApp;
		use crate::ecs::Stage;

		type Seen = Rc<RefCell<Vec<String>>>;

		fn record(seen: &Seen) -> impl FnMut(&mut World) + 'static {
			let seen = Rc::clone(seen);
			move |world| {
				let input = world.get::<Input>().unwrap();
				seen.borrow_mut().extend_from_slice(input.messages());
			}
		}

		let stepped = Seen::default();
		let framed = Seen::default();
		let mut app = GameApp::new().with_fixed_hz(10);
		app.insert_resource(Input::default());
		app.add_fn(Stage::FixedUpdate, "step", record(&stepped));
		app.add_fn(Stage::Update, "frame", record(&framed));

		let mut frame = |dt: f32, message: &str| {
			let messages = match message {
				"" => Vec::new(),
				message => vec![message.to_owned()],
			};
			app.world_mut()
				.get_mut::<Input>()
				.unwrap()
				.receive(messages);
			app.update(dt);
		};

		// The display outruns the simulation: this frame has no fixed step.
		frame(0.04, "jump");
		assert!(stepped.borrow().is_empty());
		assert_eq!(*framed.borrow(), ["jump"]);

		frame(0.04, "duck");
		frame(0.04, "");
		assert_eq!(*stepped.borrow(), ["jump", "duck"]);
		assert_eq!(*framed.borrow(), ["jump", "duck"]);

		// The simulation catches up: only the first step reads the message.
		frame(0.1, "");
		frame(0.1, "land");
		assert_eq!(*stepped.borrow(), ["jump", "duck", "land"]);
	}

	#[test]
	fn a_new_game_does_not_read_what_a_stopped_one_left() {
		clear_posts();
		let mut stopped = Sim::<Drift>::new();
		stopped.step();
		post("restart");
		drop(stopped);

		let mut next = Sim::<Heard>::new();
		next.step();
		assert_eq!(next.world().number("messages"), Some(0.0));
	}

	#[test]
	fn a_message_reaches_the_newest_game_whichever_steps_first() {
		clear_posts();
		let mut older = Sim::<Heard>::new();
		let mut newer = Sim::<Heard>::new();
		post("jump");
		older.step();
		newer.step();
		assert_eq!(older.world().number("messages"), Some(0.0));
		assert_eq!(newer.world().number("messages"), Some(1.0));

		drop(newer);
		post("jump");
		older.step();
		assert_eq!(older.world().number("messages"), Some(1.0));
	}

	#[test]
	fn hold_is_an_edge_and_a_message_waits_for_the_next_tick() {
		clear_posts();
		let mut sim = Sim::<Drift>::new();
		sim.hold("move");
		sim.hold("move");
		sim.step();
		let once = sim.world().position("player").unwrap()[0];
		assert!((once - sim.world().dt()).abs() < 1e-5);
		sim.step();

		let twice = sim.world().position("player").unwrap()[0];
		assert!((twice - 2.0 * sim.world().dt()).abs() < 1e-5);

		sim.release("move");
		sim.hold("jump");
		sim.step();
		sim.step();
		assert_eq!(sim.world().number("jumps"), Some(1.0));

		post("restart");
		sim.step();
		assert_eq!(sim.world().position("player").unwrap()[0], 0.0);
		assert_eq!(sim.world().tick(), 5);

		sim.set_held(&["move".to_owned()]);
		sim.set_held(&["move".to_owned()]);
		sim.run(1000.0);
		assert!(sim.world().tick() > 5);
		sim.run(-1.0);
		clear_posts();
	}
}
