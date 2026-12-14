//! The screen layer: the arena's screens, rendered by a Rust guest through the
//! element-tree adapter a shipped app uses.
//!
//! One frame of the ticker rewrites 300 labels, and creating the `mount` cards
//! adds 1,000. Both are dominated by guest work, so each scenario reports
//! the fuel (interpreter instructions) the entry points consumed alongside
//! its wall time: instructions decide a device's frame budget, and they do not
//! depend on the machine or its load.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit_bench_screen::Step as ScreenStep;
use leptoskit_native::ApproxTextMeasurer;
use leptoskit_native::DirectHost;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeSurface;
use leptoskit_native::TextMeasurer;
use leptoskit_native::TextStyle;
use leptoskit_wasm::EventKind;
use leptoskit_wasm::WasmHost;
use leptoskit_yoga::AvailableSpace;
use leptoskit_yoga::NodeId;
use leptoskit_yoga::Size;

use crate::report::Config;
use crate::report::Report;
use crate::view::VIEWPORT;

/// Root wire id the guest's own tree assigns to the screen's root.
const ROOT_WIRE_ID: i64 = 1;

type Host = WasmHost<HeadlessBackend>;
type Direct = DirectHost<HeadlessBackend>;

/// The engine a screen run measures, and the names its results go under.
#[derive(Clone, Copy)]
struct Engine {
	/// What every result id starts with.
	prefix: &'static str,
	/// What the engine's fuel counts, for result labels.
	fuel: &'static str,
}

/// The wasmi interpreter, which every platform ships.
const INTERPRETED: Engine = Engine {
	prefix: "screen",
	fuel: "interpreter instructions",
};

/// Wasmtime, running the guest compiled when the app is built.
#[cfg(not(target_os = "ios"))]
const COMPILED: Engine = Engine {
	prefix: "screen-compiled",
	fuel: "compiled-engine fuel",
};

/// Runs the screen scenarios into `report`, or records why not: on the
/// interpreter, then, where the bench carries Wasmtime, on the guest
/// compiled for this target as `lk build` would, and finally linked directly
/// through [`DirectHost`] with zero Wasm VM or wire serialization.
pub fn run(report: &mut Report, config: Config, guest: Option<&[u8]>) {
	run_direct(report, config);

	let Some(bytes) = guest else {
		report.note(
			"screen layer skipped: no guest embedded (build with LEPTOSKIT_BENCH_SCREEN_WASM set)",
		);

		return;
	};

	report.bytes(
		"screen.guest-wasm-bytes",
		bytes.len(),
		"screen guest wasm size, raw",
	);

	run_on(report, config, INTERPRETED, || {
		Host::headless(bytes).expect("the embedded screen guest instantiates")
	});

	#[cfg(not(target_os = "ios"))]
	{
		let compiled = leptoskit_wasm::precompile(bytes, env!("LEPTOSKIT_BENCH_TARGET"))
			.expect("the screen guest compiles for this target");

		run_on(report, config, COMPILED, || {
			// SAFETY: `precompile` produced these bytes in this process.
			#[allow(unsafe_code)]
			unsafe { Host::from_precompiled(HeadlessBackend::new(), &compiled) }
				.expect("the compiled screen guest loads")
		});
	}
}

/// Runs the screen scenarios on hosts from `load`.
fn run_on(report: &mut Report, config: Config, engine: Engine, load: impl Fn() -> Host) {
	let id = |name: &str| format!("{}.{name}", engine.prefix);
	let fuel = |what: &str| format!("{} {what}", engine.fuel);
	let mut mounted = || {
		let mut host = load();
		host.start(VIEWPORT.0, VIEWPORT.1)
			.expect("the screen guest starts");

		host
	};

	let frame = measure(config, &mut mounted, |host| step(host, EventKind::Press));
	report.duration(
		&id("ticker-frame"),
		"one ticker frame: 300 labels rewritten through the element adapter",
		frame.wall.clone(),
	);
	report.instructions(
		&id("ticker-frame-fuel"),
		frame.fuel.clone(),
		&fuel("for one ticker frame"),
	);

	let (mutations, measured) = {
		let mut host = mounted();
		let measured = count_text_measurements(&mut host);
		// The mount's own mutations are not a frame's.
		host.surface_mut().backend_mut().take_log();
		host.dispatch_wire(ROOT_WIRE_ID, EventKind::Press, None)
			.expect("the ticker ticks");

		(
			host.surface_mut().backend_mut().take_log().len() as f64,
			measured.load(Ordering::Relaxed) as f64,
		)
	};
	report.count(
		&id("ticker-mutations"),
		vec![mutations],
		"backend mutations queued by one ticker frame",
	);
	report.count(
		&id("ticker-text-measurements"),
		vec![measured],
		"labels measured by one ticker frame",
	);

	let create = measure(config, &mut mounted, |host| step(host, EventKind::Change));
	report.duration(
		&id("cards-create-1000"),
		"create 1,000 cards (2,000 labels) through the element adapter",
		create.wall.clone(),
	);
	report.instructions(
		&id("cards-create-fuel"),
		create.fuel.clone(),
		&fuel("to create 1,000 cards"),
	);

	let update = measure(config, &mut mounted, |host| {
		step(host, EventKind::Change) + step(host, EventKind::Submit)
	});
	report.duration(
		&id("cards-update-1000"),
		"create 1,000 cards, then mark every tenth",
		update.wall.clone(),
	);
	report.instructions(
		&id("cards-update-fuel"),
		update.fuel.clone(),
		&fuel("to create and mark 1,000 cards"),
	);

	let clear = measure(config, &mut mounted, |host| {
		step(host, EventKind::Change) + step(host, EventKind::Focus)
	});
	report.duration(
		&id("cards-clear-1000"),
		"create 1,000 cards, then clear them",
		clear.wall.clone(),
	);
	report.instructions(
		&id("cards-clear-fuel"),
		clear.fuel.clone(),
		&fuel("to create and clear 1,000 cards"),
	);

	run_feed(report, config, engine, &mut mounted);
}

/// Items in the screen guest's feed.
const FEED_ITEMS: usize = 10_000;
/// Each feed item's height, in points.
const FEED_ITEM_HEIGHT: f32 = 72.0;
/// The header row above the feed, in points.
const HEADER_HEIGHT: f32 = 48.0;
/// Scroll steps per sample.
const FEED_STEPS: usize = 60;

/// How a scroll scenario moves the feed, one step per display frame.
#[derive(Clone, Copy)]
enum Motion {
	/// A finger dragging at 1.5 pt/ms, the arena's `autoscroll`, at 60 Hz.
	Drag,
	/// A hard fling at 8,000 pt/s, Android's default maximum, at 60 Hz.
	Fling,
	/// Jumps to unrelated places, as a scrubbed scroll bar or a jump to an
	/// index: every step replaces the whole window.
	Jump,
}

impl Motion {
	/// The offset of `step`, starting from the top.
	fn offset(self, step: usize) -> f32 {
		let step = step as f32 + 1.0;
		let end = FEED_ITEMS as f32 * FEED_ITEM_HEIGHT - 2_000.0;

		match self {
			Self::Drag => step * 25.0,
			Self::Fling => step * 133.0,
			// A stride that is not a multiple of an item, wrapped inside the
			// list, so consecutive windows share no items.
			Self::Jump => (step * 104_729.0) % end,
		}
	}
}

/// Runs the feed scenarios: mounting a 10,000-item virtual list, then
/// scrolling it by drag, fling, and jump, with every step checked for blank
/// space where an item belongs.
fn run_feed(
	report: &mut Report,
	config: Config,
	engine: Engine,
	mounted: &mut impl FnMut() -> Host,
) {
	let id = |name: &str| format!("{}.{name}", engine.prefix);
	let fuel_label = |what: &str| format!("{} {what}", engine.fuel);
	let mount = measure(config, mounted, |host| step(host, EventKind::Blur));
	report.duration(
		&id("feed-mount"),
		"show a 10,000-item virtual list",
		mount.wall.clone(),
	);
	report.instructions(
		&id("feed-mount-fuel"),
		mount.fuel.clone(),
		&fuel_label("to show a 10,000-item virtual list"),
	);

	let mut feed = || {
		let mut host = mounted();
		step(&mut host, EventKind::Blur);
		host
	};

	for (motion, name, label) in [
		(Motion::Drag, "drag", "dragged at 1.5 pt/ms"),
		(Motion::Fling, "fling", "flung at 8,000 pt/s"),
		(Motion::Jump, "jump", "jumped to unrelated offsets"),
	] {
		let mut wall = Vec::with_capacity(config.runs);
		let mut fuel = Vec::with_capacity(config.runs);
		let mut worst = Vec::with_capacity(config.runs);

		for iteration in 0..(config.warmup + config.runs) {
			let mut host = feed();
			let list = scroll_view(host.surface()).expect("the feed shows a scroll view");
			let mut times = Vec::with_capacity(FEED_STEPS);
			let mut used = 0_u64;

			for index in 0..FEED_STEPS {
				let start = std::time::Instant::now();
				scroll(&mut host, list, motion.offset(index));
				times.push(start.elapsed().as_secs_f64() * 1000.0);
				used += host.last_fuel_used();
			}

			if iteration >= config.warmup {
				wall.push(times.iter().sum::<f64>() / FEED_STEPS as f64);
				worst.push(times.iter().copied().fold(0.0, f64::max));
				fuel.push(used as f64 / FEED_STEPS as f64);
			}
		}

		report.latency(
			&format!("{}.feed-{name}-step", engine.prefix),
			&format!("one scroll step of the 10,000-item feed, {label}"),
			wall,
		);
		report.tail(
			&format!("{}.feed-{name}-worst-step", engine.prefix),
			&format!("the slowest of 60 scroll steps, {label}"),
			worst,
		);
		report.instructions(
			&format!("{}.feed-{name}-step-fuel", engine.prefix),
			fuel,
			&fuel_label(&format!("per scroll step, {label}")),
		);

		// One unmeasured pass checks every step's window and counts what it
		// sent the backend and how much text it measured.
		let mut host = feed();
		let list = scroll_view(host.surface()).expect("the feed shows a scroll view");
		let mut blanks = 0_usize;
		let mut mutations = 0_usize;
		let measured = count_text_measurements(&mut host);
		host.surface_mut().backend_mut().take_log();

		for index in 0..FEED_STEPS {
			let offset = motion.offset(index);
			scroll(&mut host, list, offset);
			mutations += host.surface_mut().backend_mut().take_log().len();

			if let Err(problem) = covered(host.surface(), list, offset) {
				if blanks == 0 {
					report.note(format!("feed {name}: {problem}"));
				}

				blanks += 1;
			}
		}

		report.gate(
			&format!("{}.feed-{name}-blank-steps", engine.prefix),
			vec![blanks as f64],
			&format!("scroll steps that left blank space in the viewport, {label}"),
		);
		report.count(
			&format!("{}.feed-{name}-mutations", engine.prefix),
			vec![mutations as f64 / FEED_STEPS as f64],
			&format!("backend mutations per scroll step, {label}"),
		);
		report.count(
			&format!("{}.feed-{name}-text-measurements", engine.prefix),
			vec![measured.load(Ordering::Relaxed) as f64 / FEED_STEPS as f64],
			&format!("labels measured per scroll step, {label}"),
		);
	}
}

/// Runs the exact same screen scenarios linked directly into the native binary
/// through [`DirectHost`], with zero Wasm VM or wire serialization.
fn run_direct(report: &mut Report, config: Config) {
	let mounted = || {
		let mut host = leptoskit_bench_screen::direct::mount();
		host.start(VIEWPORT.0, VIEWPORT.1)
			.expect("the direct screen starts");
		host
	};

	let frame = measure_direct(config, mounted, |host| {
		leptoskit_bench_screen::direct::step(host, ScreenStep::Tick);
	});
	report.duration(
		"screen-direct.ticker-frame",
		"one ticker frame: 300 labels rewritten directly on DirectHost",
		frame,
	);

	let (mutations, measured) = {
		let mut host = mounted();
		let measured = count_text_measurements_direct(&mut host);
		host.take_mutations();
		leptoskit_bench_screen::direct::step(&mut host, ScreenStep::Tick);

		(
			host.take_mutations().len() as f64,
			measured.load(Ordering::Relaxed) as f64,
		)
	};
	report.count(
		"screen-direct.ticker-mutations",
		vec![mutations],
		"backend mutations queued by one direct ticker frame",
	);
	report.count(
		"screen-direct.ticker-text-measurements",
		vec![measured],
		"labels measured by one direct ticker frame",
	);

	let create = measure_direct(config, mounted, |host| {
		leptoskit_bench_screen::direct::step(host, ScreenStep::CreateCards);
	});
	report.duration(
		"screen-direct.cards-create-1000",
		"create 1,000 cards (2,000 labels) directly on DirectHost",
		create,
	);

	let update = measure_direct(config, mounted, |host| {
		leptoskit_bench_screen::direct::step(host, ScreenStep::CreateCards);
		leptoskit_bench_screen::direct::step(host, ScreenStep::MarkCards);
	});
	report.duration(
		"screen-direct.cards-update-1000",
		"create 1,000 cards, then mark every tenth directly on DirectHost",
		update,
	);

	let clear = measure_direct(config, mounted, |host| {
		leptoskit_bench_screen::direct::step(host, ScreenStep::CreateCards);
		leptoskit_bench_screen::direct::step(host, ScreenStep::ClearCards);
	});
	report.duration(
		"screen-direct.cards-clear-1000",
		"create 1,000 cards, then clear them directly on DirectHost",
		clear,
	);

	let mount = measure_direct(config, mounted, |host| {
		leptoskit_bench_screen::direct::step(host, ScreenStep::ShowFeed);
	});
	report.duration(
		"screen-direct.feed-mount",
		"show a 10,000-item virtual list directly on DirectHost",
		mount,
	);

	let feed = || {
		let mut host = mounted();
		leptoskit_bench_screen::direct::step(&mut host, ScreenStep::ShowFeed);
		host
	};

	for (motion, name, label) in [
		(Motion::Drag, "drag", "dragged at 1.5 pt/ms"),
		(Motion::Fling, "fling", "flung at 8,000 pt/s"),
		(Motion::Jump, "jump", "jumped to unrelated offsets"),
	] {
		let mut wall = Vec::with_capacity(config.runs);
		let mut worst = Vec::with_capacity(config.runs);

		for iteration in 0..(config.warmup + config.runs) {
			let mut host = feed();
			let list = scroll_view(host.surface()).expect("the direct feed shows a scroll view");
			let mut times = Vec::with_capacity(FEED_STEPS);

			for index in 0..FEED_STEPS {
				let start = std::time::Instant::now();
				scroll_direct(&mut host, list, motion.offset(index));
				times.push(start.elapsed().as_secs_f64() * 1000.0);
			}

			if iteration >= config.warmup {
				wall.push(times.iter().sum::<f64>() / FEED_STEPS as f64);
				worst.push(times.iter().copied().fold(0.0, f64::max));
			}
		}

		report.latency(
			&format!("screen-direct.feed-{name}-step"),
			&format!("one direct scroll step of the 10,000-item feed, {label}"),
			wall,
		);
		report.tail(
			&format!("screen-direct.feed-{name}-worst-step"),
			&format!("the slowest of 60 direct scroll steps, {label}"),
			worst,
		);

		let mut host = feed();
		let list = scroll_view(host.surface()).expect("the direct feed shows a scroll view");
		let mut blanks = 0_usize;
		let mut mutations = 0_usize;
		let measured = count_text_measurements_direct(&mut host);
		host.take_mutations();

		for index in 0..FEED_STEPS {
			let offset = motion.offset(index);
			scroll_direct(&mut host, list, offset);
			mutations += host.take_mutations().len();

			if let Err(problem) = covered(host.surface(), list, offset) {
				if blanks == 0 {
					report.note(format!("direct feed {name}: {problem}"));
				}

				blanks += 1;
			}
		}

		report.gate(
			&format!("screen-direct.feed-{name}-blank-steps"),
			vec![blanks as f64],
			&format!("direct scroll steps that left blank space in the viewport, {label}"),
		);
		report.count(
			&format!("screen-direct.feed-{name}-mutations"),
			vec![mutations as f64 / FEED_STEPS as f64],
			&format!("backend mutations per direct scroll step, {label}"),
		);
		report.count(
			&format!("screen-direct.feed-{name}-text-measurements"),
			vec![measured.load(Ordering::Relaxed) as f64 / FEED_STEPS as f64],
			&format!("labels measured per direct scroll step, {label}"),
		);
	}
}

/// Counts the labels `host` measures from now on.
fn count_text_measurements(host: &mut Host) -> Arc<AtomicUsize> {
	let measured = Arc::new(AtomicUsize::new(0));
	let counter = Arc::new(CountingMeasurer(Arc::clone(&measured)));
	host.update_backend(|backend| backend.set_text_measurer(counter));
	// Replacing the measurer measured the shown labels again.
	measured.store(0, Ordering::Relaxed);

	measured
}

/// Counts the labels `host` measures from now on on [`DirectHost`].
fn count_text_measurements_direct(host: &mut Direct) -> Arc<AtomicUsize> {
	let measured = Arc::new(AtomicUsize::new(0));
	let counter = Arc::new(CountingMeasurer(Arc::clone(&measured)));
	host.update_backend(|backend| backend.set_text_measurer(counter));
	measured.store(0, Ordering::Relaxed);

	measured
}

/// The headless backend's approximate measurer, counting its calls. On
/// every platform a measurement is a call into its text layout, which costs
/// far more than the approximation, so the count is what a device pays.
struct CountingMeasurer(Arc<AtomicUsize>);

impl TextMeasurer for CountingMeasurer {
	fn measure(&self, text: &str, style: TextStyle, available: Size<AvailableSpace>) -> Size<f32> {
		self.0.fetch_add(1, Ordering::Relaxed);
		ApproxTextMeasurer::new().measure(text, style, available)
	}
}

/// The first scroll view under the root: the feed's list.
fn scroll_view(surface: &NativeSurface<HeadlessBackend>) -> Option<NodeId> {
	let mut stack = vec![surface.root()?];

	while let Some(node) = stack.pop() {
		if surface.kind(node) == NativeKind::ScrollView {
			return Some(node);
		}

		stack.extend(surface.children(node).iter().rev());
	}

	None
}

/// Reports a scroll to `offset`, as the platform's scroll view does.
fn scroll(host: &mut Host, list: NodeId, offset: f32) {
	host.dispatch(
		list,
		&NativeEvent::Scroll {
			offset_x: 0.0,
			offset_y: offset,
		},
	)
	.expect("the feed takes the scroll");
}

/// Reports a scroll to `offset` on [`DirectHost`].
fn scroll_direct(host: &mut Direct, list: NodeId, offset: f32) {
	host.dispatch(
		list,
		&NativeEvent::Scroll {
			offset_x: 0.0,
			offset_y: offset,
		},
	)
	.expect("the direct feed takes the scroll");
}

/// Checks that the committed window fills the list's viewport at `offset`
/// with the right items: every point of it lies in an item, and each item
/// sits where its index puts it, titled with that index.
fn covered(
	surface: &NativeSurface<HeadlessBackend>,
	list: NodeId,
	offset: f32,
) -> Result<(), String> {
	let viewport = surface.frame(list).ok_or("the list has no frame")?.height;
	let expected_viewport = VIEWPORT.1 - HEADER_HEIGHT;

	if (viewport - expected_viewport).abs() > 0.5 {
		return Err(format!(
			"the list is {viewport} pt tall, expected {expected_viewport}"
		));
	}

	let content = *surface
		.children(list)
		.first()
		.ok_or("the list has no content")?;
	let mut items: Vec<(f32, f32, NodeId)> = surface
		.children(content)
		.iter()
		.filter_map(|&item| {
			surface
				.frame(item)
				.map(|frame| (frame.y, frame.y + frame.height, item))
		})
		.collect();
	items.sort_by(|left, right| left.0.total_cmp(&right.0));

	let bottom = offset + viewport;
	let mut reached = offset;

	for &(top, end, item) in &items {
		if end <= reached {
			continue;
		}

		if top > reached + 0.5 {
			break;
		}

		let index = (top / FEED_ITEM_HEIGHT).round() as usize;
		let title = title_of(surface, item);

		if title.as_deref() != Some(format!("Item {index}").as_str()) {
			return Err(format!(
				"the item at {top} pt reads {title:?}, expected \"Item {index}\""
			));
		}

		reached = end;

		if reached >= bottom {
			return Ok(());
		}
	}

	Err(format!(
		"blank from {reached} pt to {bottom} pt at offset {offset} ({} items built)",
		items.len()
	))
}

/// The first text under `node`, depth first: an item's title.
fn title_of(surface: &NativeSurface<HeadlessBackend>, node: NodeId) -> Option<String> {
	let mut stack = vec![node];

	while let Some(node) = stack.pop() {
		if surface.kind(node) == NativeKind::Text {
			return surface.props(node).text.clone();
		}

		stack.extend(surface.children(node).iter().rev());
	}

	None
}

/// Delivers one step event and returns the instructions it consumed.
fn step(host: &mut Host, kind: EventKind) -> u64 {
	host.dispatch_wire(ROOT_WIRE_ID, kind, None)
		.expect("the screen guest handles the step");

	host.last_fuel_used()
}

/// One scenario's wall time and interpreter instructions.
struct Fuel {
	wall: Vec<f64>,
	fuel: Vec<f64>,
}

/// Times `timed` on a fresh host per sample and records the fuel it consumed,
/// so setup work stays out of both numbers.
fn measure(
	config: Config,
	setup: &mut impl FnMut() -> Host,
	timed: impl Fn(&mut Host) -> u64,
) -> Fuel {
	let mut wall = Vec::with_capacity(config.runs);
	let mut fuel = Vec::with_capacity(config.runs);

	for iteration in 0..(config.warmup + config.runs) {
		let mut host = setup();
		let start = std::time::Instant::now();

		let used = timed(&mut host);

		let elapsed = start.elapsed().as_secs_f64() * 1000.0;
		drop(host);

		if iteration >= config.warmup {
			wall.push(elapsed);
			fuel.push(used as f64);
		}
	}

	Fuel { wall, fuel }
}

/// Times `timed` on a fresh [`DirectHost`] per sample.
fn measure_direct(
	config: Config,
	mut setup: impl FnMut() -> Direct,
	timed: impl Fn(&mut Direct),
) -> Vec<f64> {
	let mut wall = Vec::with_capacity(config.runs);

	for iteration in 0..(config.warmup + config.runs) {
		let mut host = setup();
		let start = std::time::Instant::now();

		timed(&mut host);

		let elapsed = start.elapsed().as_secs_f64() * 1000.0;
		drop(host);

		if iteration >= config.warmup {
			wall.push(elapsed);
		}
	}

	wall
}
