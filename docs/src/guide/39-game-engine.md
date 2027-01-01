# A game engine

Use a game host when the screen is a world that moves on its own clock, with menus and a HUD in front of it. A character walking across a floor, a score, a button that starts the round again. The world is Rust. The menus are the same leptoskit components the rest of the app uses.

The host commits that component tree through the native renderer, the same mutation plan macOS, iOS, Android, Windows, Linux, and the terminal apply, and draws the resulting boxes over a wgpu picture of the world. Gameplay never goes through that plan. There is no second language to compile.

There are two ways to run one:

- [In real time](#a-game-in-real-time), in a desktop window or in a page's `<canvas>`. Build the world with `GameApp`, and hand it to `GameWindow` or `GameCanvas`.
- [For a number of frames](#implementing-game), with no window. Implement `Game`, and `leptoskit game` writes the last frame as a PNG and prints the numbers the menu published. It suits tests, screenshots, and a machine with no display.

Neither builds an iOS or Android app yet.

## A game in real time

`GameApp` holds the world and the systems that run in it. Systems in `Stage::FixedUpdate` run sixty times a second whatever the display does, so a game plays the same on a 60 Hz laptop and a 144 Hz monitor. The picture is drawn as often as the display asks, and what a fixed step moved is drawn part of the way between its last two places, so it stays smooth.

```rust
use std::sync::Arc;

use leptoskit::game::Camera3d;
use leptoskit::game::DirectionalLight3d;
use leptoskit::game::GameApp;
use leptoskit::game::Mesh3d;
use leptoskit::game::Stage;
use leptoskit::game::Time;
use leptoskit::game::Transform3d;
use leptoskit::game::World;
use leptoskit::game::glam::Quat;
use leptoskit::game::leptoskit_3d::Asset;
use leptoskit::game::leptoskit_3d::ProceduralMaterial;

struct Spinning;

pub fn app() -> GameApp {
	let mut app = GameApp::new();
	let world = app.world_mut();
	world.spawn((Camera3d::default(), Transform3d::from_xyz(0.0, 0.0, 5.0)));
	world.spawn((DirectionalLight3d::default(),));

	let lamp = Asset::box_mesh([1.0; 3], ProceduralMaterial::new().base_color([0.9, 0.7, 0.3, 1.0]));
	world.spawn((Mesh3d::new(Arc::new(lamp)), Transform3d::default(), Spinning));

	app.add_fn(Stage::FixedUpdate, "spin", |world: &mut World| {
		let step = world.get::<Time>().map_or(0.0, |time| time.fixed_dt);
		world.for_each::<(&mut Transform3d, &Spinning)>(|(place, _)| {
			place.rotation *= Quat::from_rotation_y(step);
		});
	});
	app
}
```

An entity keeps its place in the 3D scene from one frame to the next, and only what changed is sent. A character's clip plays on while the rest of the world moves around it: give the entity an `Animation3d(Play::new("walk"))` beside its `Mesh3d`, and change it to play another.

### In a window

Turn on the `game-window` feature. The same code opens a window on macOS, Windows, and Linux (X11 and Wayland).

```rust
use leptoskit::game::GameWindow;
use leptoskit::game::RenderStats;
use leptoskit::prelude::*;

fn main() -> Result<(), leptoskit::game::Error> {
	GameWindow::new(app())
		.title("Lighthouse")
		.hud(|world| {
			let cpu = world.get::<RenderStats>().map_or(0.0, |stats| stats.cpu.as_secs_f64() * 1000.0);
			Text(format!("{cpu:.1} ms")).class("text-white")
		})
		.run()
}
```

`hud` draws leptoskit components over the picture from what the world holds. `View`, `Text`, and `Button` are drawn; other components take their place, but only their background colour and text are painted. Text has one weight and one typeface, corners are square, and a button's label starts at its left edge.

### In a browser

Turn on the `game` and `web` features. `GameCanvas` draws in a canvas you give it, with WebGPU, or with WebGL2 where the browser has none. Pass `.backend(Backend::Gl)` to try WebGL2 in a browser that has both. The interface is the page's own DOM, so every component works there, with the page's fonts and accessibility: mount it in an element above the canvas.

```rust
use leptoskit::game::GameCanvas;
use leptoskit::prelude::*;

async fn start(
	canvas: web_sys::HtmlCanvasElement,
	over: web_sys::Element,
) -> Result<(), leptoskit::game::Error> {
	let game = GameCanvas::new(app()).attach(canvas).await?;
	let sender = game.sender();
	// The game stops when its handle goes. A page that is the game keeps it.
	game.forget();
	leptoskit::web::mount_element_to(over, move || {
		let sender = sender.clone();
		Button("Jump").on_press(move || {
			sender.post("jump");
		})
	})
	.forget();
	Ok(())
}
```

Size the canvas with CSS. The game draws it at the display's own pixels and follows it when it changes.

WebGL2 draws no sun or spot shadows and no point or spot lights. The game says so once in the console when a world asks for them.

### Keys, mice, and buttons

A `GameSender` is the way into a running game from outside it. Get one from `GameApp::sender` before the game starts, or from `RunningGame::sender` in a page, and clone it into each button and listener. `sender.post("jump")` puts a message in the game's `Input`, and `sender.queue(|world| …)` runs a closure on its world. The game takes both as its next frame begins, so you can use a sender anywhere: from another thread, or from an event that arrives in the middle of a frame.

`post("jump")` is the short form for a page or a window with one game. It works out which game you mean: the one whose system or window interface is calling, or else the one that started last. With two games on a page, give each interface its own game's sender. While no game is running, posted messages wait for the next one.

Keyboards, mice, and gamepads are not mapped to actions yet. In a window, `GameWindow::on_event` hands you each [winit](https://docs.rs/winit) event the interface did not take. A click or a touch that starts on a button belongs to that button until it ends, so the game never sees a release without its press. On the web, listen on the page and send what you hear with the game's sender. `RunningGame::with_world` reads or changes the world at once, and panics if the game is in the middle of a frame; `try_with_world` returns `None` instead.

### When the game is hidden, or the GPU goes away

The game pauses while its window is minimised or covered, and while its page is in the background. It carries on from the same moment, however long that was. Windows and Wayland don't say when a window is covered, so there the game plays on behind other windows, and Wayland doesn't say when one is minimised either. If the display's GPU is lost, as it is when a driver restarts or a browser takes a context back, the game makes another device and draws the same world with it.

### What a frame costs

`RenderStats` is in the world after each frame. `cpu` is the work the game did, with waiting for the display left out. `gpu` is how long the 3D picture took to draw, and is `None` where the GPU does not say, as with WebGL2. The GPU answers a few frames late and not for every frame, so `gpu` names the frame it is about: skip one whose number you have already counted. `interval` is the time between frames, which the display sets while the game keeps up. It also counts draw calls, triangles, and what the camera could not see.

When the GPU is the slow part, draw fewer pixels. `Render3dSettings::resolution` sets how much of the window's resolution the 3D picture has, and it can change on any frame. At 0.5 the picture has a quarter of the pixels and is stretched to fit. The interface stays sharp.

```rust
use leptoskit::game::Render3dSettings;

world.get_or_insert_default::<Render3dSettings>().resolution = 0.5;
```

[`game/carousel`](https://github.com/leptoskit/leptoskit/tree/main/game/carousel) is a complete game in this shape, in a window and in a browser: five hundred shapes and a dancer, with what each frame costs in the corner.

### Match a picture from Blender

If you model and light a scene in Blender, you want to know how near the game's picture is. That only shows when both turn light into screen colours in the same way. In Blender, choose the view `AgX` and the look `Medium High Contrast` under Color Management, then give the game the same tone curve:

```rust
use leptoskit::game::Render3dSettings;
use leptoskit::game::leptoskit_3d::ToneMapper;

let settings = world.get_or_insert_default::<Render3dSettings>();
settings.post_process.tonemap = ToneMapper::AgXMediumHighContrast;
// Blender's exposure is in stops, and this multiplies: 1 stop is 2.
settings.exposure = 2.0_f32.powf(0.5);
```

Greys come out within 1 of Blender's, out of 255, and most colours within 4. The purest blues and reds are further off: up to 40. `ToneMapper::AgX` is a different curve, and does not match Blender's.

This works in a window, and in a browser with WebGPU. With WebGL2 the picture keeps the usual curve, Khronos PBR Neutral, so don't compare it there.

## Implementing `Game`

Enable the `game` feature and implement `Game`. This is the way with no window: it runs as a desktop binary on Linux, macOS, and Windows. The picture uses Vulkan on Linux, Metal on macOS, and Direct3D 12 on Windows. A machine with no GPU adapter paints the same frame on the CPU, and the report says `painter: cpu`.

`setup` builds the world once. `tick` advances one fixed step, sixty to a second, which does not follow the display. A button calls `post`; the message arrives on the next tick.

```rust
use leptoskit::game::Game;
use leptoskit::game::Input;
use leptoskit::game::World;
use leptoskit::game::post;
use leptoskit::prelude::*;

struct Lantern;

impl Game for Lantern {
	const ID: &'static str = "lantern";

	fn setup(world: &mut World) {
		world.cube("lantern").at(0.0, 0.5, 0.0).color("#e7b15a");
	}

	fn tick(world: &mut World, input: &Input) {
		let restart = input.messages().iter().any(|message| message == "restart");
		let step = if input.held("move") { 30.0 * world.dt() } else { 0.0 };
		let x = {
			let Some(position) = world.position_mut("lantern") else {
				return;
			};
			if restart {
				position[0] = 0.0;
			} else {
				position[0] += step;
			}
			f64::from(position[0])
		};
		world.publish("x", x);
	}
}

fn hud(world: &World) -> Element {
	let x = world.number("x").unwrap_or(0.0);
	View().class("w-full h-full").child(
		View()
			.class("absolute bottom-0 left-0 right-0 h-14 flex-row items-center justify-between px-4 bg-black")
			.child(Text(format!("x {x:.1}")).class("text-white text-base"))
			.child(Button("Restart").on_press(|| post("restart"))),
	)
}
```

## Building and running

[`game/lantern`](https://github.com/leptoskit/leptoskit/tree/main/game/lantern) is a complete sample game in that shape: a lantern drifts across the scene, and pressing **Restart** resets it:

```sh
leptoskit game run --frames 12 --painter cpu --out artifacts/frame.png
```

The report names the painter, the tick, the mean frame time in microseconds (`frame_us`), and each number the world published. The wgpu device is created once for the run, and HUD text is stamped onto the picture instead of being a separate GPU shape for every pixel. A missing adapter is remembered, so the frames after the first do not ask for a GPU again. `--hold move` keeps an action down. `--tap Restart` presses that label halfway through, which needs at least two frames so a later tick can read it. `--painter gpu` refuses to fall back when no adapter is available.

`leptoskit game build` compiles a game crate without running it. Pass a directory argument to build or run your own game crate instead of `game/lantern`.
