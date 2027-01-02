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

An entity keeps its place in the 3D scene from one frame to the next, and only what changed is sent. A model's clip plays on while the rest of the world moves around it: give a windmill an `Animation3d(Play::new("turn"))` beside its `Mesh3d`, and change it to play another. People and animals need more than that; see [people who move](#people-who-move).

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

`hud` draws leptoskit components over the picture from what the world holds. `View`, `Text`, and `Button` are drawn; other components take their place, but only their background colour and text are painted. Corners are square.

Text in a window follows its size, line height, and alignment classes, wraps to its box, and is sharp on any display. All of it has one typeface and one weight, so `font-bold`, `italic`, and `font-mono` change nothing. That typeface is Skribble Noto, with the letters of Western and Central Europe and of West African languages such as Efik, Igbo, and Yoruba. A letter with a tone mark that Unicode has no single character for, such as `ọ́`, has its mark a little out of place for now. Pictures drawn without a window, with `GameRenderer3d::render_frame` or `leptoskit game`, and panels in the world (`WorldUiSurface`) still have plain letters of one size.

To write in a typeface of your own, give the window its TrueType file (`.ttf`):

```rust
GameWindow::new(app)
	.font(include_bytes!("../assets/Lettering.ttf"))?
	.hud(|world| hud(world))
	.run()
```

The window builds this interface again in every frame, so that it always shows the world as it is. Wrap the parts that seldom change in `Element::memo`, with the values they show. A part is then left as it is until one of its values changes:

```rust
.hud(|world| {
	let coins = world.get::<Purse>().map_or(0, |purse| purse.coins);
	Element::memo(coins, || Text(format!("{coins} coins")).class("text-white"))
})
```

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

### Look around with the mouse

A pointer stops at the edge of the window, and then so does a camera that follows it. Hold the pointer instead. It is out of sight, nothing stops it, and the game reads how far the mouse has moved:

```rust
use leptoskit::game::GameWindow;
use leptoskit::game::Pointer;
use leptoskit::game::Stage;
use leptoskit::game::winit::event::ElementState;
use leptoskit::game::winit::event::WindowEvent;

app.add_fn(Stage::Update, "look around", |world| {
	let turn = world.get::<Pointer>().unwrap().motion() * 0.002;
	// Turn the camera right by `turn.x` radians, and down by `turn.y`.
});

GameWindow::new(app).on_event(|world, event| {
	if let WindowEvent::MouseInput { state: ElementState::Pressed, .. } = event {
		world.get_or_insert_default::<Pointer>().capture();
	}
})
```

`Pointer` is in the world of every game in a window or a canvas. `motion()` is zero while the pointer is free, so the system above needs no check. It also works in `Stage::FixedUpdate`, where each step reads what no step has read yet.

The player can always have the pointer back. Escape lets go of it, and so does going to another window. That press of Escape does nothing else: your game doesn't hear of it. `is_captured()` turns `false`, so look for that to pause or to open a menu, and call `capture()` again when the player clicks. `release()` lets go of it from the game's side.

What happens on each platform:

- **In a browser**, the player has to click before a page can hold the pointer. If you call `capture()` before that, the game gets it with the next click on the canvas, or when you call it again, as a button of your page may. For about a second after Escape, Chrome refuses, and the next click works.
- **On macOS, Windows, and Linux**, the window takes the pointer as soon as it is the one in front.
- **How far a movement counts** differs. Windows, Linux, and Chromium report what the mouse itself did. macOS, Firefox, and Safari include the system's pointer speed. Let players set how fast it turns.

### Move a part of a model

A chest and its lid can be one model, and so can a table and everything on it. `Parts3d`, beside the entity's `Mesh3d`, says which parts of the model are moved, turned, or hidden, by the names they have in its file. `Asset::node_names` lists them.

```rust
use leptoskit::game::Mesh3d;
use leptoskit::game::Part3d;
use leptoskit::game::Parts3d;
use leptoskit::game::Transform3d;
use leptoskit::game::glam::Quat;
use leptoskit::game::glam::Vec3;

let chest = world.spawn((
	Transform3d::default(),
	Mesh3d::new(model),
	Parts3d::default().with("key", Part3d::HIDDEN),
));

// Later, in a system: the lid swings open and rises a little.
if let Some(parts) = world.get_component_mut::<Parts3d>(chest) {
	let lid = parts.part("lid");
	lid.rotation = Quat::from_rotation_x(-1.2);
	lid.translation = Vec3::Y * 0.05;
}
```

Both are in the **model's** frame: a move is in metres along the axes of the model as a whole, and a turn goes about those axes, with the part's own origin as its centre. How the part itself is turned or scaled in the file makes no difference. The entity's `Transform3d` comes after that, so a chest that is turned round opens the other way round, and one that is twice as large opens twice as far.

What hangs from a part in the file goes with it, and is hidden with it. Shadows follow. If the model plays a clip, the change is on top of the clip. A part that is taken out of `Parts3d` goes back to where the file has it, and all of them do when the component is removed.

Only what changed is sent to the scene, and a model without `Parts3d` costs nothing. An entity that moves in `Stage::FixedUpdate` is drawn smoothly between two steps, but its parts are not, so move those in `Stage::Update`.

A name that the model does not have is an error, not a part that quietly stays where it was. `render_frame` returns `Error::Part` with the entity and the name, in every frame until it is put right. A window closes, and `GameWindow::run` returns it. On a page the game stops and says so in the console. If the names come from your game's data, check them against `Asset::node_names` when you load it, so that a typing mistake shows up before anyone plays.

### When the game is hidden, or the GPU goes away

The game pauses while its window is minimised or covered, and while its page is in the background. It carries on from the same moment, however long that was. Windows and Wayland don't say when a window is covered, so there the game plays on behind other windows, and Wayland doesn't say when one is minimised either. If the display's GPU is lost, as it is when a driver restarts or a browser takes a context back, the game makes another device and draws the same world with it.

### What a frame costs

`RenderStats` is in the world after each frame. `cpu` is the work the game did, with waiting for the display left out. `gpu` is how long the 3D picture took to draw, and is `None` where the GPU does not say, as with WebGL2. The GPU answers a few frames late and not for every frame, so `gpu` names the frame it is about: skip one whose number you have already counted. `interval` is the time between frames, which the display sets while the game keeps up. It also counts draw calls, triangles, and what the camera could not see.

To see how much memory pictures take in a window or a canvas, read `TextureStats` alongside `RenderStats`. A headless game can also read `TextureStats` after `GameRenderer3d::render_frame`.

```rust
use leptoskit::game::TextureStats;

if let Some(stats) = world.get::<TextureStats>() {
	println!("{} image bytes, {} GPU texture bytes", stats.image_bytes, stats.texture_bytes);
}
```

This counts each shared picture once across the models uploaded on the same GPU. Texture bytes include mips and normal map spread, and exclude render targets and driver padding. If the images take too much memory, you can [let go of external pictures after upload](33-3d-scenes.md#free-the-image-after-upload).

The CPU's share follows what changes, not how much there is. A house that stands still is worked out once. After that, a frame only finds out whether the camera sees it. Writing to an entity's `Transform3d` has the frame place it again, even when the value is the one it had, so write only to what moves.

A surface pays only for what its material has. Clear coat, sheen, glass, and skin take longer to draw than plain metal or cloth, so give them to the things that need them. The first time a computer draws a kind of surface, it compiles a shader for it, which can take up to a second. A game's first frame waits for the kinds it shows. After that, no frame waits: something of a new kind is drawn more simply until its shader is ready, and ground comes in a moment late. A browser has no threads for this. There, the frame that first shows ground waits, so show some from the start if your game has any.

To open on a finished picture, put the place in the world, cover it with your loading screen, and take that away once nothing is `waiting`:

```rust
use leptoskit::game::RenderStats;

app.add_fn(Stage::Update, "open_the_curtain", |world| {
	let is_ready = world.get::<RenderStats>().is_some_and(|stats| stats.frames > 0 && stats.waiting == 0);
	world.publish("ready", is_ready);
});
```

`waiting` counts what the camera sees in that frame and the GPU could not draw as it should yet. What is behind the camera doesn't count, so point the camera where the game will start. A model that your game is still loading doesn't count either, because it isn't in the world yet. It can rise again later, when something new comes into view. Systems run before their frame is drawn, so the number is about the frame before: add the place one update before you ask.

When the GPU is the slow part, draw fewer pixels. `Render3dSettings::resolution` sets how much of the window's resolution the 3D picture has, and it can change on any frame. At 0.5 the picture has a quarter of the pixels and is stretched to fit. The interface stays sharp.

```rust
use leptoskit::game::Render3dSettings;

world.get_or_insert_default::<Render3dSettings>().resolution = 0.5;
```

[`game/carousel`](https://github.com/leptoskit/leptoskit/tree/main/game/carousel) is a complete game in this shape, in a window and in a browser: five hundred shapes and a dancer, with what each frame costs in the corner.

### Light a place outdoors

The built-in light suits a model on a page. It has no sun you can see, no horizon, and no air. For a place outdoors, give the game a `Sky`. One value holds the sun, the shade, the reflections, the haze, and what shows behind the hills, so they always belong to the same hour. This is a golden hour with the sun just above the ground:

```rust
use leptoskit::game::Render3dSettings;
use leptoskit::game::leptoskit_3d::Backdrop;
use leptoskit::game::leptoskit_3d::Sky;

let settings = world.get_or_insert_default::<Render3dSettings>();
settings.sky = Some(Sky {
	toward_sun: [0.15, 0.09, -0.98],
	sun_illuminance: [43_000.0, 28_000.0, 11_300.0],
	sky_illuminance: 6_000.0,
	zenith: [0.150, 0.238, 0.423],
	horizon: [1.0, 0.624, 0.254],
	cloud: [0.905, 0.571, 0.333],
	glow: [1.0, 0.49, 0.063],
	visibility: 3_000.0,
	haze_light: 0.3,
	ev100: 12.1,
	..Sky::default()
});
settings.backdrop = Backdrop::Sky;
```

`Sky::default()` is noon near the equator. Change any field on any frame: a sun that crosses the sky takes the light and the reflections with it. Set the first sky before the game's first frame, though. The first time an app runs, the GPU compiles the sky's shaders, which can take a second.

Two sets of numbers to start from:

| Time        | Sun, in lux | Sky, in lux | `ev100` |
| ----------- | ----------- | ----------- | ------- |
| Golden hour | 30,000      | 6,000       | 12.1    |
| Noon        | 90,000      | 28,000      | 13.9    |

At noon, pale cloth and dry clay in the sun keep their detail at that exposure. The sun's lux is the brightness of `sun_illuminance` as a whole: `0.2126 × red + 0.7152 × green + 0.0722 × blue`.

The light is in real units, so you can take numbers from a light meter or a photographer's table:

- **`sun_illuminance`** is the sun's light on a surface that faces it, in lux, for linear red, green, and blue. **`sky_illuminance`** is what the rest of the sky gives open, level ground. Noon has about 100,000 and 20,000 lux. The nearer the two are, the softer the scene looks.
- **`ev100`** is the camera's exposure: about 15 in full sun, 12 at sunset, and 7 in a lit room. One more makes the picture half as bright.
- **Lamps are in candelas, and things that glow are in candelas a square metre.** A candle is about 1 candela and a street lamp is thousands. A lantern that fills a room at night is nearly nothing at noon, as it should be.

The rest is how the sky looks:

- **`zenith`, `horizon`, and `cloud`** are its three colours. Only how they compare matters, because `sky_illuminance` decides how bright they are. A channel can go above 1, for a cloud that is brighter than the sky around it.
- **`zenith_height`** is how high the horizon's colour climbs, as the sine of an angle. At 0.55 the change takes a third of the way up, which suits a clear day. At 0.2 the warm colour stays in a low band and the blue starts just above it, which suits a sunset.
- **`blend`** is how two colours meet where one is much brighter. At 0, the default, light adds up as it does in Blender: a bright horizon washes far up into the blue, and a bright cloud's soft edge grows wide. Towards 1 the darker colour holds its ground, so the blue stays deep and the clouds keep their shape. When you give the sky colours above 1, start at 0.5.
- **`glow`** is the light the air adds around the sun. It is strongest beside the sun and has faded away 26° from it. Black, the default, leaves it out. A low sun needs it, or it looks stuck on to the sky.
- **`visibility`** is how far you can see, in metres. Things fade into the sky behind them until 2% of their contrast is left there. A clear day has 20,000 or more, and a misty morning 1,000. `f32::INFINITY` turns the haze off.
- **`haze_start`** is how far away the haze begins, in metres. 0, the default, is what real air does. Thick haze also washes out what stands right in front of you. Give it a start of 40 and a house across the yard keeps its warm shadows, while the trees behind it still fade. `visibility` counts from there: with a start of 40 and a visibility of 800, 2% is left at 840 metres.
- **`haze_light`** is how much of the sky's light reaches the haze close by. In the open it is 1, the default. Under a low sun, that makes the air between nearby trees look like milk, because the trees should shade it: try 0.3 there. It changes nothing far away, where the haze always ends in the colour of the sky. [Light probes](#keep-the-sky-from-under-a-roof) shade the haze by themselves, but only by the models they know. If the trees around your village aren't among them, keep the 0.3.
- **`ground`** is the colour of the land around the scene. The sun and the sky light it, and it lights the underside of things. It is not drawn.

The clouds keep their place, and they don't cast shadows. The sky has no stars or moon: at night, give the moon's light and direction in place of the sun's.

While there is a sky, it takes the place of the `DirectionalLight3d`, the studio light, and `settings.exposure`. Without `Backdrop::Sky`, it lights the scene and stays out of the picture. A sky works in a window and in a browser, with WebGPU and with WebGL2. A `Scene3d` in an app has the same with `Op::SetSky`, wherever [3D scenes draw](33-3d-scenes.md#platforms).

### Shadows from the sun

By default a model has a soft disc under it for a shadow. Ask for real ones, and everything in the scene shades everything else: a post lays its shadow along the ground, and a tree behind the player still shades the path ahead.

```rust
use leptoskit::game::Render3dSettings;
use leptoskit::game::leptoskit_3d::ShadowConfig;

world.get_or_insert_default::<Render3dSettings>().shadows = ShadowConfig {
	enabled: true,
	cascades: 3,
	resolution: 1536,
	max_distance: 120.0,
	..ShadowConfig::default()
};
```

`max_distance` is how far from the camera shadows reach, in metres. The distance is shared out between the `cascades`, near ones finer than far ones, each a map of `resolution` by `resolution`. A longer reach or a smaller map makes edges coarser. More cascades cost more to draw. Over the last tenth of `max_distance`, shadows fade out.

Close to the camera, the first map decides how fine a shadow is. With the settings above it reaches 11 m, and its smallest detail is about 1 cm. That is right for a player who walks around. In a close-up of a face it isn't: light gets past a lip that is thinner than that. A longer lens doesn't help, but a nearer first map does. For such a shot, let it end a little behind the face:

```rust
let settings = world.get_or_insert_default::<Render3dSettings>();
// The face is 1.3 m from the camera, whose near plane is at 0.1 m.
settings.shadows = settings.shadows.with_first_map_to(1.6, 0.1);
```

Its details are then more than six times as fine, at no extra cost. What is further away gets coarser edges, so set the distance once at the start of a shot, and give the old one back at the end.

Edges are as soft as they are in the real world. A post's shadow is sharp at its foot and soft at its far end, and small gaps between leaves throw round spots of light. Both come from the sun being a disc and not a point: `sun_width` is how wide it looks, in degrees. The real sun is 0.53, which is the default. Make it 2 for a hazy day, or 0 for edges that are equally soft everywhere. In a scene with a [`Sky`](#light-a-place-outdoors), the sky's `sun_radius` sets it instead.

A material that cuts holes in its model, as a card of leaves does with glTF's `MASK` alpha mode, casts a shadow with the same holes. Blended materials, such as glass, cast none. Shadows need WebGPU in a browser.

Hair is cut out too, but a strand's soft edge is only partly there. With a low cutoff it still casts a full shadow, and a pale beard gets black dots in the sun. Say in the hair's material that light passes by its alpha instead:

```json
{
	"name": "Beard",
	"alphaMode": "MASK",
	"alphaCutoff": 0.12,
	"extras": { "shadow_by_alpha": true }
}
```

Where the alpha is 0.3, 0.7 of the sun now gets through. In Blender, give the material a custom property named `shadow_by_alpha`, of type boolean, and turn on _Include > Custom Properties_ when you export. For a mesh made in code, call `ProceduralMaterial::shadow_by_alpha()`. The hair itself is drawn as before, and it costs no measurable time. Its shadow is made of fine dots, which are only smoothed away [over time](#smooth-edges-hair-and-leaves), so leave the setting off for leaves and nets, whose holes are sharp.

### Water

A creek or a lake is one level sheet that the world holds. Put it in once, and it is drawn with the scene, mirrors what stands beside it, and moves on the game's clock: when the game pauses, so do the waves.

```rust
use leptoskit::game::Render3dSettings;
use leptoskit::game::glam::Vec2;
use leptoskit::game::leptoskit_3d::Sky;
use leptoskit::game::leptoskit_3d::water::Water;

let water = Water::default()
	.motion(Vec2::new(0.2, 0.0), Vec2::new(1.1, 0.3), 0.006)
	.interactions(Vec2::ZERO, 12.0, |place| bed_height(place));
world.insert(water);

let settings = world.get_or_insert_default::<Render3dSettings>();
settings.sky = Some(Sky::default());
settings.post_process.hdr = true;
```

The water mirrors the scene's own sky. In a scene without one, use `Water::under(&picture)`, with an `HdrImage` as wide as the horizon. `motion` sets the current, the wind, and how high the waves are, in metres and seconds. `interactions` gives a square of the water waves of its own, here 12 metres wide, which run against the banks: the last argument says how high the ground is at each place.

Any system can reach the water afterwards. Raise the tide with `set_level`, or let a foot splash:

```rust
use leptoskit::game::leptoskit_3d::water::Disturbance;

app.add_fn(Stage::FixedUpdate, "splash", |world| {
	let foot = foot_in_the_creek(world);
	let water = world.get_mut::<Water>().expect("the creek");
	water.disturb(&[Disturbance {
		position: foot,
		radius: 0.09,
		speed: -1.2,
		velocity: Vec2::ZERO,
	}]);
});
```

`world.remove_resource::<Water>()` drains it. A world without water pays nothing for it.

- A world has one water, and it reaches the horizon. Keep the ground above its level where it should stay dry.
- Without `hdr`, or with WebGL2, the water is plain: it mirrors only the sky, and nothing disturbs it.
- The scene is drawn without its water while the camera is below the surface, or has no perspective.
- Edges in a scene with water are only smoothed [over time](#smooth-edges-hair-and-leaves).

### Smooth edges, hair, and leaves

A beard, a net, or a thatched roof is made of things thinner than a pixel. They break up into dots, and the dots flicker as the camera moves. Four samples in each pixel, which a scene has by default, help with edges but not with everything, and there are none in a scene with water. Mix each frame with the ones before it instead:

```rust
use leptoskit::game::Render3dSettings;
use leptoskit::game::leptoskit_3d::AntiAliasing;

let settings = world.get_or_insert_default::<Render3dSettings>();
settings.post_process.hdr = true;
settings.post_process.anti_aliasing = AntiAliasing::OverTime;
```

Every frame then looks at another place in each pixel. Where the picture stands still, 64 frames add up to 64 samples. Where something moves, the last 16 follow it.

- It costs about 1 ms a frame at 2560×1440 on an M4 in a scene with water. Without water it is cheaper than the four samples it replaces.
- A hair much thinner than a pixel still fades a little while it moves.
- It works in a window, and in a browser with WebGPU. With WebGL2, with a relief-print style, and where the view is transparent, a scene keeps its four samples.

### See into the shade

Look at a hut with the low sun behind it, and you see its dark roof and the bright sky at once. A picture can't show both: with an exposure for the sky the roof is black, and with one for the roof the sky is white. Photographers brighten the dark parts of a print by hand. Local exposure does that in every frame:

```rust
use leptoskit::game::Render3dSettings;
use leptoskit::game::leptoskit_3d::LocalExposure;

let settings = world.get_or_insert_default::<Render3dSettings>();
settings.post_process.hdr = true;
settings.post_process.local_exposure = Some(LocalExposure::natural());
```

Shade is lifted by up to one and a half stops, and the sky and the sun stay as they were. It goes by how bright the surroundings of each pixel are, so small contrasts stay, and nothing glows along the edge of a roof.

`LocalExposure::natural()` was fitted to a creek at dawn and to a square at noon. To change it, count in stops from middle grey, where every stop is twice the light:

```rust
use leptoskit::game::leptoskit_3d::LiftCurve;
use leptoskit::game::leptoskit_3d::LocalExposure;

let night = LocalExposure {
	// Surroundings 4 stops below middle grey are lifted by 1 stop, those at 1 below
	// it by nothing.
	lift: LiftCurve::new(&[[-4.0, 1.0], [-1.0, 0.0]]),
	..LocalExposure::natural()
};
```

- **`lift`** is how much things are lifted, by how bright their surroundings are. A negative number makes them darker. A curve has up to eight points.
- **`limits`** are the most stops by which anything is changed, down and up.
- **`detail`** makes small contrasts stronger, or weaker below 0. It fades out between the last two points of the curve.
- **`radius`** is how far surroundings reach, as a share of the picture's width.
- **`edge`** is how many stops apart two parts are for one not to count as the other's surroundings.

It costs about 0.25 ms a frame at 2560×1440 on an M4. It works in a window, and in a browser with WebGPU. With WebGL2 the picture stays as it is without it.

### Let the eye adjust

Walk out of the sun into a hut, and at first you see nothing. Then your eyes adjust. A picture with one exposure never does: set it for the beach, and the hut stays black. Local exposure lifts shade by a stop or two, and a room by day is five or more below the sand outside its door. Adaptation opens the whole picture up instead, and closes it again on the way out:

```rust
use leptoskit::game::Render3dSettings;
use leptoskit::game::leptoskit_3d::Adaptation;

let settings = world.get_or_insert_default::<Render3dSettings>();
settings.post_process.adaptation = Some(Adaptation::natural());
```

Your own exposure, from `Sky::ev100` or `settings.exposure`, stays where everything starts. A meter looks at the middle of the picture. While that is about as bright as it should be, every pixel is exactly what it would be without adaptation, so an open view keeps its sky. Everything is counted in stops from middle grey, where every stop is twice the light:

```rust
use leptoskit::game::leptoskit_3d::Adaptation;

let settings = world.get_or_insert_default::<Render3dSettings>();
settings.post_process.adaptation = Some(Adaptation {
	// This room has a lamp, so 3 stops are enough.
	limits: [-0.5, 3.0],
	// Dad's face, while the player talks to him.
	point: Some([-1.6, 1.1, -5.5]),
	..Adaptation::natural()
});
```

- **`band`** is how dark and how bright the middle may be before anything changes: 1.5 stops either way in `natural()`.
- **`follow`** is how much of the rest is made up for. At 0.8, shade still looks like shade.
- **`limits`** are the most stops that it closes and opens by. `natural()` has −0.5 and +5, enough to find your way in a room without a lamp. With 5 stops, sunlight that falls through the door is white.
- **`opening`** and **`closing`** are how many seconds it takes, 1.5 and 0.4 in `natural()`. They are the same at every frame rate.
- **`point`** is a place that counts as much as the middle does, such as the face of whoever is speaking. It counts from close by only. Someone small in a wide view doesn't change the sky behind them.

The sun, a lamp, and a small dark hole hardly count. Neither does somebody who walks by, or a leaf in the wind: what is gone within half a second is not noticed. When the camera jumps to another place, the first picture there is right already. A jump is a turn of 20°, a step of 2 m, or a zoom by a quarter within a 60th of a second. No player turns that fast with a stick or a mouse, so spinning round under a roof opens the picture slowly.

Tell the engine about a cut that it can't see, such as a camera that goes through a wall, or a room that turns from night to morning around it:

```rust
use leptoskit::game::CameraCut;

world.insert(CameraCut);
```

Insert it in the frame that makes the cut. The next picture takes it out again. It also keeps [the frames before the cut](#smooth-edges-hair-and-leaves) out of that picture.

It costs 0.09 ms a frame at 2560×1440 on an M4, and works in a window and in a browser, with WebGPU and with WebGL2. Print styles and see-through backgrounds go without it.

### Put things on the ground

A basket in the shade of a roof seems to float. No sun reaches it, so it has no shadow, and the ground beneath it is as bright as the ground around it. In the real world, a thing keeps the sky's light from what is right next to it. Contact shadows do that:

```rust
use leptoskit::game::Render3dSettings;
use leptoskit::game::leptoskit_3d::AntiAliasing;
use leptoskit::game::leptoskit_3d::ContactShadows;

let settings = world.get_or_insert_default::<Render3dSettings>();
settings.post_process.hdr = true;
settings.post_process.anti_aliasing = AntiAliasing::OverTime;
settings.post_process.contact_shadows = Some(ContactShadows::natural());
```

Feet now stand on the sand, the inside of a sleeve is dark, and folds, ears, and eyes get their depth. Shiny things stop mirroring the sky where something is in the way: wet stone beside a wall, or a jaw above a neck.

- **`sky`** is how close something has to be to shade a surface, in metres. It's half a metre in `natural()`, the right size for people and what they hold. For a roof high above, [use light probes](#keep-the-sky-from-under-a-roof).
- **`sun`** is how far each surface looks toward the sun for something in between: 20 cm in `natural()`. It finds shadows that are too small for a shadow map, such as those of wood shavings. With 0, nothing looks.

It costs up to 0.9 ms a frame at 2560×1440 on an M4. In a forest it can even save time, because leaves behind other leaves are no longer lit. Only what's in the picture casts shade, so the underside of a stool stays a little too bright.

It needs `AntiAliasing::OverTime`, and works where that does: in a window, and in a browser with WebGPU. Toon and print styles go without it.

### Keep the sky from under a roof

A sky lights everything from all sides, also what is inside a house. The floor is as bright as the yard, and the underside of the roof is blue. Light probes change that. They are points all over a place, and each knows how much of the sky can be seen from there, and what light the ground and the walls around it send on. So a roof over a yard in the sun is dark above your head, and warm from the ground below.

Finding that out takes a minute or two, so your game doesn't do it. Write a small program that does it once, whenever the model changes, and keeps what it finds in a file:

```rust
use std::f32::consts::PI;

use leptoskit::game::glam::Mat4;
use leptoskit::game::glam::Vec3;
use leptoskit::game::leptoskit_3d::Asset;
use leptoskit::game::leptoskit_3d::LightProbes;
use leptoskit::game::leptoskit_3d::ProbeSettings;
use leptoskit::game::leptoskit_3d::Standing;

let village = Asset::from_slice(&std::fs::read("village.glb")?)?;
let moving = ["door".to_owned(), "canoe".to_owned()];
let things = [Standing { asset: &village, place: Mat4::IDENTITY, moving: &moving }];
let settings = ProbeSettings {
	near: [Vec3::new(-20.0, 0.0, -20.0), Vec3::new(20.0, 6.0, 20.0)],
	// The sun's way from morning to evening.
	suns: (0..=16)
		.map(|step| PI * step as f32 / 16.0)
		.map(|turn| Vec3::new(turn.cos(), turn.sin(), 0.3))
		.collect(),
	water: Some(-0.4),
	..ProbeSettings::default()
};
std::fs::write("village.probes", LightProbes::bake(&things, &settings))?;
```

- **`near`** is a box around where people walk, up to the roofs. The probes are closest together in there.
- **`suns`** are the directions the sun comes from in your game, in order, up to 24 of them. Leave about ten degrees between two, or less near the horizon. Without them, some light of a low sun gets behind walls.
- **`water`** is how high the water of a river or the sea stands. What lies below it sends no light back up.

Then give the file to the game:

```rust
use std::sync::Arc;

use leptoskit::game::LightProbes3d;
use leptoskit::game::leptoskit_3d::LightProbes;

let probes = LightProbes::from_bytes(include_bytes!("../village.probes"))?;
world.spawn((LightProbes3d(Arc::new(probes)),));
```

- **One file serves every hour and all weather.** The probes know which way the sky is open, and not how bright it is. Move the sun, and the light under the roof follows within a second.
- **People and things that move are lit by the probes around them.** Somebody who walks into a hut gets darker step by step.
- **Haze is lit by them too.** Under a roof or in a dark room it stops glowing with the sky outside. This needs a graphics card that can compute, which leaves WebGL2 out: there the haze looks as it does without probes.
- **What can move throws no shade of this kind, and no light.** Name those parts of the model in `moving`, such as a door or a canoe. Otherwise their shade stays behind when they leave.
- **The probes only know the models you give them.** Water that the game draws by itself is not in there, so say how high it stands.

They cost 0.85 ms a frame at 2560×1440 on an M2 Max. The file of a village has 4 to 7 MB. They work in a window and in a browser, with WebGPU and with WebGL2, in every scene with a `Sky`. Toon and print styles go without them.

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

## People who move

A walk that plays on the clock looks wrong as soon as the game changes the pace: the legs keep their rhythm and the feet skate. And a walk that is swapped for a stop halfway through a stride jumps. A `Character` takes care of both. It works the same in a window, in a browser, and headless.

```rust
use std::sync::Arc;

use leptoskit::game::Body;
use leptoskit::game::Character;
use leptoskit::game::CharacterPlugin;
use leptoskit::game::Mesh3d;
use leptoskit::game::Motion;
use leptoskit::game::Motions;
use leptoskit::game::Transform3d;
use leptoskit::game::leptoskit_3d::Asset;

let model = Arc::new(Asset::from_slice(include_bytes!("../assets/rider.glb"))?);
let body = Arc::new(Body::new(&model)?);
let motions = Arc::new(
	Motions::new()
		.with(&body, &Motion::new("stand"))?
		.with(&body, &Motion::new("walk").clip("Take 12").between(4.8, 6.2))?
		.with(&body, &Motion::new("mount").once())?,
);

app.add_plugin(CharacterPlugin);
app.world_mut().spawn((
	Transform3d::default(),
	Mesh3d::new(Arc::clone(&model)),
	Character::new(&body, &motions).playing("stand"),
));
```

- A **`Body`** is a model's skeleton. The model stands on the ground at `y = 0` and faces `+Z`, as glTF files do. It looks for bones named `pelvis`, `thigh_l`, `calf_l`, `foot_l`, `ball_l`, and the same with `_r`. For a model with other names, use `Body::with_names`. A file may be saved in any pose, such as sitting down: what counts is how the model stood when its skin was put on it.
- **`Motions`** are the clips it can play, or parts of them. One long take from a capture session can give you many. A motion loops unless you say `once`.
- A **`Character`** plays one motion at a time. Build the body and the motions once, and share them between everyone who looks alike.

Motions fit any model whose bones have the same names and rest in the same pose, so a child can use an adult's walk. Their steps are as long as their legs.

### Move them yourself

A motion never carries its character away. Your systems move the `Transform3d`, and the walk follows: half the speed takes half as many steps, and walking backwards plays it backwards. Motions that stay in one place, such as standing or waving, run on the clock.

If you move people with `move_character`, their `CharacterController` sits at the middle of a capsule, and the model stands on its feet. Give the model an entity of its own, half a body below, and make the controller its parent with `set_parent`. The walk follows the parent.

Say what to play in the same system. Asking for what already plays changes nothing, so there is no need to remember what you asked for last:

```rust
app.add_fn(Stage::FixedUpdate, "walk", |world: &mut World| {
	world.for_each::<(&mut Character, &mut Transform3d, &Going)>(|(character, place, going)| {
		if going.speed > 0.1 {
			character.play("walk");
			place.translation += place.rotation * Vec3::Z * going.speed / 60.0;
		} else {
			character.play("stand");
		}
	});
});
```

For a start, a stop, or a turn on the spot, the performer's own timing looks better than a constant speed. `character.stride(dt)` says how far the motion goes in the next `dt` seconds, and `stride.from_place(&place)` is where that takes the character.

### Sit on something in the same file

A motion puts the hips over the character's place and turns them to face ahead, wherever the performer was. That is wrong for someone who sits on a bench, or holds a tool, that is part of the same model: they would slide off it. `anchored` keeps them where the clip has them:

```rust
Motion::new("carve").anchored()
```

When they look at someone, leave the chest out with `Gaze::at(boy).chest(0.0)`, so that their hands stay on their work.

### Change at any moment

A change starts from however the body stands and moves at that moment, and takes a quarter of a second. It may come in the middle of another change. A `Cue` says more than a name does:

```rust
character.play(Cue::new("run").over(0.4).speed(1.1).from(character.phase()));
```

`from` starts part of the way in, from 0 to 1. Starting a run at the walk's phase keeps the feet in step, and starting each person in a crowd at their own phase keeps them from marching. `again` starts a motion over that is already playing.

`character.bone("hand_r")` says where a bone is, in the character's own space, for something they hold.

Characters move in `Stage::FixedPostUpdate`, after everything in `Stage::FixedUpdate`, so the same start and the same inputs give the same poses.

### Lay one motion over another

Someone who carries a bowl walks, stops, and turns like anybody else, with one arm bent in front of them. You don't need a second walk for that. Make a clip of the arm alone, and lay it over whatever plays:

```rust
boy.play("walk");
boy.set_layer("carry_right", 1.0, 0.3); // all of it, in 0.3 seconds

// Before he sits down, or gives it away.
boy.set_layer("carry_right", 0.0, 0.3);
```

A layer is a motion like the others, so add it to the `Motions`. It turns only the bones that its clip turns. In that clip, leave all other bones out, or at rest from the first frame to the last. The hips and the face always do what the motion under it does.

**It keeps pace with what is under it.** When the walk is half way through, so is the arm. Make the clip as long as one round of your walk, and the arm sways with the steps. Over someone who stands, it hardly moves.

Say it once, or on every step. A weight between 0 and 1 takes the bones part of the way. With 0 seconds it is there at once, for a weight that you move yourself. `boy.layer("carry_right")` says how much of it there is.

Several can be on at once, such as an arm that carries and the fingers of the other hand around a stick. Where two turn the same bone, the one that came later lies on top. A hand that [reaches for something](#reach-for-things) and fingers around [what they hold](#carry-things) go before all of them, so an arm can come down to a table and go back to carrying.

A layer doesn't see the body. An arm made for someone upright goes into the thighs of someone who sits, so take it away before they bend down. Each layer takes about a seventh of a microsecond a step for each person, and nothing for those who have none.

### Feet that stay where they are put

Captured feet slide a little, and on a slope or a step they float or sink. A `Character` holds each foot to the ground for as long as it stands, lays it on slopes, takes it over steps, and lowers the hips when a leg would not reach. For that it has to know when each foot is down. Work that out once, in the tool that prepares your models, and store it in the file:

```rust
let file = std::fs::read("take.glb")?;
let body = Body::new(&Arc::new(Asset::from_slice(&file)?))?;
let labels = body.find_contacts("Take 12")?;

std::fs::write("rider.glb", Asset::label_clip(&file, "Take 12", &labels)?)?;
```

`find_contacts` expects a take on a flat floor. The labels are called `heel_l`, `ball_l`, `heel_r`, and `ball_r`, and you can write them by hand where it gets one wrong. In a clip without labels the feet are left as they are.

The ground is every `Collider` in the world that is not a sensor and not part of a person, and every `MeshCollider` ([a model to walk on](#ground-made-from-a-model)). Give what people should step through a layer of its own, and name the layers they stand on with `.stand_on(layers)`. What is only in the picture, such as a print in the snow with no collider, is not felt. In a world with no colliders, the ground is at the character's own height.

A foot that is left too far behind takes a step of its own, one foot at a time. So someone who is pushed, or turned around while they stand, steps back under themselves.

`character.feet()` says whether each foot is held and how far it has slid since it came down, in metres. Put it on the screen while you tune a motion:

```rust
if let Some([left, right]) = character.feet() {
	println!("left {:.1} mm, right {:.1} mm", left.slide * 1000.0, right.slide * 1000.0);
}
```

A loop is worth choosing with care. If its last pose is far from its first, the difference is spread along the way, and the legs have to make up for it. `.hold_feet(false)` shows a motion without any help.

Models made for games often have extra bones in the arms and legs, such as `lowerarm_twist_01_l`, that keep the skin at a wrist from wringing. No clip needs to move them: a `Character` works them out after everything else. List bones with other names in `BodyNames::twists`.

Feet follow ground that goes up and down with them, such as a lift. They do not yet follow a platform that moves sideways.

### Ground made from a model

Boxes and spheres are quick to put under a house or a rock, but a muddy bank has no such shape. A `MeshCollider` makes the triangles of a model solid. People walk on it, their feet lie on it, and `physics_raycast` and `physics_sphere_cast` hit it.

Say which parts of the model to walk on. Leaves, ropes, and nets are best left out: people get caught in them, and they are most of the triangles. A piece is what one node has of one material, so you can choose by either:

```rust
let landing = Asset::from_slice(&std::fs::read("landing.glb")?)?;
let ground = landing
	.pieces()
	.filter(|piece| piece.node().starts_with("ground") || piece.material() == "planks");
let solid = TriangleMesh::new(ground)?;

world.spawn((Transform3d::default(), MeshCollider::new(Arc::new(solid))));
```

Give it the `Transform3d` that the model has. The scale of that is ignored, as it is for every collider.

A place with 176,000 triangles takes a tenth of a second to make on an M4 Mac, which is a visible hitch in the middle of a game. So make it when you prepare your models, and store the bytes next to them. Reading them takes about a millisecond:

```rust
// In the tool that prepares your models.
std::fs::write("landing.solid", solid.to_bytes())?;

// In the game.
let solid = TriangleMesh::from_bytes(&bytes)?;
```

The bytes are good for one version of the format. After an update of leptoskit that changes it, `from_bytes` says so, and you make them again.

A hit knows which triangle it is on, and what that is made of. That is how a step in mud can sound unlike one on wood. When `character.feet()` says that a foot has just been planted, look straight down from it:

```rust
let hit = physics_raycast(world, foot + Vec3::Y * 0.3, Vec3::NEG_Y, 0.6, GROUND);

match hit.and_then(|hit| hit.material(world)) {
	Some("mud") => play("squelch"),
	Some("planks") => play("knock"),
	_ => play("step"),
}
```

`GROUND` is the layer you gave the ground with `.on_layers(GROUND)`, so that the ray doesn't hit the person whose foot it is.

A `RigidBody` falls through a model. Where a barrel or a coin has to land, put a `Collider` just under the model's surface as well. The model can move, and feet follow it up and down, but not yet sideways.

### People who stand still

Someone who stands perfectly still looks like a statue, and a captured clip of a second or two looks like a machine. So a `Character` that stands moves a little by itself. It shifts its weight from one leg to the other, breathes, and looks about with its eyes and then its head. Its hips and knees move, and its feet stay where they are.

You write nothing for this. No two people do it together, and the same start gives the same movements, because they come from the entity, or from `.seed(number)`. One call makes it calmer or turns it off:

```rust
character.set_idle_motion(0.4); // tired of waiting, but polite
character.set_idle_motion(0.0); // a guard at attention, or the dead
```

1 is what people do unless you say otherwise. A new strength is followed softly, so you can change it at any moment.

It stays out of the way of your motions. It fades as soon as a motion that goes somewhere begins, and what a motion moves much itself is left to it: someone who dances does not also shift their weight. Someone who sits or lies has no weight to shift, but still breathes and looks about.

The bones it moves are the ones Unreal's skeletons call `spine_01`, `clavicle_l`, `neck_01`, `head`, and `eye_l`. Name others in `BodyNames`. Bones your model does not have are left out, and a face without bones for its eyes looks about with the shapes `eyeLookInLeft`, `eyeLookUpLeft`, and so on.

### Look at things

People who never look at each other seem to be in different games. Tell a character what to look at, and they do it the way people do: the eyes jump there, the head follows, and the chest helps when it is far to the side.

```rust
dad.look_at(Vec3::new(4.0, 1.2, 0.0)); // a place in the world
dad.look_at(boy); // into his eyes, wherever he goes
dad.look_at(Gaze::at_bone(boy, "hand_r")); // at what he does with his hands
dad.look_freely(); // that is enough
```

Say it once. The look follows an entity by itself, and it begins, changes, and ends softly. While it lasts, the eyes jump about on the target a little, as real eyes do. A look that goes far comes with a blink. Something behind them, or something that is gone, they leave alone until they can see it.

It goes on top of any motion, so someone can walk past and keep looking. Two settings change how much of it there is:

- `Gaze::at(boy).weight(0.5)` turns everything only half of the way from where the motion has it. Use it to keep some of what a performer did with their head.
- `Gaze::at(boy).chest(0.0)` leaves the chest out, for someone whose hands hold on to something. They cannot see as far to the side then.

The eyes are the bones `eye_l` and `eye_r`, or what `BodyNames::eyes` says. Give the face the shapes `eyeLookUpLeft`, `eyeLookDownLeft`, and the same on the right, and the lids go along with the eyes. Without them, someone who looks at their own hands seems to stare. Leave these shapes out of the eyeballs, or they turn the eyes a second time. A model without bones for its eyes turns them by the same shapes, and by `eyeLookInLeft`, `eyeLookOutLeft`, and the same on the right. The angles suit people, so an animal will turn its head like one.

### Reach for things

A captured motion doesn't know how high your table is or where the boy stands. So a hand that should rest on his shoulder floats beside it or sinks in. Tell the hand where to go, and the arm gets it there:

```rust
// Flat on the side of a post that faces along +Z.
dad.reach_for(Hand::Right, Touch::at(post).facing(Vec3::Z));
// On the boy's shoulder, 3 cm over the joint, wherever he goes.
let shoulder = Touch::on_bone(boy, "upperarm_r").facing(Vec3::Y);
dad.reach_for(Hand::Left, shoulder.above(0.03));
// That is enough.
dad.let_go(Hand::Right);
```

Say it once. The hand sets out from wherever the motion has it, comes down softly, and stays on what moves. It takes between 0.3 and 0.7 seconds, by how far it is, or what you say with `.over(seconds)`. It goes on top of any motion, so someone can sit down or bend their knees with both hands on a basket. Something that jumps to another place is reached for anew.

**The game moves things, and hands follow.** They do so in the same step, and never pull. To lift a basket, wait until both hands are there, and then move the basket:

```rust
for (hand, side) in [(Hand::Left, "handle_l"), (Hand::Right, "handle_r")] {
	dad.reach_for(hand, Touch::on(basket, side).grip(0.012));
}

if [Hand::Left, Hand::Right].map(|hand| dad.hand(hand)) == [Reach::There; 2] {
	lift(basket);
}
```

`dad.hand(hand)` is `Free`, `Reaching`, `There`, or `OutOfReach(metres)`. An arm never stretches. When it can't get there, the hand goes back to the motion as softly as it came, and the number says how much nearer the thing has to be. It is 0 when only the wrist can't turn that way, and infinite when there is no such thing.

There are four ways to say where:

- `Touch::at(point)` is a place in the world.
- `Touch::at(entity)` is where that entity is, with `.offset(metres)` for a spot on it.
- `Touch::on(basket, "handle_r")` is a named part of its model. In Blender, add an empty there. Its `-Y` axis points out of the surface, and its `+Z` axis is where the fingers go. In the file these are `+Z` and `+Y`. The hand goes along with a part that you move with `Parts3d`, such as the lid of a chest. It doesn't see a clip that moves the part.
- `Touch::on_bone(boy, "upperarm_r")` is a joint of another character. People are stepped before those who touch them, so a hand on somebody who dances is exact too.

`.facing(way)` is out of the surface, against the palm, and `.pointing(way)` is where the fingers go. Leave them out, and the hand comes from the arm's side and turns whichever way is easiest for the wrist. For a point they are directions in the world. On an entity they turn with it. On a bone they are as if its owner stood upright and looked along `+Z`, so `Vec3::Y` is always the top of a shoulder.

A joint is inside the body, so say with `.above(metres)` how far over it the skin or the cloth is. Measure it in Blender: select the head of the bone in Edit Mode, press Shift+S and choose _Cursor to Selected_, and compare the height of the cursor with that of the surface above it. Measure both shoulders of someone whose cloth covers only one.

The fingers have three shapes:

- `.flat()` is what you get without a word: the palm and all fingers on a flat surface.
- `.relaxed()` rests on the heel of the hand and the fingertips.
- `.grip(radius)` closes around a bar of that radius, in metres, as far as each finger goes. The place is then the middle of the bar. The thumb comes round to the other side of it and faces the fingers, if the hand is large enough: up to a thickness of about 6 cm for an adult and 4 cm for a small child. Around a thin handle it lies on the fingers, and on something thicker it stays beside them. A child's shoulder is a bar of about 4.5 cm too: `shoulder.above(0.03 - 0.045).grip(0.045)`.

**The chest helps when the arm is too short.** It turns by up to 20° and leans by up to 15°, for both hands at once. The hips and the feet stay where they are, so let people walk up to things. While a hand is on something, the chest belongs to the hand: who looks at something as well does it with their head and eyes. `.chest(0.0)` keeps the chest still, for someone whose other hand is at work in the motion.

The joints stop where a person's do. A wrist bends by 70° to 75°, so a hand at the end of a long arm can't lie flat on a very low table. It then lies on its heel, its fingertips, or its edge. An arm goes straight to its place, and doesn't see a wall in between.

The bones are `upperarm_l`, `lowerarm_l`, `hand_l`, `index_01_l` to `index_03_l`, and so on, or what `BodyNames::arms` says. How the palm lies and how the fingers bend is measured from the model, so any hand will do. Reaching with both hands takes about 5 microseconds a step for each person on a Mac mini, and nothing for those who don't.

### Carry things

Once a hand is on a mango, the mango should go where the hand goes. Say what the hand holds, with the same touch that brought it there:

```rust
// The mango is 5 cm high, and the hand comes from above.
let touch = Touch::at(mango).facing(Vec3::Y).grip(0.025);

if dad.hand(Hand::Right) == Reach::There {
	dad.hold(Hand::Right, touch);
} else {
	dad.reach_for(Hand::Right, touch);
}
```

You can run this on every step: a hand doesn't reach for what it has. From then on the arm does what the motion does, the fingers stay closed, and the mango is in the hand in every step and in every picture between two steps. `dad.held(Hand::Right)` says what is in there.

**A clip can bring the hand down instead.** Call `hold` when the clip has it there. The mango doesn't have to be in exactly the right place: up to 30 cm off, it slides into the hand within a fifth of a second. From further away, such as out of a bag, it is there at once.

```rust
if dad.motion() == Some("pick_up") && dad.phase() > 0.5 {
	dad.hold(Hand::Right, touch);
}
```

Both together look best. The clip bends the body, and `reach_for` guides the hand over the last few centimetres.

**How a thing lies in the hand** is up to the touch. `.facing` is the side of it that the palm is on, and `.pointing` is where the fingers go before they bend. What you leave out stays as it is at that moment. For a lump, `.grip` takes half of its height. For something flatter than it is wide, let the fingers close a little wider and bring the palm nearer by as much: a stone 3 cm high and 6 cm wide lies well with `.above(-0.0045).grip(0.0195)`. For a spear, `Touch::on(spear, "grip")` uses an empty in its model.

**A hand that reaches brings along what it holds.** The place is then where the middle of the thing goes. That is how someone puts a mango on a table without a clip made for that table:

```rust
let place = Touch::at(on_the_table + Vec3::Y * 0.025).facing(Vec3::Y);
dad.reach_for(Hand::Right, place);

if dad.hand(Hand::Right) == Reach::There {
	dad.let_go(Hand::Right);
}
```

**`let_go` also throws.** Give the thing a `RigidBody::dynamic(kilograms)`, and it goes on as fast as the hand was at that moment. Call `let_go` where the clip lets go. Without a body it stays where it is, which is what you want for something put down.

**To give it to somebody,** start the clip of the one who gives and the clip of the one who takes in the same step. Clips on the spot run on the clock, so both stay at the same moment. Give the file a [label](#feet-that-stay-where-they-are-put) where the thing passes, and let the other hand hold it then:

```rust
if they_meet {
	boy.play("give");
	dad.play("take");
	// A look turns the chest, and takes the hands along.
	boy.look_freely();
	dad.look_freely();
}

let mut labels = clips.clip_labels("give").iter();
let passes = labels.find(|label| label.name == "passes").map_or(0.0, |label| label.start);
let left = passes - boy.phase() * boy.motions().duration("give").unwrap_or(0.0);

if dad.motion() == Some("take") && dad.held(Hand::Right).is_none() {
	// The boy's palm is on top of the mango, so the side below is free.
	let below = Touch::at(mango).facing(Vec3::NEG_Y);

	if left <= 0.0 {
		dad.hold(Hand::Right, below.grip(0.025)); // the boy's hand opens
	} else if left <= 0.6 {
		dad.reach_for(Hand::Right, below.above(0.025).over(0.6));
	}
}
```

Put the two where the clips were made for. `reach_for` makes up for the last few centimetres, so the same clips suit a taller man. Let the hand come open, on a side that the other hand leaves free, or their fingers go through each other.

While it is held, gravity and other bodies leave it alone, and its `Collider` is a sensor, so nobody trips over what they carry. It becomes solid again as it is let go of. If somebody else takes it, the first hand opens by itself. If whoever holds it is gone, it falls.

A second hand on the same thing, with `reach_for`, is a step behind while the first moves it. For a large basket, move the basket yourself and let both hands reach for it, as above. Holding something takes about a third of a microsecond a step.

### Talk

A voice that comes from a still face sounds as if it came from somewhere else. Give someone the recording of a line, and when each of its letters is said, and their lips, jaw, and brows go along with it:

```rust
// Once, where the line is loaded.
let voice = AudioClip::new(48_000, samples);
let line = Arc::new(Speech::new(&voice, &letters));

// Later, in the step in which the sound starts.
character.say(&line);
```

A `Letter` is one character of the text and the seconds at which it begins and ends. Services that make voices from text can send these with the sound. ElevenLabs does when you ask for timestamps: take its `normalized_alignment`, in which numbers are written out as words. For the recording of an actor, a tool called a forced aligner finds them.

The letters say which way the lips go, and the voice says how far. So lips meet for every _m_, _b_, and _p_, are round for _go_ and _two_, and the lower one slips under the teeth for _f_ and _v_. Someone who speaks up opens their mouth further, and shuts it in a pause. Brows go up a little with the loudest words, and more with a question. Nobody says what is in square brackets, such as `[softly]`.

- `character.saying()` is the second of the recording they are at, or `None` when they are done.
- `character.hush()` interrupts them, and so does another line. The mouth gets there softly.
- `character.say_from(&line, seconds)` begins in the middle. Lines run on the clock of the game. If your sound can start late or stop to load, call this on every step with where the sound is, and the lips stay with it.

All of it goes on top of [the face they have](#faces), so people can smile while they talk. For hands and nods that go with the words, [lay a motion over the one they play](#lay-one-motion-over-another).

The model needs the mouth shapes that ARKit names. `jawOpen` is the one it can't do without, and `mouthClose` lets the lips meet while the jaw is open. The others are `mouthPucker`, `mouthFunnel`, `mouthRollLower`, `mouthRollUpper`, `browInnerUp`, and the left and right ones of `mouthLowerDown`, `mouthUpperUp`, `mouthStretch`, `mouthSmile`, `mouthPress`, and `browOuterUp`. Give `jawOpen` to all that hangs on the jaw: the lower teeth, the tongue, and a beard. What doesn't have it stays where it is when the jaw drops.

Letters go by English spelling, and a name goes by its letters. For another language, or a laugh, pass no letters (`&[]`). The jaw then follows how loud the voice is, but the lips never meet, which shows up close.

A `Speech` takes about 1.5 milliseconds to work out for ten seconds of voice, so make it where you load the sound. After that, someone who talks costs hardly more than someone who is silent.

### Faces

A face in a model is a set of shapes, called morph targets: a jaw that drops, a corner of the mouth that rises. Models made for face capture name them the way ARKit does, such as `jawOpen` and `mouthSmileLeft`. Where a model writes `mouthSmile_L` instead, both names work in your code. A clip that moves a face plays on a `Character` like the rest of it.

Your game goes on top of that, from any system. This smiles a little, over half a second:

```rust
character.set_face("mouthSmileLeft", 0.25, 0.5);
character.set_face("mouthSmileRight", 0.25, 0.5);
```

The weight goes from 0 to 1. It stays until you set another, and 0 leaves the shape to the clip again. You can call it on every step: asking for the same thing changes nothing, and a new weight is followed softly, even half way to the last one. `character.face("jawOpen")` says where a shape is now.

People blink without any code when their model has `eyeBlinkLeft` and `eyeBlinkRight`. They do it about fifteen times a minute, at irregular moments, and no two together. The moments come from the entity, so the same start gives the same blinks. `.seed(number)` fixes them for one character, and `character.set_blinking(false)` stops them, for someone who stares.

Some things a face never does, whoever asks for them. By default these keep a person's eyes believable. `eyeWideLeft` and `eyeWideRight` go to half at most, so white shows above the iris and not below it as well. They give way as the eyes look up, and there is nothing left of them once the mouth is open and round. Change the list in `BodyNames::caps`, or empty it for a cartoon:

```rust
let names = BodyNames {
	// A smile that gives way to a frown.
	caps: vec![ShapeCap::new("mouthSmileLeft", 1.0).gives_way_to(["mouthFrownLeft"], 0.5)],
	..BodyNames::default()
};
let body = Arc::new(Body::with_names(&model, &names)?);
```

A face is added up from its shapes once a frame, and the GPU then draws it as if it had only one. Adding up takes time for every vertex that a shape moves: about a tenth of a millisecond for a head of 4,600 vertices with 57 shapes at work. So the game leaves out what nobody can see. A shape that weighs less than 0.005 is not drawn, a face more than about three metres away shows its twelve strongest shapes, and one too small to make out shows none. How far that is follows from the size of the face in the picture, so a telescope brings all of it back. Shapes come and go softly.

**Clothes can have shapes too.** A long wrapper needs one that opens it where a knee comes forward, or the knee goes through the cloth. Move it in the clip, together with the legs. You don't have to tell the game which shapes those are: one that moves less of the head than of everything else is drawn at the weight the clip gives it, however faint it is and however far away the person is, and it takes none of the twelve places. Four of them on a wrapper of 5,000 vertices take about 25 microseconds a frame on a Mac mini, and 3 on a version of 500 vertices for people further away. With no more than three at work at a time, it is less than half of that.

**Folds need light of their own.** A vertex turns with the bones it follows, and does not know that its neighbours go elsewhere. So a skirt that a knee lifts into a fold is lit as if it still hung flat, and the picture looks like printed cloth. Name such parts when you load the model, and their light follows their surface:

```rust
let person = Asset::from_slice(&bytes)?.with_surface_normals(["Skirt", "Shawl"])?;
```

It works on every platform. The names are those of the parts in the file, and one that is not there is an error. The shapes of these parts need no normals in the file, and any they have are not read.

Ask for it for clothes. A body that bends at its joints looks nearly the same without, and what is not named costs nothing. Each level of detail is a model of its own, so choose for each:

- With up to four shapes at work at once, name the clothes in every level. The light then changes less from one level to the next than if none of them were named.
- With more, name them in the first two levels only. Every shape at work adds to the cost, and from 6 metres on, a fold is a few pixels wide. The light on it changes a little more when the third level comes, by about a quarter.

For twenty people between 1.5 and 25 metres away, either takes less than 0.15 ms of a frame at 1080p on a Mac mini with an M4.

Two things help with faces that were recorded from an actor, which have a little of nearly every shape:

- Give the head a mesh of its own in the model, and only that mesh the shapes. In one mesh with the body, the whole body is sent to the GPU again each time the face moves.
- Raise `BodyNames::faintest_shape` when many such faces are close to the camera at once.

### Fewer triangles from further away

A person of 80,000 triangles looks good up close. At 20 metres the same person is a hundred pixels high, and a street of them takes longer to draw than the street. So people are often made in several levels of detail: the same skeleton, with fewer and fewer triangles. Give them all to the `Body`, once:

```rust
let body = Arc::new(
	Body::new(&finest)?
		.with_level(&fine, 1.0)?
		.with_level(&coarse, 1.0 / 3.0)?
		.with_level(&coarsest, 0.1)?,
);
```

The number is how much of the picture's height someone takes who stands. A grown person fills the picture from about 2 metres, a third of it from 6, and a tenth from 20. Below that number the level is drawn. It goes by the picture and not by metres, so a child changes sooner than an adult, and a telescope brings the finer level back.

There is nothing else to do. `Mesh3d` keeps the finest model, and one `Body` serves everyone who looks alike. Whatever goes on goes on through a change: the step, the blend, what an arm does, where they look, and what they hold. A character is always worked out on the finest model, so the game plays the same wherever the camera is. Someone who sways at the border does not flicker, because the finer level only comes back when they are a tenth larger than that.

Twenty people of 80,000 triangles, 10 to 30 metres away, took 7.6 ms of each frame at 1920×1080 on a Mac mini. With four levels they took 1.3 ms. All levels go to the GPU in the first frame that draws someone, so later ones don't stop for it. Pictures that the files share are there once.

How well a change hides is up to the models:

- A level has the bones of the finest one, with the same names in the same places. It may do without some, such as those of the fingers. If a bone is somewhere else, `with_level` fails and names it.
- Shapes go by their names. When the next level has no face, the face relaxes shortly before it comes, so leave faces out only where nobody can read them.
- A shape that moves clothes belongs in every level. Otherwise the knee goes through the wrapper in the one without.
- Keep the outline and the colours. Hair is the first thing to look different, so make its strands wider as you take some away.

## Sound

A silent world feels weightless, and lip-sync drifts when speech follows a mix-ahead buffer instead of what has left the speakers. `AudioMixer` mixes 3D spatial sound and physical material impacts in pure Rust with no extra dependencies. Turn on the opt-in `audio` feature on `leptoskit_game` to decode MP3 and Ogg Vorbis files and stream directly to the speakers.

### Play sounds and sync lips

Install `AudioOutputPlugin` (with the `audio` feature) to open the system audio device on macOS, Linux, and Windows, or Web Audio when paired with `web` in a browser. If a machine has no audio output device, such as a headless server, the engine logs a single warning once and runs cleanly in silence.

```rust
use leptoskit::game::AudioClip;
use leptoskit::game::AudioMixer;
use leptoskit::game::AudioOutputPlugin;
use leptoskit::game::GameApp;
use leptoskit::game::SpatialAudioSource;

let mut app = GameApp::new();
app.add_plugin(AudioOutputPlugin);

let clip = AudioClip::from_ogg(include_bytes!("../assets/line.ogg"))?;
let id = app.world_mut().get_mut::<AudioMixer>().unwrap().add_clip(clip);
let voice = app.world_mut().spawn((SpatialAudioSource::new(id),));
```

- **Decode MP3 and Ogg Vorbis** with `AudioClip::from_mp3`, `AudioClip::from_ogg`, or `AudioClip::decode`. Stereo recordings downmix cleanly to mono at their original sample rate, and corrupt or truncated data returns an `AudioError`.
- **Follow what was heard** with `source.heard_secs()` or `source.heard_cursor_samples()`. Both account for buffer and hardware latency so `Character::say_from` stays locked to the audible voice rather than the mix-ahead cursor.
- **Pause without clicks** with `mixer.pause()` or `source.pause()`. Playback freezes its cursor immediately and fades cleanly to silence well within 100 ms; `resume()` continues from the exact paused sample.
- **In a browser**, Web Audio starts suspended until the first pointer, key, or touch gesture and resumes automatically once unlocked.

### Material impact sounds

When two things collide, one call synthesizes and spatializes the impact with no sound files required. Built-in materials (`Wood`, `Clay`, `Stone`, `Metal`, `Cloth`, `Earth`, and `Water`) combine via Hertzian contact stiffness and modal resonances, and cached clips reuse a fixed voice pool with zero steady-state heap allocations.

```rust
use leptoskit::game::ImpactMaterial;
use leptoskit::game::ImpactStrength;
use leptoskit::game::glam::Vec3;
use leptoskit::game::play_impact;

play_impact(
	world,
	ImpactMaterial::Wood,
	ImpactMaterial::Stone,
	ImpactStrength::from_speed(3.2),
	Vec3::new(1.5, 0.4, -2.0),
);
```

Pass `ImpactStrength::LIGHT`, `ImpactStrength::MEDIUM`, `ImpactStrength::HARD`, a normalized `0.0..=1.0` float, or `ImpactStrength::from_speed(mps)`. Call `mixer.set_material_profile` to tune resonances, damping, hardness, or noise for any material, and `mixer.prewarm_impacts()` at startup to keep gameplay impacts allocation-free from the very first hit.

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
