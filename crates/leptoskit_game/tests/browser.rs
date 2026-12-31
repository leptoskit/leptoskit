//! Games in a page's canvases, in a real browser: what happens when the page
//! calls into a game at an awkward moment, or two games share it.
//!
//! A browser without the graphics API a test is about skips it.

#![cfg(all(target_arch = "wasm32", feature = "web"))]

use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use leptoskit_game::Camera3d;
use leptoskit_game::GameApp;
use leptoskit_game::GameCanvas;
use leptoskit_game::Input;
use leptoskit_game::Mesh3d;
use leptoskit_game::Pointer;
use leptoskit_game::Render3dSettings;
use leptoskit_game::RunningGame;
use leptoskit_game::Stage;
use leptoskit_game::Transform3d;
use leptoskit_game::glam::Vec2;
use leptoskit_game::leptoskit_3d::Adaptation;
use leptoskit_game::leptoskit_3d::Asset;
use leptoskit_game::leptoskit_3d::Backdrop;
use leptoskit_game::leptoskit_3d::Backend;
use leptoskit_game::leptoskit_3d::ProceduralMaterial;
use leptoskit_game::leptoskit_3d::Sky;
use leptoskit_game::leptoskit_3d::water::Water;
use leptoskit_game::post;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen_futures::JsFuture;
use wasm_bindgen_test::wasm_bindgen_test;
use web_sys::HtmlCanvasElement;

wasm_bindgen_test::wasm_bindgen_test_configure!(run_in_browser);

#[wasm_bindgen(module = "/tests/browser.js")]
extern "C" {
	#[wasm_bindgen(js_name = hasWebGpu)]
	async fn has_webgpu() -> JsValue;
	#[wasm_bindgen(js_name = hasWebGl)]
	fn has_webgl() -> bool;
	#[wasm_bindgen(js_name = deviceCount)]
	fn device_count() -> usize;
	#[wasm_bindgen(js_name = loseDevice)]
	fn lose_device(index: usize);
	#[wasm_bindgen(js_name = lastConfigured)]
	fn last_configured() -> i32;
	#[wasm_bindgen(js_name = timesAsked)]
	fn times_asked() -> u32;
	#[wasm_bindgen(js_name = setAnswers)]
	fn set_answers(yes: bool);
	#[wasm_bindgen(js_name = holdDevices)]
	fn hold_devices(yes: bool);
	#[wasm_bindgen(js_name = releaseDevice)]
	fn release_device(index: usize);
	#[wasm_bindgen(js_name = loseWebGl)]
	fn lose_webgl(canvas: &HtmlCanvasElement);
	#[wasm_bindgen(js_name = restoreWebGl)]
	fn restore_webgl();
	#[wasm_bindgen(js_name = topAndBottom)]
	async fn top_and_bottom(canvas: &HtmlCanvasElement) -> JsValue;
	fn click(element: &web_sys::EventTarget);
	#[wasm_bindgen(js_name = pressEscape)]
	fn press_escape();
	#[wasm_bindgen(js_name = hasPointer)]
	fn has_pointer(canvas: &HtmlCanvasElement) -> bool;
}

/// A canvas in the page.
fn canvas() -> HtmlCanvasElement {
	let document = web_sys::window().unwrap().document().unwrap();
	let canvas: HtmlCanvasElement = document
		.create_element("canvas")
		.unwrap()
		.dyn_into()
		.unwrap();
	canvas
		.set_attribute("style", "display: block; width: 64px; height: 48px")
		.unwrap();
	document.body().unwrap().append_child(&canvas).unwrap();
	canvas
}

/// Waits for `frames` more animation frames.
async fn frames(frames: u32) {
	for _ in 0..frames {
		let frame = js_sys::Promise::new(&mut |resolve, _| {
			web_sys::window()
				.unwrap()
				.request_animation_frame(&resolve)
				.unwrap();
		});
		JsFuture::from(frame).await.unwrap();
	}
}

async fn milliseconds(delay: i32) {
	let wait = js_sys::Promise::new(&mut |resolve, _| {
		web_sys::window()
			.unwrap()
			.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, delay)
			.unwrap();
	});
	JsFuture::from(wait).await.unwrap();
}

/// Starts `app`. Returns `None` only in a browser that has not got `backend`.
async fn start(app: GameApp, canvas: &HtmlCanvasElement, backend: Backend) -> Option<RunningGame> {
	let available = match backend {
		Backend::WebGpu => has_webgpu().await.is_truthy(),
		Backend::Gl => has_webgl(),
		_ => has_webgpu().await.is_truthy() || has_webgl(),
	};

	if !available {
		wasm_bindgen_test::console_log!("skipping: this browser has no {backend:?}");
		return None;
	}

	let game = GameCanvas::new(app)
		.backend(backend)
		.attach(canvas.clone())
		.await;
	Some(game.expect("the game starts"))
}

/// Counts the frames an app runs.
fn counting() -> (GameApp, Rc<Cell<u32>>) {
	let ran = Rc::new(Cell::new(0));
	let count = Rc::clone(&ran);
	let mut app = GameApp::new();
	app.add_fn(Stage::Update, "count", move |_| count.set(count.get() + 1));
	(app, ran)
}

/// Keeps every message an app reads.
fn listening() -> (GameApp, Rc<RefCell<Vec<String>>>) {
	let heard = Rc::new(RefCell::new(Vec::new()));
	let hear = Rc::clone(&heard);
	let mut app = GameApp::new();
	app.add_fn(Stage::Update, "listen", move |world| {
		let messages = world.get::<Input>().unwrap().messages();
		hear.borrow_mut().extend(messages.iter().cloned());
	});
	(app, heard)
}

/// Calls `action` for each `poke` the canvas gets.
fn on_poke(canvas: &HtmlCanvasElement, action: impl FnMut() + 'static) {
	let handler = Closure::<dyn FnMut()>::new(action).into_js_value();
	canvas
		.add_event_listener_with_callback("poke", handler.unchecked_ref())
		.unwrap();
}

/// Pokes `canvas` on every frame, from inside one of the game's systems. The
/// browser calls the listeners before this returns.
fn poke_every_frame(app: &mut GameApp, canvas: &HtmlCanvasElement) {
	let canvas = canvas.clone();
	app.add_fn(Stage::Update, "poke", move |_| {
		let event = web_sys::Event::new("poke").unwrap();
		canvas.dispatch_event(&event).unwrap();
	});
}

#[wasm_bindgen_test]
async fn a_listener_called_from_inside_a_frame_can_use_the_game() {
	let canvas = canvas();
	let (mut app, heard) = listening();
	poke_every_frame(&mut app, &canvas);
	let Some(game) = start(app, &canvas, Backend::Auto).await else {
		return;
	};

	let game = Rc::new(game);
	let answers = Rc::new(RefCell::new(Vec::new()));
	on_poke(&canvas, {
		let game = Rc::downgrade(&game);
		let answers = Rc::clone(&answers);
		move || {
			if let Some(game) = game.upgrade() {
				let free = game.try_with_world(|_| ()).is_some();
				let sent = game.sender().post("poked");
				answers.borrow_mut().push((game.backend(), free, sent));
			}
		}
	});
	frames(4).await;

	let answers = answers.borrow();
	assert!(answers.len() > 1, "only {} frames ran", answers.len());

	for (backend, free, sent) in &*answers {
		assert!(backend.is_some());
		assert!(!free, "the frame has the world");
		assert!(sent);
	}

	// Each is read in the frame after the one it was sent from.
	assert_eq!(heard.borrow().len(), answers.len() - 1);
	assert_eq!(
		game.try_with_world(|_| "between frames"),
		Some("between frames")
	);
}

#[wasm_bindgen_test]
async fn a_game_can_be_dropped_from_inside_its_own_frame() {
	let canvas = canvas();
	let (mut app, ran) = counting();
	poke_every_frame(&mut app, &canvas);
	let Some(game) = start(app, &canvas, Backend::Auto).await else {
		return;
	};

	let mut game = Some(game);
	on_poke(&canvas, move || drop(game.take()));
	frames(4).await;
	assert_eq!(ran.get(), 1);
}

#[wasm_bindgen_test]
async fn a_game_dropped_while_it_recovers_leaves_its_canvas_to_the_next() {
	let canvas = canvas();
	let first = device_count();
	let (app, _) = counting();
	let Some(old) = start(app, &canvas, Backend::WebGpu).await else {
		return;
	};
	frames(2).await;
	assert_eq!(last_configured(), first as i32);

	hold_devices(true);
	lose_device(first);
	while device_count() < first + 2 {
		frames(1).await;
	}

	// The browser has another device for the old game, and is yet to say so.
	hold_devices(false);
	drop(old);
	let (app, ran) = counting();
	let _next = start(app, &canvas, Backend::WebGpu).await.unwrap();
	frames(3).await;
	release_device(first + 1);
	let before = ran.get();
	frames(5).await;

	assert_eq!(
		last_configured(),
		first as i32 + 2,
		"the canvas belongs to the game that is running"
	);
	assert!(ran.get() > before, "the next game stopped");
}

#[wasm_bindgen_test]
async fn a_dropped_game_stops_asking_for_a_gpu() {
	let canvas = canvas();
	let first = device_count();
	let Some(game) = start(GameApp::new(), &canvas, Backend::WebGpu).await else {
		return;
	};
	frames(2).await;

	set_answers(false);
	let before = times_asked();
	lose_device(first);
	while times_asked() == before {
		frames(1).await;
	}

	drop(game);
	let asked = times_asked();
	// Long enough for three more attempts.
	milliseconds(900).await;
	set_answers(true);
	assert_eq!(times_asked(), asked);
}

#[wasm_bindgen_test]
async fn a_game_dropped_without_its_webgl_context_leaves_the_canvas_to_the_next() {
	let canvas = canvas();
	let (app, old_ran) = counting();
	let Some(old) = start(app, &canvas, Backend::Gl).await else {
		return;
	};
	frames(2).await;
	lose_webgl(&canvas);
	frames(3).await;
	assert_eq!(old.backend(), None);

	drop(old);
	let old_frames = old_ran.get();
	canvas.set_width(7);
	restore_webgl();
	milliseconds(300).await;
	assert_eq!(canvas.width(), 7, "the dropped game sized the canvas again");

	let (app, ran) = counting();
	let _next = start(app, &canvas, Backend::Gl).await.unwrap();
	frames(4).await;
	assert_eq!(canvas.width(), 64);
	assert!(ran.get() > 1, "the next game ran {} frames", ran.get());
	assert_eq!(old_ran.get(), old_frames);
}

#[wasm_bindgen_test]
async fn two_games_on_a_page_read_only_their_own_messages() {
	let (left_canvas, right_canvas) = (canvas(), canvas());
	let (mut left, left_heard) = listening();
	let (mut right, right_heard) = listening();

	for (app, name) in [(&mut left, "left"), (&mut right, "right")] {
		app.add_fn(Stage::PostUpdate, "speak", move |_| post(name));
	}

	let Some(left) = start(left, &left_canvas, Backend::Auto).await else {
		return;
	};
	let right = start(right, &right_canvas, Backend::Auto).await.unwrap();
	// As a button in the page over each game does.
	for (canvas, game, name) in [
		(&left_canvas, &left, "left"),
		(&right_canvas, &right, "right"),
	] {
		let sender = game.sender();
		on_poke(canvas, move || assert!(sender.post(name)));
	}

	for _ in 0..3 {
		for canvas in [&right_canvas, &left_canvas] {
			let poke = web_sys::Event::new("poke").unwrap();
			canvas.dispatch_event(&poke).unwrap();
		}
		frames(2).await;
	}

	for (heard, name) in [(left_heard, "left"), (right_heard, "right")] {
		let heard = heard.borrow();
		assert!(heard.len() > 6, "{name} heard only {heard:?}");
		assert!(heard.iter().all(|word| word == name), "{name}: {heard:?}");
	}

	// One that stops takes only itself.
	let to_left = left.sender();
	drop(left);
	assert!(!to_left.post("late"));
	assert!(right.sender().post("right"));
}

/// The mean colours of the top and the bottom third of a game's next frame.
async fn colors(canvas: &HtmlCanvasElement) -> Vec<f64> {
	let colors = js_sys::Array::from(&top_and_bottom(canvas).await);
	colors.iter().map(|color| color.as_f64().unwrap()).collect()
}

#[wasm_bindgen_test]
async fn a_game_draws_its_sky_and_mirrors_it() {
	// WebGL2 has no compute shaders, so the mirror's sky comes from the CPU.
	for backend in [Backend::WebGpu, Backend::Gl] {
		let mirror = ProceduralMaterial::new().metallic(1.0).roughness(0.0);
		let mirror = Arc::new(Asset::plane(500.0, 500.0, 1, mirror));
		let mut app = GameApp::new();
		let world = app.world_mut();
		world.spawn((Transform3d::from_xyz(0.0, 1.0, 0.0), Camera3d::default()));
		world.spawn((Transform3d::IDENTITY, Mesh3d::new(mirror)));
		let settings = world.get_or_insert_default::<Render3dSettings>();
		settings.backdrop = Backdrop::Sky;
		settings.sky = Some(Sky {
			sun_illuminance: [0.0; 3],
			visibility: f32::INFINITY,
			..Sky::default()
		});

		let canvas = canvas();
		let Some(_game) = start(app, &canvas, backend).await else {
			continue;
		};
		frames(3).await;

		let colors = colors(&canvas).await;
		let (sky, mirrored) = colors.split_at(3);
		assert!(
			sky[2] > sky[0] + 20.0,
			"{backend:?}: {sky:?} is no blue sky"
		);
		let apart = sky.iter().zip(mirrored).map(|(a, b)| (a - b).abs());
		assert!(
			apart.fold(0.0, f64::max) < 8.0,
			"{backend:?}: {sky:?} is mirrored as {mirrored:?}"
		);
	}
}

/// A board that glows evenly, `stops` above middle grey.
fn glowing(size: [f32; 2], stops: f32) -> Mesh3d {
	let light = 0.18 * stops.exp2() / 64.0;
	let paint = ProceduralMaterial::new()
		.base_color([0.0, 0.0, 0.0, 1.0])
		.unlit(true)
		.emissive([light; 3], 64.0);
	Mesh3d::new(Arc::new(Asset::box_mesh([size[0], size[1], 0.1], paint)))
}

#[wasm_bindgen_test]
async fn the_first_picture_of_a_dark_place_is_open_already() {
	// WebGL2 has no light to meter, only the finished picture.
	for (backend, hdr) in [
		(Backend::WebGpu, true),
		(Backend::WebGpu, false),
		(Backend::Gl, false),
	] {
		let mut app = GameApp::new();
		let world = app.world_mut();
		let camera = world.spawn((Transform3d::IDENTITY, Camera3d::default()));
		world.spawn((
			Transform3d::from_xyz(0.0, 0.0, -5.0),
			glowing([40.0, 40.0], 0.0),
		));
		// A hundred metres away, it is dark, and darker below.
		for (height, stops) in [(10.0, -4.0), (-10.0, -6.0)] {
			world.spawn((
				Transform3d::from_xyz(100.0, height, -5.0),
				glowing([40.0, 20.0], stops),
			));
		}

		let settings = world.get_or_insert_default::<Render3dSettings>();
		settings.exposure = 1.0;
		settings.post_process.hdr = hdr;
		settings.post_process.adaptation = Some(Adaptation::natural());

		let canvas = canvas();
		let Some(game) = start(app, &canvas, backend).await else {
			continue;
		};
		frames(5).await;
		game.with_world(|world| {
			world.insert_component(camera, Transform3d::from_xyz(100.0, 0.0, 0.0));
		});
		let first = colors(&canvas).await;
		frames(60).await;
		let later = colors(&canvas).await;
		game.with_world(|world| {
			let settings = world.get_or_insert_default::<Render3dSettings>();
			settings.post_process.adaptation = None;
		});
		frames(1).await;
		let without = colors(&canvas).await;
		wasm_bindgen_test::console_log!("{backend:?} {hdr}: {first:?} {later:?} {without:?}");

		let apart = first.iter().zip(&later).map(|(a, b)| (a - b).abs());
		assert!(
			apart.fold(0.0, f64::max) < 1.5,
			"{backend:?}: {first:?} settles to {later:?}"
		);
		assert!(
			first[0] > first[3] + 20.0 && first[0] > without[0] + 40.0,
			"{backend:?}: {first:?}, and {without:?} without"
		);
	}
}

#[wasm_bindgen_test]
async fn a_canvas_draws_the_water_in_the_games_world() {
	for backend in [Backend::WebGpu, Backend::Gl] {
		let bed = Arc::new(Asset::plane(500.0, 500.0, 1, ProceduralMaterial::new()));
		let mut app = GameApp::new();
		let world = app.world_mut();
		world.spawn((Transform3d::from_xyz(0.0, 1.0, 0.0), Camera3d::default()));
		world.spawn((Transform3d::from_xyz(0.0, -1.0, 0.0), Mesh3d::new(bed)));
		let settings = world.get_or_insert_default::<Render3dSettings>();
		settings.backdrop = Backdrop::Sky;
		settings.sky = Some(Sky::default());

		let canvas = canvas();
		let Some(game) = start(app, &canvas, backend).await else {
			continue;
		};
		frames(3).await;
		let dry = colors(&canvas).await;
		game.with_world(|world| world.insert(Water::default()));
		frames(3).await;
		let wet = colors(&canvas).await;

		let apart = |third: std::ops::Range<usize>| {
			let pairs = dry[third.clone()].iter().zip(&wet[third]);
			pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f64::max)
		};
		assert!(
			apart(0..3) < 2.0 && apart(3..6) > 15.0,
			"{backend:?}: {dry:?} became {wet:?}"
		);
	}
}

#[wasm_bindgen_test]
async fn a_game_turns_with_the_mouse_from_a_click_until_escape() {
	let canvas = canvas();
	let turned = Rc::new(Cell::new(Vec2::ZERO));
	let turn = Rc::clone(&turned);
	let mut app = GameApp::new();
	app.add_fn(Stage::Startup, "capture", |world| {
		world.get_or_insert_default::<Pointer>().capture();
	});
	app.add_fn(Stage::Update, "turn", move |world| {
		turn.set(turn.get() + world.get::<Pointer>().unwrap().motion());
	});
	let Some(game) = start(app, &canvas, Backend::Auto).await else {
		return;
	};
	let is_captured = || game.with_world(|world| world.get::<Pointer>().unwrap().is_captured());
	let push = || {
		let push = web_sys::MouseEventInit::new();
		push.set_movement_x(5);
		push.set_movement_y(-2);
		let push = web_sys::MouseEvent::new_with_mouse_event_init_dict("mousemove", &push);
		canvas.dispatch_event(&push.unwrap()).unwrap();
	};
	push();
	frames(3).await;
	assert!(!is_captured(), "nobody clicked");

	click(&canvas);
	frames(4).await;
	assert!(is_captured());
	push();
	push();
	frames(3).await;
	assert_eq!(turned.get(), Vec2::new(10.0, -4.0));

	press_escape();
	push();
	frames(3).await;
	click(&canvas);
	frames(3).await;
	assert!(!is_captured(), "the game did not ask again");
	assert_eq!(turned.get(), Vec2::new(10.0, -4.0));

	let ask = |wanted: bool| {
		game.with_world(|world| {
			let pointer = world.get_mut::<Pointer>().unwrap();
			if wanted {
				pointer.capture();
			} else {
				pointer.release();
			}
		});
	};
	press_escape();
	ask(true);
	frames(4).await;
	click(&web_sys::window().unwrap());
	frames(4).await;
	assert!(
		!is_captured(),
		"a click beside the canvas is not the game's"
	);
	ask(true);
	frames(4).await;
	assert!(is_captured());
	ask(false);
	frames(3).await;
	assert!(!is_captured() && !has_pointer(&canvas));

	ask(true);
	frames(4).await;
	assert!(has_pointer(&canvas));
	drop(game);
	assert!(!has_pointer(&canvas), "the game is gone");
}
