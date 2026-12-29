//! What the world outside sends a game: messages, and work to do on its world.
//!
//! Each game has an inbox of its own, kept in its [`World`], so two games never
//! read each other's and one that stops takes what it never read with it.
//! [`GameSender`] is the way in from anywhere. [`post`] is a shorthand that has
//! to work out which game is meant.

#![allow(
	clippy::missing_const_for_thread_local,
	reason = "the initializer is already const; Clippy reports a false positive on Linux"
)]

use std::cell::RefCell;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;

use crate::world::World;

type Work = Box<dyn FnOnce(&mut World) + Send>;

/// What a game has been sent and has not read.
#[derive(Default)]
struct Queue {
	messages: Vec<String>,
	work: Vec<Work>,
}

/// A game's own end of its queue, a resource in its world. Senders hold it
/// weakly.
#[derive(Default)]
struct Inbox(Arc<Mutex<Queue>>);

/// Reaches one game from outside it: an interface, an event listener, another
/// game, another thread.
///
/// Get one from [`GameApp::sender`](crate::GameApp::sender) before a host takes
/// the app, or from the world, where every running game keeps its own as a
/// resource. Clones reach the same game.
///
/// Nothing happens until the game's next frame begins, so it is safe to use
/// anywhere, including from an event that arrives while the game is in the
/// middle of one. A paused game reads everything it was sent when it carries
/// on.
///
/// ```
/// use leptoskit_game::GameApp;
/// use leptoskit_game::Input;
/// use leptoskit_game::Stage;
///
/// let mut app = GameApp::new();
/// app.add_fn(Stage::Update, "jump", |world| {
/// 	let jumped = world
/// 		.get::<Input>()
/// 		.is_some_and(|input| input.messages().iter().any(|message| message == "jump"));
/// 	world.publish("jumped", jumped);
/// });
///
/// let game = app.sender();
/// game.post("jump");
/// game.queue(|world| world.publish("lives", 3.0));
/// app.update(1.0 / 60.0);
/// assert_eq!(app.world().flag("jumped"), Some(true));
/// assert_eq!(app.world().number("lives"), Some(3.0));
///
/// drop(app);
/// assert!(!game.post("jump"), "the game is gone");
/// ```
#[derive(Clone, Debug)]
pub struct GameSender(Weak<Mutex<Queue>>);

impl GameSender {
	/// Sends the game a message, which its systems read from
	/// [`Input::messages`](crate::Input::messages) in its next frame. Returns
	/// whether the game is still there to read it.
	pub fn post(&self, message: impl Into<String>) -> bool {
		let message = message.into();
		self.with_queue(|queue| queue.messages.push(message))
			.is_some()
	}

	/// Queues `work` to run on the game's world as its next frame begins,
	/// before any of its systems and after what was queued earlier. Returns
	/// whether the game is still there to do it.
	pub fn queue(&self, work: impl FnOnce(&mut World) + Send + 'static) -> bool {
		self.with_queue(|queue| queue.work.push(Box::new(work)))
			.is_some()
	}

	/// The sender for the game in `world`, which gets an inbox if it has none.
	pub(crate) fn to(world: &mut World) -> Self {
		let sender = Self(Arc::downgrade(&world.get_or_insert_default::<Inbox>().0));
		world.insert(sender.clone());
		sender
	}

	/// Makes the game in `world` one that [`post`] can reach, for the host that
	/// is about to run it.
	pub(crate) fn open(world: &mut World) -> Self {
		let sender = Self::to(world);
		let unclaimed = GAMES.with_borrow_mut(|games| {
			games.running.retain(Self::is_open);
			games.running.push(sender.clone());
			std::mem::take(&mut games.unclaimed)
		});
		let _ = sender.with_queue(|queue| queue.messages.extend(unclaimed));
		sender
	}

	/// Until what it returns is dropped, [`post`] goes to the game in `world`,
	/// if it has an inbox.
	pub(crate) fn speaking(world: &World) -> Option<Speaking> {
		let inbox = world.get::<Inbox>()?;
		let sender = Self(Arc::downgrade(&inbox.0));
		GAMES.with_borrow_mut(|games| games.speaking.push(sender));
		Some(Speaking(()))
	}

	fn is_open(&self) -> bool {
		self.0.strong_count() > 0
	}

	/// The lock is never held while a game's code runs, so it cannot be asked
	/// for twice.
	fn with_queue<T>(&self, change: impl FnOnce(&mut Queue) -> T) -> Option<T> {
		self.0.upgrade().map(|queue| change(&mut lock(&queue)))
	}
}

fn lock(queue: &Mutex<Queue>) -> MutexGuard<'_, Queue> {
	// A push that ran out of memory leaves the queue as it was.
	queue.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Hands the game in `world` what it was sent since the last frame: messages
/// through `receive`, then the work. Until what it returns is dropped, [`post`]
/// goes to that game. A world without an inbox is left alone.
pub(crate) fn deliver(
	world: &mut World,
	receive: impl FnOnce(&mut World, Vec<String>),
) -> Option<Speaking> {
	let sent = std::mem::take(&mut *lock(&world.get::<Inbox>()?.0));
	let speaking = GameSender::speaking(world);
	receive(world, sent.messages);

	for work in sent.work {
		work(world);
	}

	speaking
}

/// Stops taking anything for the game in `world`, and drops what it has not
/// read.
#[cfg_attr(not(all(feature = "web", target_arch = "wasm32")), allow(dead_code))]
pub(crate) fn close(world: &mut World) {
	world.remove_resource::<Inbox>();
}

/// The games on this thread, as [`post`] sees them.
struct Games {
	/// In the order they started. Some may have stopped.
	running: Vec<GameSender>,
	/// Whose code is running now, innermost last.
	speaking: Vec<GameSender>,
	/// Messages posted while no game was running.
	unclaimed: Vec<String>,
}

thread_local! {
	#[cfg_attr(target_os = "android", expect(clippy::missing_const_for_thread_local, reason = "Android fallback TLS: rust-clippy#13422"))]
	static GAMES: RefCell<Games> = const {
		RefCell::new(Games {
			running: Vec::new(),
			speaking: Vec::new(),
			unclaimed: Vec::new(),
		})
	};
}

/// Sends [`post`]s to one game until it is dropped.
pub(crate) struct Speaking(());

impl Drop for Speaking {
	fn drop(&mut self) {
		GAMES.with_borrow_mut(|games| games.speaking.pop());
	}
}

/// Queues a message for the next tick of the game on this thread.
///
/// A button handler calls this. The tick that is already running does not see
/// it; the following tick does, through [`Input::messages`](crate::Input::messages).
///
/// With one game there is nothing else to know. With several on one thread, the
/// message goes to exactly one:
///
/// - the game whose system, or whose control in the interface it draws, is
///   calling;
/// - otherwise the running game that started last. A page's DOM is outside every
///   game, so its handlers get this one.
///
/// Give an interface a [`GameSender`] to say which game it is for. While no game
/// is running, messages wait for the next one to start. What a game had not read
/// when it stopped is dropped.
///
/// A game is running from when `GameWindow`, `GameCanvas`, `GameSession`, or
/// [`Sim`](crate::Sim) takes it until that is dropped.
pub fn post(message: impl Into<String>) {
	let message = message.into();
	GAMES.with_borrow_mut(|games| {
		let speaking = games.speaking.iter().rev();
		let game = speaking
			.chain(games.running.iter().rev())
			.find(|game| game.is_open());

		match game {
			Some(game) => {
				let _ = game.post(message);
			}
			None => games.unclaimed.push(message),
		}
	});
}

/// Drops the messages still queued on this thread, for every game on it. Tests
/// use this so one case cannot leak into the next.
pub fn clear_posts() {
	GAMES.with_borrow_mut(|games| {
		games.unclaimed.clear();

		for game in &games.running {
			let _ = game.with_queue(|queue| queue.messages.clear());
		}
	});
}

#[cfg(test)]
mod tests {
	use std::sync::mpsc;

	use super::*;
	use crate::ecs::GameApp;
	use crate::ecs::Stage;
	use crate::sim::Input;

	/// An app that keeps every message it reads, as a host runs it.
	fn listening() -> (GameApp, GameSender) {
		let mut app = GameApp::new();
		app.insert_resource(Vec::<String>::new());
		app.add_fn(Stage::Update, "listen", |world| {
			let messages = world
				.get::<Input>()
				.map_or_else(Vec::new, |input| input.messages().to_vec());
			world.get_mut::<Vec<String>>().unwrap().extend(messages);
		});
		let sender = GameSender::open(app.world_mut());
		(app, sender)
	}

	fn heard(app: &mut GameApp) -> Vec<String> {
		app.update(1.0 / 60.0);
		std::mem::take(app.world_mut().get_mut().unwrap())
	}

	#[test]
	fn each_game_reads_its_own_messages() {
		let (mut left, to_left) = listening();
		let (mut right, to_right) = listening();
		assert!(to_left.post("left"));
		assert!(to_right.clone().post("right"));

		assert_eq!(heard(&mut right), ["right"]);
		assert_eq!(heard(&mut left), ["left"]);
		assert_eq!(heard(&mut left), [""; 0], "a message is read once");
	}

	#[test]
	fn a_stopped_game_takes_its_messages_with_it() {
		let (mut app, sender) = listening();
		sender.post("late");
		close(app.world_mut());
		assert!(!sender.post("later"));
		assert!(!sender.queue(|_| panic!("the game has stopped")));
		app.update(1.0 / 60.0);

		let (mut next, _) = listening();
		assert_eq!(heard(&mut next), [""; 0]);
	}

	#[test]
	fn a_post_goes_to_the_game_that_makes_it_or_the_newest() {
		clear_posts();
		post("before any game");
		let (mut older, to_older) = listening();
		let (mut newer, _) = listening();
		older.add_fn(Stage::PreUpdate, "echo", |world| {
			if world.get::<Input>().unwrap().messages() == ["echo"] {
				post("from inside");
			}
		});
		assert_eq!(heard(&mut older), ["before any game"]);

		post("from outside");
		assert_eq!(heard(&mut older), [""; 0]);
		assert_eq!(heard(&mut newer), ["from outside"]);

		// A game's own systems reach it, though a newer one is running.
		to_older.post("echo");
		assert_eq!(heard(&mut older), ["echo"]);
		assert_eq!(heard(&mut newer), [""; 0]);
		assert_eq!(heard(&mut older), ["from inside"]);

		drop(newer);
		post("one left");
		assert_eq!(heard(&mut older), ["one left"]);
	}

	#[test]
	fn work_runs_in_order_before_the_systems_and_never_inside_a_frame() {
		let (mut app, sender) = listening();
		let (done, order) = mpsc::channel();
		let system = done.clone();
		app.add_fn(Stage::PreUpdate, "system", move |_| {
			system.send("system").unwrap();
		});
		// Work that sends more work, as a listener fired by it would.
		let again = sender.clone();
		let first = done.clone();
		assert!(sender.queue(move |world| {
			first.send("first").unwrap();
			assert_eq!(world.get::<Input>().unwrap().messages(), ["hello"]);
			assert!(again.queue(move |_| first.send("next frame").unwrap()));
		}));
		assert!(sender.queue(move |_| done.send("second").unwrap()));
		sender.post("hello");

		app.update(1.0 / 60.0);
		let ran: Vec<_> = order.try_iter().collect();
		assert_eq!(ran, ["first", "second", "system"]);
		app.update(1.0 / 60.0);
		assert_eq!(order.try_iter().next(), Some("next frame"));
	}

	#[test]
	fn another_thread_can_reach_a_game() {
		let (mut app, sender) = listening();
		std::thread::spawn(move || sender.post("from afar"))
			.join()
			.unwrap();
		assert_eq!(heard(&mut app), ["from afar"]);
	}
}
