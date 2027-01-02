# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Breaking changes

#### Characters give way and step over obstacles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2019](https://github.com/leptoskit/leptoskit/pull/2019)

`Character` now supports layered physical reactions and obstacle-clearing swing trajectories without interrupting the active motion:

- **Layered physical reactions:** `Character::react` (and shorthands `stumble`, `shove`, and `flinch`) layer directional hip, spine, shoulder, head, and arm recoil onto any playing clip using critically-damped springs, controlled through `character::Reaction` (`ReactionKind`, `.intensity`, `.twist`, `.over`, `.in_local_space`). Read-only state is available via `Character::reaction_weight` and `Character::reaction` (`ReactionState`).
- **Obstacle-clearing foot swings:** During a foot's swing phase, `CharacterPlugin` detects low `Collider` and `MeshCollider` obstacles protruding along the stride corridor and lifts the sole smoothly over their top clearance height while keeping zero raycast overhead on clear flat ground, slopes, and stairs.

#### Real-time 3D rendering, characters, water, and game hosts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

`leptoskit_3d` and `leptoskit_game` add real-time desktop (`GameWindow`) and browser (`GameCanvas`) hosts, animated characters with foot placement, facial morphs, speech, eye gaze, and hand IK, interactive water with wakes and buoyancy, physical sky, environment probes, local exposure, AgX tone mapping, contact shadows, reloadable assets, and GPU/CPU performance optimizations. `leptoskit_cli` updates its bundled game-host skill reference.

**Breaking Rust API changes (`leptoskit_3d`).** `ProceduralMaterial::subsurface` now takes a third `depth: f32` argument, and `Ktx2Format::from_vk_format` is no longer `const`. New variants were added to `gltf::LoadError`, `ktx2::Ktx2Format`, `protocol::Backdrop`, `protocol::Op`, and `protocol::ToneMapper`. Struct literals or exhaustive patterns on `Asset`, `CsmCascades`, `PostProcessConfig`, `ShadowConfig`, `FrameStats`, and `gltf::json` structs (`Animation`, `Image`, `Material`, `MaterialExtensions`, `MaterialSpecular`, `MaterialVolume`) should use `Default::default()` / `..`.

**Breaking Rust API changes (`leptoskit_game`).** Removed `hierarchy::propagate_transforms`, `sim::post`, and `sim::clear_posts` (use `GameApp::sender` / `RunningGame::sender` or `GameSender` instead). New variants/fields were added to `Error`, `ecs::schedule::Stage`, `physics::PhysicsRaycastHit`, and `render3d::Render3dSettings`.

#### Continuous swept tool hit detection

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2021](https://github.com/leptoskit/leptoskit/pull/2021)

`leptoskit_game` adds continuous swept hit detection (`sweep_first`, `sweep_all`, `sweep_first_with_material`, `sweep_all_with_material`, `ToolShape`, `SweepQuery`, `SweepHit`, and `SurfaceMaterial`) for tools, blades, shafts, heads, and projectiles moving between simulation poses or world-space endpoints.

- Supports point/tip (`ToolShape::Point`), segment/edge/capsule (`ToolShape::Segment`), and offset head (`ToolShape::Head`) geometries, subdividing fast rotational arcs so swings cannot tunnel through thin targets.
- Queries both primitive `Collider` shapes and `MeshCollider` triangle BVHs, returning the earliest normalized time of impact `t`, world-space contact point, outward unit normal, surface material, triangle index, and instantaneous impact velocity and speed including angular lever-arm velocity.
- Supports entity ignore lists, layer masks, optional sensor hits, and caller-provided material lookups.

### Features

#### The thumb faces the fingers around what a hand holds

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

With `Touch::grip`, the thumb bent beside the fingers, so its tip stood 2 cm off a mango and a hand seemed to balance it. Now the thumb comes round to the other side and closes against the fingers:

```rust
// The mango is 5 cm high.
dad.reach_for(Hand::Right, Touch::at(mango).facing(Vec3::Y).grip(0.025));
```

There is nothing to set. How far a thumb gets is worked out from the skin of the model: around about 6 cm for an adult, and 4 cm for a small child. Around a thin handle it lies on the fingers. On something thicker, such as a shoulder, it stays beside them as before. `.flat()` and `.relaxed()` don't change.

#### Characters saved sitting down can look up

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A model may be saved in any pose, such as sitting bent over some work. A `Character` took that pose for upright and looking ahead. So someone who sat with their head down kept it down when you told them to look at a person in front of them.

What counts now is the pose the model had when its skin was put on it. The front of the head and the eyes, the soles of the feet, and the height of the hips are all measured there. Models that are saved the way they were made, which is nearly all, move exactly as before.

- **`Motion::anchored()`** keeps the body where the clip has it in the file. Use it for someone who sits on a bench or holds a tool that is in the same file. Without it, a motion puts the hips over the character's place and turns them to face ahead. A clip that never moves the hips is anchored by itself.
- **`Asset::bind_pose()`** in `leptoskit_3d` says where each part of a model was when its skin was put on.

#### A 3D scene can stand under a real sky

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A `Sky` lights a 3D scene from outdoors: a sun, a sky with clouds, and the haze between you and the hills. The shade and the reflections come from the same sky you see, and the sun glows and has its real size.

```rust
let settings = world.get_or_insert_default::<Render3dSettings>();
settings.sky = Some(Sky {
	toward_sun: [0.3, 0.4, -0.8],
	visibility: 5_000.0,
	..Sky::default()
});
settings.backdrop = Backdrop::Sky;
```

- Light is in lux, lamps are in candelas, and `ev100` is a camera's exposure value, so numbers from a light meter work. A sky takes the place of the scene's directional light and of `exposure`.
- `zenith`, `horizon`, and `cloud` are the sky's colours. `zenith_height`, `blend`, and `glow` shape how they meet, and [the guide](https://leptoskit.dev/docs/game-engine#light-a-place-outdoors) says what each does to the picture.
- With the same colours, the sky matches the one Blender renders to within 2%.
- It draws in a window and in browsers, with WebGPU and WebGL2, and wherever a `Scene3d` draws. In a scene without the game engine, send `Op::SetSky`.

A scene without a sky draws exactly as it did, and pays nothing for this. A `match` on `Backdrop` or `Op` that names every case needs an arm for the new one. A native app needs a host built with this version before its interface sends a sky.

#### A 3D scene can use Blender's tone curve

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

`ToneMapper::AgXMediumHighContrast` shows light as Blender does with the view `AgX` and the look `Medium High Contrast`, so you can put a scene beside its Blender render and compare the two. Greys match to within 1 in 255, and most colours to within 4. The purest blues and reds are up to 40 away.

```rust
let settings = world.get_or_insert_default::<Render3dSettings>();
settings.post_process.tonemap = ToneMapper::AgXMediumHighContrast;
```

In a scene without the game engine, send it with `Op::SetPostProcess`. It draws wherever the HDR pipeline does: not with WebGL2, and not in stereo, where scenes keep Khronos PBR Neutral.

The other tone curves have not changed, and `ToneMapper::AgX` is still its own curve. A `match` on `ToneMapper` that names every curve needs an arm for the new one. A native app needs a host built with this version before its interface asks for the curve.

#### Characters walk at the pace you move them

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A game can now give a model captured motion that follows its simulation. A `Character` plays motions by name, cut from any clip of a glTF model:

```rust
let body = Arc::new(Body::new(&model)?);
let motions = Arc::new(
	Motions::new()
		.with(&body, &Motion::new("stand"))?
		.with(&body, &Motion::new("walk").clip("Take 12").between(4.8, 6.2))?,
);

app.add_plugin(CharacterPlugin);
app.world_mut().spawn((
	Transform3d::default(),
	Mesh3d::new(Arc::clone(&model)),
	Character::new(&body, &motions).playing("stand"),
));

// Later, in any system:
character.play("walk");
```

- A walk advances by how far you move the character, so half the speed takes half the steps. Your code owns where the character is; a motion never carries it away.
- A change of motion starts from however the body stands and moves at that moment, also in the middle of another change, and nothing jumps.
- One set of motions fits every model with the same bones, whatever its size, so a child can use an adult's walk.
- `Character::stride` moves a character the way the performer moved, for starts, stops, and turns.
- `Stage::FixedPostUpdate` runs after each `Stage::FixedUpdate`, once everything has moved. A `match` on `Stage` needs an arm for it.

`Animation3d` still plays a clip as its file has it, for doors and windmills.

In `leptoskit_3d`, `Asset::parts` and `Asset::clip_pose` read a model's skeleton and clips, and `World::pose_model` holds a model in a pose you worked out.

`BlendSpace1D`, `BlendSpace2D`, `FabrikSolver`, `PoseTransform`, `SkeletonPose`, and `solve_two_bone_ik` are deprecated. Nothing in the engine could play what they worked out. Use `Character` to blend motion on a model.

#### Shapes of clothes are drawn from any distance

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A long wrapper has morph targets that open it where a knee comes forward, and the clips move them with the legs. A `Character` treated them like the shapes of a face: from three metres on they competed for twelve places, and far away none was drawn. The wrapper closed, and the legs came through.

Now a shape that moves the head less than everything else is drawn at the weight the clip gives it for as long as its model is, whatever `BodyNames::faintest_shape` says. It takes none of the twelve places. There is nothing to set.

`Asset::morph_reach(part)` says how far each morph target moves what hangs from a part, and how far it moves the rest.

#### A game can say that the picture cuts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

The engine finds most cuts by itself, when the camera jumps two metres or turns by 20° within a 60th of a second. It can't see a shorter one, or a place that changes around the camera, and then a dark room opened up slowly after the cut. Insert `CameraCut` into the world in the frame that makes one, and the first picture is right already:

```rust
use leptoskit_game::CameraCut;

world.insert(CameraCut);
```

A host that draws a `leptoskit_3d` scene itself has `World::cut` for the same.

#### A crowd of recorded faces no longer fills the frame

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A face recorded from an actor has a little of nearly every shape, and the GPU works each one out for every vertex of the face, whether it can be seen or not. A `Character` now leaves out what nobody can see:

- A shape that weighs less than 0.005 is not drawn. Change that for a model with `BodyNames::faintest_shape`.
- From about three metres away, a face shows its twelve strongest shapes. One too small to make out shows none, as before.

Shapes come and go softly, also in a game that is paused. `Character::face` still gives the weight a shape has, not the one it is drawn with.

#### Characters blink, and smile when you say so

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A `Character` now has a face, when its model has morph targets for one. Set a shape by its name, from any system, and it eases there:

```rust
character.set_face("mouthSmileLeft", 0.25, 0.5);
```

- It goes on top of what the clip does with the face. Clips that move morph targets now play them on a `Character`, and they fade from one motion to the next.
- People blink without any code when their model has the shapes `eyeBlinkLeft` and `eyeBlinkRight`: irregularly, no two together, and the same way every time for the same start. `Character::seed` fixes the moments, and `Character::set_blinking(false)` stops them.
- Eyes never open so wide that white shows above and below the iris at once, and never open wide with a round open mouth. `BodyNames::caps` holds these rules: add your own `ShapeCap`, or empty it for a cartoon.
- `Character::face` says where a shape is.
- Only shapes that change are sent to the scene, and nothing is for someone too far away for their face to be seen.

In `leptoskit_3d`, `Asset::morph_targets` and `Asset::clip_weights` read a model's morph targets, `World::shape_model` and `World::release_shapes` hold them, and `World::share_of_view` says how large something is in the picture.

#### Feet stay where they are put

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

The feet of a `Character` no longer slide, float, or sink. A foot that stands is held to the ground until it lifts, on level ground, slopes, and steps, and the leg, the heel, and the hips make up for it. On a captured walk that slid 49 mm at worst, it is 3.3 mm.

It needs to know when each foot is down. A tool finds that out once and stores it in the model:

```rust
let labels = body.find_contacts("Take 12")?;
std::fs::write("rider.glb", Asset::label_clip(&file, "Take 12", &labels)?)?;
```

- The ground is every solid `Collider`. `Character::stand_on` limits it to some layers, and `Character::hold_feet(false)` turns all of this off.
- Someone who is pushed or turned while they stand steps back under themselves.
- `Character::feet` says whether each foot is held and how far it slid, for tests and for a figure on the screen.
- Twist bones in the arms and legs share the roll of a wrist or a shoulder, so skin does not wring. `BodyNames::twists` names them.
- Clips without labels play as before.

In `leptoskit_3d`, `Asset::clip_labels` and `Asset::label_clip` read and write named stretches of a clip, and `Asset::part_points` gives the skin a bone carries.

#### Fingers close around what a hand holds

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A hand on something kept the fingers of its motion, so curled fingers went into a flat wall. Now they lie on it, and a `Touch` can say how:

```rust
// Flat, without a word.
dad.reach_for(Hand::Right, Touch::at(post).facing(Vec3::Z));
// On the heel of the hand and the fingertips.
dad.reach_for(Hand::Right, Touch::at(table).facing(Vec3::Y).relaxed());
// Around a handle that is 24 mm thick. The place is the middle of it.
dad.reach_for(Hand::Left, Touch::on(basket, "handle_l").grip(0.012));
```

Each finger bends until it touches, and no further than a finger goes. It is worked out from the skin of the model, so any hand will do. A child's shoulder is a bar too, with a radius of about 4.5 cm.

It uses the three bones of each finger, such as `index_01_l` to `index_03_l`, or their names in `BodyNames::arms`. A finger the model lacks is passed over.

A wrist now bends back by 75° instead of 60°, so a hand lies flat on lower things. The elbow still moves aside first to spare it.

#### Games run in real time, in a window and in the browser

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A game built with `GameApp` can now be played. `GameWindow` runs it in a desktop window on macOS, Windows, and Linux, and `GameCanvas` runs it in a page's `<canvas>` with WebGPU, or with WebGL2 where the browser has none. The picture goes straight to the screen, so the CPU no longer waits for each frame and copies it back.

```rust
GameWindow::new(app)
	.title("Lighthouse")
	.hud(|world| Text(score(world)).class("text-white"))
	.run()?;
```

Turn on the new `game-window` feature for the window, or `game` with `web` for the browser. The interface over the game is ordinary leptoskit components: the page's DOM on the web, and drawn over the picture in a window.

- The simulation runs at a fixed step, and what it moves is drawn smoothly between steps at any refresh rate.
- The game pauses while it is hidden, follows the size and pixel density of its window or canvas, and carries on after losing the GPU. Windows and Wayland do not say when a window is covered, so there it plays on.
- Entities stay in the 3D scene between frames, and only changes are sent. Characters can now move: before, a game had no way to play a model's clip, and its models stood still. Add `Animation3d(Play::new("walk"))` to an entity.
- `GameSender` sends a game messages, and work to do on its world, from a button, a listener, or another thread. Each game has its own messages, so a page can hold several. `post` still works, and with several games goes to the one that is calling it, or else to the one that started last.
- `RenderStats` in the world says what each frame cost on the CPU and the GPU, and what it drew.
- `Render3dSettings::resolution` draws the 3D picture with fewer pixels than the screen has, and can change while the game runs. If you build `Render3dSettings` without `..Render3dSettings::default()`, add the field.

`leptoskit_game::Error` has new variants for windows and GPUs, and is now `#[non_exhaustive]`. A `match` on it needs a `_` arm.

Three faults in 3D scenes are fixed. Chrome's WebGPU rejected the mesh shader, so a scene drew no models there. GPU frame times could be far too low on Apple GPUs. Multisampled targets no longer take memory of their own on GPUs that can keep them in tile memory.

`leptoskit_3d` also drops render targets whose size is no longer drawn, instead of keeping each one for 60 frames, and removes many nodes in one batch in time that grows with how many there are.

#### A game's frame costs what moves, not what is there

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A level can hold tens of thousands of still things. Before, a game worked out every one of them again in every frame: where it is, whether it changed, and how to draw it. Now it does so once, and after that a frame only finds out which of them the camera sees, and which of them cast a shadow in it. You don't have to change or mark anything.

- Moving parents still move their children, and what glides between two steps still glides. The picture is the same.
- When nothing has changed and the camera stands still, the last frame's draws are used again.
- 3D scenes with ink lines, relief print, or the soft shadow under each model are drawn as before. In those, how a model looks depends on how large it is in the view. Shadow maps are fine.

The interface over a window's game is built in every frame. Wrap what seldom changes in `Element::memo`, and it is left alone until a value it shows changes:

```rust
.hud(|world| {
	let coins = world.get::<Purse>().map_or(0, |purse| purse.coins);
	Element::memo(coins, || Text(format!("{coins} coins")).class("text-white"))
})
```

`NativeSurface::set_root_with` and `try_set_root_with` do the same for a host of your own: they take a function that builds the tree, and keep its memoized parts.

With several `DirectionalLight3d` in the world, the sun is now the one whose `Entity` compares lowest, as with cameras. Before, it could change when entities gained or lost components.

A host that skips memoized elements could lose the label of a repeated row when two siblings had the same key. The second is now built afresh, as `Element::key` says.

#### Walk on a model

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A `MeshCollider` makes the triangles of a model solid. People walk on it, their feet lie on it, and rays and spheres stop at it, so a muddy bank no longer has to be laid out in tilted boxes.

```rust
let ground = landing.pieces().filter(|piece| piece.node().starts_with("ground"));
let solid = TriangleMesh::new(ground)?;
world.spawn((Transform3d::default(), MeshCollider::new(Arc::new(solid))));
```

- **Choose what is solid** by node and by material with `Asset::pieces`.
- **Make it ahead of time.** `TriangleMesh::to_bytes` and `from_bytes` store it. Ground of 176,000 triangles takes 7 MB, and about a millisecond to read.
- **Know what was hit.** `PhysicsRaycastHit::triangle` says which triangle it was, and `hit.material(&world)` what it is made of, so mud can sound unlike wood. If you make a `PhysicsRaycastHit` yourself, it needs the new field.
- `ProceduralMaterial::named` gives a material a name, and `BoxTree` is the tree of boxes that casts and picking use, for triangles of your own.

A `RigidBody` still falls through a model. Put a `Collider` where things have to land.

#### Ground in 3D scenes blends, gets wet, and floods

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Ground can be made of up to three layers of earth, such as dry clay, damp clay, and silt. A mask over the whole place says where each one shows, where it's wet, and where water stands. Wet earth is darker and shines, puddles fill the hollows and footprints first, and nothing seems to repeat from afar. Describe it in `extras.ground` on a glTF material. The [3D guide](https://leptoskit.dev/docs/3d-scenes#ground) says how.

Anything can get wet:

```rust
scene.set_wetness(boat, Some("hull"), 0.8);
```

This adds `Op::SetWetness`, with wire tag 35. An app that sends it needs a host with this version.

Scenes that use neither draw exactly as before.

#### Hands reach for things and stay on them

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A captured motion doesn't know where your table or the other person is, so a hand that should rest on a shoulder floated beside it. Now a `Character` can be told where a hand goes. The arm bends to get it there, the palm lies flat, and it stays there while the thing moves:

```rust
dad.reach_for(Hand::Right, Touch::at(post).facing(Vec3::Z));
dad.reach_for(Hand::Left, Touch::on_bone(boy, "upperarm_r").facing(Vec3::Y).above(0.03));

// Your game moves the basket, and the hands follow in the same step.
dad.reach_for(Hand::Left, Touch::on(basket, "side_l"));

dad.let_go(Hand::Left);
```

It works on top of any motion. `dad.hand(Hand::Left)` says whether the hand is there. An arm that is too short gets help from the chest, and never stretches: `OutOfReach(metres)` says how much nearer the thing has to be. The fingers do what the motion does.

It needs the bones `upperarm_l`, `lowerarm_l`, and `hand_l`, and finds the palm with the first bone of each finger, such as `index_01_l`. Give other names in the new `BodyNames::arms`. If you list every field of `BodyNames` yourself, add this one, or end the list with `..BodyNames::default()`.

#### Haze can begin further away

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

`Sky::haze_start` is how far from the viewer the haze begins, in metres. The air is clear up to there, and thickens from there on as it did from the viewer before. A place with thick haze between its trees can now keep the colours of what stands close by.

```rust
let sky = Sky {
	haze_start: 40.0,
	visibility: 800.0,
	..Sky::default()
};
```

`visibility` counts from the start: here, 2% of the contrast is left 840 metres away. The default is 0, and draws the same picture as before.

#### Haze stays dark under a roof

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

In a scene with light probes, the haze now takes its light from them. Before, the air in a dark room or under a shelter glowed as if the whole sky were above it, and a hazy day washed out what stood in the shade.

There is nothing to set: every scene with a `Sky` that has haze and with `LightProbes3d` looks like this. The haze over open ground stays as it was, and so does every scene without probes. WebGL2 can't do it and keeps the haze as it was, too.

Keep `Sky::haze_light` low where trees or hills shade the air and the probes don't know them.

#### Look around with the mouse past the window's edge

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A game can hold the mouse pointer in its window and read how far the mouse moves, so a camera that follows it is never stopped by the window's edge. It works in `GameWindow` on macOS, Windows, and Linux, and in `GameCanvas` in a browser.

```rust
// When the player clicks:
world.get_or_insert_default::<Pointer>().capture();

// In a system, in any stage:
let turn = world.get::<Pointer>().unwrap().motion() * 0.002;
```

Escape and going to another window give the pointer back, and `Pointer::is_captured` says so. A browser wants a click before it lets a page hold the pointer, so `capture` waits for one. Games that do not ask for the pointer behave as before.

#### Text over a game has the size you give it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

The interface of a `GameWindow` drew all its text in one size, in plain strokes, eight points from the edge of its box. It now follows the size, line-height, and alignment classes, wraps to its box, and is sharp on displays of any density. A button's title is in the middle.

It is written in Skribble Noto, which has the letters of Western and Central Europe and of West African languages such as Efik, Ibibio, Igbo, and Yoruba. A game can bring a typeface of its own:

```rust
GameWindow::new(app).font(include_bytes!("../assets/Lettering.ttf"))?
```

Only builds with the `game-window` feature contain the typeface, which is 48 KB. A game in a browser has its interface in the page, and does not change.

#### Eyelids follow the eyes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Someone who looked down did so with wide open eyes, and seemed to stare. Now the lids of a `Character` go along with its eyes, when its model has bones for the eyes and the shapes `eyeLookDownLeft`, `eyeLookUpLeft`, and the same on the right. There is nothing to call. A blink shuts the eyes wherever they look, and `set_face` still goes on top.

Two things to know about your model:

- **The lids now decide these four shapes, not the clip.** A clip's own lids belong to where its eyes looked, and they may look elsewhere now.
- **Leave the shapes out of the eyeballs.** There they turn the eyes a second time.

The names of shapes may end in `_L` and `_R` as well as in `Left` and `Right`. A model that wrote them the short way did not blink until now, and nothing kept its eyes from opening too wide.

#### Ground in the sun lights the roof above it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Under a roof, only what came from the sky lit anything. Now the light that the ground, walls, and leaves send on is there too, in their colours: thatch over clay in the sun is warm from below, and a wall in the shade isn't as cold and dark.

It comes from the same light probes, `World::set_light_probes` or `LightProbes3d`. The files say more now, so **bake your places again**: a file from before gives `ProbesError::Version`. `ProbeSettings` has two new fields:

- `suns`: where the sun stands in your game. The light under a roof is then right for each of these places, and between them.
- `water`: how high a river or the sea stands. What lies below it sends no light back.

- It follows the sun and the weather. Move the sun, and the light under a roof follows within a second.
- People get it too, from wherever they stand.
- Probes cost 0.85 ms a frame with it at 2560×1440 on an M2 Max, instead of 0.5. Without probes, scenes draw as before.

- **Sunlight shines through leaves in 3D scenes.** A leaf with the sun behind it now glows, and so do paper and thin cloth. Give the material `KHR_materials_diffuse_transmission` in the glTF file, and light from the sun, lamps, and the sky comes through it in the colour you choose. It works with WebGPU and WebGL2, and materials without it cost what they did. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

#### Move, turn, and hide parts of a model in a game

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A chest and its lid can be one model, and so can a table and everything on it. `Parts3d`, beside an entity's `Mesh3d`, moves, turns, and hides the parts of such a model by the names they have in its file:

```rust
let chest = world.spawn((
	Transform3d::default(),
	Mesh3d::new(model),
	Parts3d::default().with("key", Part3d::HIDDEN),
));

let parts = world.get_component_mut::<Parts3d>(chest).unwrap();
parts.part("lid").rotation = Quat::from_rotation_x(-1.2);
```

- A move is in metres along the axes of the model as a whole, whichever way the part itself is turned in the file.
- What hangs from a part goes with it, and so do its shadows.
- Only what changed is sent to the scene. A model without `Parts3d` costs nothing.
- A name that the model does not have is an `Error::Part`, from `render_frame` and from a window alike.

In `leptoskit_3d`, `Op::SetPartOffset` and `Op::SetPartVisible` now always take a part that the model has. Before, an instance ignored them after 1024 different names.

#### Models in 3D scenes share the textures they have in common

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A picture that several models use is now decoded once and kept in memory once, on the GPU too. It used to be there once for each model. This helps most when a model has near and far versions, or when many props are cut from the same few materials. Nothing changes in how they look, and your files can stay as they are: it doesn't matter if the models refer to one file or each have a copy inside.

The memory is freed when the last model that uses the picture goes. `Gpu::uploaded_textures` says how many textures there are.

#### A character can carry something while it walks

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

To have someone walk with a bowl in front of them, you needed a second walk, a second stop, and a second turn with that arm in them. Now a clip of the arm alone lies over whatever plays:

```rust
boy.play("walk");
boy.set_layer("carry_right", 1.0, 0.3); // all of it, in 0.3 seconds
boy.set_layer("carry_right", 0.0, 0.3); // and gone again
```

A layer turns only the bones that its clip turns. It is always as far through as the motion under it, so an arm sways with the steps and is nearly still over someone who stands. It comes and goes without a jump, also while the motion under it changes.

Several can be on at once, such as an arm that carries and the fingers of the other hand around a stick. A hand that reaches for something, and fingers around what they hold, go before any layer. `boy.layer("carry_right")` says how much of it there is. Characters without layers cost what they did.

#### People take fewer triangles from further away

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A person of 80,000 triangles was drawn with all of them at any distance. Another model in `Mesh3d` would have started the animation over. Now a `Body` can have levels of detail, each with the share of the picture's height below which it is drawn:

```rust
let body = Body::new(&finest)?
	.with_level(&fine, 1.0)?
	.with_level(&coarse, 1.0 / 3.0)?
	.with_level(&coarsest, 0.1)?;
```

Everything that goes on goes on through a change: steps, blends, layers, looks, hands that reach, things that are held, faces, and the shapes of clothes. The character is worked out on the finest model all along, so the same steps give the same poses wherever the camera is. A level whose skeleton does not match is refused, with the name of the bone.

Twenty people 10 to 30 metres away took 7.6 ms of each frame at 1920×1080 on a Mac mini, and take 1.3 ms with four levels.

For models without a character, `leptoskit_3d::World` has `swap_model`, `prepare_model`, `model`, and `share_of_model`.

#### Characters look at things

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

`Character::look_at` has someone look at a point, at another entity, or into somebody's eyes. The eyes jump there first, the head follows, and the chest helps when it is far to the side. The eyes stay on the target while everything moves, jump about on it a little, and blink on the way to something far off.

```rust
dad.look_at(boy);
dad.look_at(Gaze::at_bone(boy, "hand_r").chest(0.0));
dad.look_freely();
```

It works on top of any motion. A look takes the place of the small glances that people who stand make by themselves.

#### People who stand still are no longer frozen

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A `Character` that stands now shifts its weight from one leg to the other, breathes, and looks about. You write nothing for it, and no two people do it together. Feet stay where they are, and all of it fades once someone walks.

```rust
character.set_idle_motion(0.0); // a guard at attention
```

- 1 is what people do unless you say otherwise, less is calmer, and 0 is none.
- `Character::seed` fixes the movements, together with the blinks.
- What a motion moves much itself is left to it. Someone who sits breathes and looks about, but does not shift their weight.
- `BodyNames::{spine, shoulders, neck, head, eyes}` name the bones it moves. A face without bones for its eyes uses the shapes `eyeLookInLeft`, `eyeLookUpLeft`, and so on.
- A leg that is bent to reach its foot now gets it there to a thousandth of a millimetre. It was up to half a millimetre off.

#### People's lips follow what they say

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A `Character` could smile, blink, and look at you, but a voice came from a still mouth. Now their lips, jaw, and brows go along with a recording:

```rust
// Once, where the line is loaded.
let line = Arc::new(Speech::new(&voice, &letters));

// In the step in which the sound starts.
character.say(&line);
```

`letters` says when each character of the text is said, as services that make voices from text give it with the sound. Lips meet for every _m_, _b_, and _p_, are round for _two_, and open further when someone speaks up. Without letters, the jaw follows how loud the voice is.

`say_from` keeps the lips with a sound that starts late or stops to load, `hush` interrupts someone, and `saying` tells where in the line they are. The model needs the mouth shapes that ARKit names, `jawOpen` first of all.

#### Give back the memory of pictures after upload

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Use `Asset::from_slice_with_reloadable_images` when a model's pictures live beside it and you can read them again. The model lets go of their bytes after upload and asks for them again if the GPU is replaced. Existing loaders keep their pictures as before.

`Renderer::texture_stats()` and the game's `TextureStats` resource report image bytes in ordinary memory and texture bytes on the GPU.

#### Creases in 3D scenes no longer glow

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Faces, cloth, and earth look less like plastic:

- Creases don't reflect sky that they can't see. Models with an occlusion map lose the pale lines around nostrils, lips, and folds.
- The sun and lamps no longer light the bumps of a normal map on the side that faces away from them, which left white specks along edges.
- `KHR_materials_specular`'s `specularFactor` now scales reflections at every angle, as glTF says it should. It used to have no effect at a glancing angle, so dry ground in low sun shone white. Point, spot, and area lights follow it too, as well as `specularColorFactor`, the index of refraction, and transmission. They used to ignore all four.

Materials without a normal map, an occlusion map, or one of these extensions draw exactly as before. If you compare pictures of your scenes in tests, expect the others to change once.

#### Skin lets light in, in 3D scenes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Skin no longer looks like painted clay. Light gets into it, spreads, and comes out again close by, red the furthest: pores look softer, the edge of shade is warm, and ears glow with the sun behind them. Wax and milk work the same way.

A glTF file asks for it with the draft extension `KHR_materials_scatter` in a `KHR_materials_volume`. It works with WebGPU and WebGL2, and materials without it cost what they did.

`ProceduralMaterial::subsurface` now takes a third number, how far the light spreads in metres, and no longer adds light that was never there. For skin, write `.subsurface(0.6, [1.0, 0.35, 0.2], 0.001)`.

#### A roof keeps the sky's light out

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Under a `Sky`, the floor of a hut was as bright as the yard, and the underside of its roof was blue. Light probes know how much of the sky each part of a place can see. Bake them once from its models, in a small program of your own:

```rust
let things = [Standing { asset: &village, place: Mat4::IDENTITY, moving: &doors }];
std::fs::write("village.probes", LightProbes::bake(&things, &settings))?;
```

Then give the file to the game:

```rust
let probes = LightProbes::from_bytes(include_bytes!("../village.probes"))?;
world.spawn((LightProbes3d(Arc::new(probes)),));
```

- One file serves every hour and all weather. The same models always give the same bytes.
- People and things that move are lit by the probes around them. Name what can move in `Standing::moving`, and it leaves no shade behind.
- It costs 0.5 ms a frame at 2560×1440 on an M2 Max, and works with WebGPU and with WebGL2. Without probes, scenes draw as before and pay nothing.
- Light that the ground throws back up is not counted yet, so it's darker in a house than it should be.

Without the game engine, call `World::set_light_probes`.

#### Textures in 3D scenes stay sharp, bright, and full from afar

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Every textured model looks a little different, and closer to what its artist made:

- Ground and walls seen at a low angle stay sharp instead of smearing.
- Fine patterns keep their brightness from afar. They used to get darker.
- Leaves, nets, hair, and other cut-out textures keep their fullness from afar, and have no dark edges.
- Glossy bumps don't sparkle or turn into mirrors when they are too small to see.
- Normal maps with two channels (BC5) work. They used to draw black. GPUs that can't read BC5 get them unpacked. Models without tangents make them from the texture coordinates that the normal map uses.
- Colours in KTX2 files are read as sRGB even if the file is labelled as linear, so they match the same picture in a PNG.

If you compare pictures of your scenes in tests, expect every textured one to change once.

A texture the GPU can't read, such as BC7 on a phone, used to draw as black or as noise. Now its material draws in its own colour, the log names the texture, and `FrameStats::unreadable_textures` counts it. Code that builds a `FrameStats` with every field needs the new one.

The engine uses the mips in a KTX2 file as they are. The [3D guide](https://leptoskit.dev/docs/3d-scenes#textures) says what the tool that writes them has to do.

#### Things stay in the hand that holds them

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

To put a mango in someone's hand, a game had to copy the place of a bone in every step, turn it the right way, and curl the fingers in the clip. Now a `Character` holds it:

```rust
let touch = Touch::at(mango).facing(Vec3::Y).grip(0.025);

// Once the hand is on it, or when a clip has brought the hand down.
dad.hold(Hand::Right, touch);

// Puts it down, or throws it.
dad.let_go(Hand::Right);
```

It is the same `Touch` as for `reach_for`. The thing is in the hand in every step and in the pictures between them, and the fingers stay closed around it while the arm does what the motion does. A hand that is told to reach for something else brings it there.

A thing with a `RigidBody` goes on as fast as the hand when it is let go. While it is held, nothing else moves it and nobody bumps into it. If somebody else takes it, the first hand opens. `dad.held(Hand::Right)` says what is in there.

`let_go` does for a hand that reaches what it did before.

#### Water in a game's world

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Insert a `Water` in a game's world and it is drawn with the 3D scene, in the window, in a browser, and in `GameRenderer3d::render_frame`, and moves on the game's clock. A game without water does no more work than before.

`Water::default` mirrors the scene's sky, and `Water::under` a picture of one, for a scene that has none. Neither needs a GPU, so a game can fill a creek before it has a window. `Renderer::render_to_rgba_with_water` draws water to pixels in memory, and `Renderer::can_draw_water` says whether the camera is where water can be drawn. Waves now carry on when the size of the picture changes.

Without HDR, water now has the exposure and the tone curve of the rest of the picture. It had neither before, so its brightness did not match what stood beside it.

- **Know when everything in a game's picture is there.** The first time a computer draws a kind of surface, it is drawn more simply for a moment, or comes in late. `RenderStats::waiting` now says how many parts of the picture that is true of. Keep your loading screen up until it is 0, and players see the whole place at once. Scenes outside a game have the same number in `FrameStats::waiting`, which also counts models that are still loading. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

### Fixes

#### Bumps in 3D scenes are the right way up

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Normal maps were read upside down on models whose files have no tangents, which is how Blender exports them unless you ask for tangents. Pores looked like pimples in light from above or below, and wrinkles bent the wrong way. Models with tangents were right, and don't change.

The same models turn their brushed grain (`KHR_materials_anisotropy`) the way glTF says, instead of the opposite way.

If you turned a normal map's green channel over to work around this, turn it back.

- **Walking and ray casts stay quick among many colliders.** `move_character`, `physics_raycast`, and `physics_sphere_cast` used to look at every collider in the world, and `move_character` copied them all for each person who walked. They now look only at what is near, with the same record of where colliders are that a character's feet use. In a town of five thousand colliders, moving a person takes under a microsecond instead of over four hundred. They find exactly what they found before, and you call them as before. A ray that goes on forever still looks at every collider, so give it the distance that matters. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Feet find the ground quickly in a world full of colliders.** A `Character` that holds its feet to the ground used to look at every collider in the world on every fixed step. The game now remembers where the colliders are and takes in only the ones that moved, changed, came, or went, so a town of five thousand costs about as much as a yard with fifty. Feet stand exactly where they did before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

#### 3D scenes draw in two thirds of the time

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Every surface was drawn with one shader that could do everything: clear coat, sheen, glass, skin, toon, and print. Code like that slows a GPU down even where it never runs. Now each surface gets the smallest shader that has what its material uses. On an Apple M2 Max at 2560×1440, an outdoor scene that took 11.4 ms draws in 7.8 ms, and no pixel changes by more than 1 of 255. There is nothing to set.

A frame also no longer waits when something new comes into a scene that is already on screen. Ground used to hold one frame for up to a second while its shader was compiled. That now happens in the background: a surface with a clear coat is drawn without it until its own shader is ready, and ground appears a moment late. In a browser, where there are no threads, such a frame still waits.

An app's first frame is ready sooner on a desktop. With WebGL2, a page is about 0.1 s slower to start.

#### Rays hit the seam between triangles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A ray aimed at the middle of a box could pass through the diagonal where two triangles meet. Both triangles now test their shared edge the same way.

Seated characters keep their legs exactly where the motion puts them while they breathe. Idle motion used to bend the legs again even when there was no weight to shift.

#### Eyes in shade no longer shine too much

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

3D scenes now read `specularTexture` in `KHR_materials_specular`: its alpha says how strongly each part of a surface reflects, times `specularFactor`. Eyes that carry the shade of brow and lid there no longer mirror sky that the lids hide.

It has to show the same picture as the material's occlusion or metallic-roughness texture, with the same texture coordinates. Another one is left out, as before, and the log now says so. Materials without it draw exactly as before.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_game` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_game` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Add GPU text engine with glyph atlas and GPU-native Rive

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1392](https://github.com/leptoskit/leptoskit/pull/1392)

- Added a pure-Rust TrueType/OpenType (`SFNT`) font parser (`leptoskit_canvas::font`) supporting `cmap` Format 4/12, `hmtx`, `kern` Format 0 kerning pairs, and simple + recursive composite `glyf` outlines, plus a proportional geometric vector fallback font.
- Added text shaping, kerning, word-boundary wrapping, and alignment (`leptoskit_canvas::text`), `Command::DrawText` / `Scene::draw_text` / `TextStyle` / `FontId`, additive `LK2D` binary wire tag `16`, a 4-row supersampled analytic glyph rasterizer, and a shelf-packed `1024×1024` `R8Unorm` GPU glyph atlas rendered in a single instanced GPU draw call (`vs_glyph`/`fs_glyph`) across Metal, Vulkan, DX12, and WebGL2.
- Upgraded `leptoskit_game` HUD text to render directly on the GPU via `Command::DrawText` and the shared `GpuHub` device, removing post-readback CPU bitmap stamping on the GPU path.
- Added GPU-native Rive vector playback (`leptoskit_rive` `gpu` and `gpu-renderer` features: `Player::render_scene` and `Player::render_to_gpu`) recording Rive commands directly into `leptoskit_canvas::Scene` with all 17 blend modes and zero-copy GPU rendering.

#### Unify 3D game renderer, parallel ECS, physics, audio & IK

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1402](https://github.com/leptoskit/leptoskit/pull/1402)

- Execute conflict-free ECS schedule waves concurrently across CPU cores via `rayon::scope` using zero-`unsafe` disjoint column extraction (`SystemConfig::{parallel_read, parallel_write_1, parallel_write_2}`, `EcsReadView`, `Schedule::waves_info`).
- Add full 3D TRS transforms and cycle-safe parent–child hierarchy propagation (`Transform3d`, `GlobalTransform`, `Parent`, `Children`, `set_parent`, `detach_parent`, `TransformHierarchyPlugin`).
- Add a pure-Rust 3D rigid-body physics engine (`RigidBody`, `Collider`, `PhysicsPlugin`, spatial-hash broadphase, SAT/sphere/capsule/plane narrowphase, sequential impulse solver with Coulomb friction, `physics_raycast`, `physics_sphere_cast`, and kinematic `CharacterController` with step-up & slope limits).
- Add a pure-Rust 3D spatial audio mixer (`AudioMixer`, `AudioClip`, `AudioListener`, `SpatialAudioSource`, `AudioPlugin` with inverse-distance rolloff, ITD/ILD pseudo-HRTF stereo panning, and Doppler pitch shift).
- Add 1D/2D animation blend spaces (`BlendSpace1D`, `BlendSpace2D`), additive pose layers (`SkeletonPose::apply_additive`), analytical 2-bone limb IK (`solve_two_bone_ik`), and iterative FABRIK multi-joint IK (`FabrikSolver`).
- Unify `leptoskit_game` with `leptoskit_3d` and `leptoskit_canvas` on one shared `GpuHub` device (`GameRenderer3d`, interactive `GameSession`), plus `Asset::textured_quad` and raycastable world-space VR/AR leptoskit UI panels (`WorldUiQuad`, `WorldUiStore`, `raycast_world_ui`).

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Add Archetype ECS, scheduler, events, and signals

_Owner:_ Ifiok Jr. · _Introduced in:_ [0102748](https://github.com/leptoskit/leptoskit/commit/0102748f262439d41a5c7012381d41a64fb35566) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

- Replace the linear entity list in `leptoskit_game` with a safe-Rust Archetype SoA ECS featuring generational `Entity` handles, cached O(1) archetype transition edges, inline 256-bit component signature masks, column-level change-detection skipping (`Changed<T>`, `Added<T>`, `Mut<T>`), bulk `spawn_batch`, SIMD-friendly chunk iteration, and native multi-core parallel chunk execution via `rayon`.
- Add `GameApp`, `GamePlugin`, `Schedule` with DAG ordering and conflict-free wave planning, fixed-timestep `Time` accumulation with render interpolation `alpha`, finite `State<S>` / `NextState<S>` transitions, deferred `Commands`, double-buffered `Events<E>`, and Godot-style unique names, groups, and synchronous signal observers while keeping full compatibility with `Game`, `Sim`, `World::cube`, and `leptoskit game run`.

### Fixes

- **Keep Android builds warning-free: omit the unused stderr fallback on Logcat, simplify pointer decisions, and account for Clippy's Android TLS false positive while retaining const initialization.** _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Release the game host with the SDK.** The optional `leptoskit_game` crate joins the SDK's coordinated release group, so published apps using the `game` feature can resolve its matching version. _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
