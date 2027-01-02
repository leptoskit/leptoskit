# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Breaking changes

#### Real-time 3D rendering, characters, water, and game hosts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

`leptoskit_3d` and `leptoskit_game` add real-time desktop (`GameWindow`) and browser (`GameCanvas`) hosts, animated characters with foot placement, facial morphs, speech, eye gaze, and hand IK, interactive water with wakes and buoyancy, physical sky, environment probes, local exposure, AgX tone mapping, contact shadows, reloadable assets, and GPU/CPU performance optimizations. `leptoskit_cli` updates its bundled game-host skill reference.

**Breaking Rust API changes (`leptoskit_3d`).** `ProceduralMaterial::subsurface` now takes a third `depth: f32` argument, and `Ktx2Format::from_vk_format` is no longer `const`. New variants were added to `gltf::LoadError`, `ktx2::Ktx2Format`, `protocol::Backdrop`, `protocol::Op`, and `protocol::ToneMapper`. Struct literals or exhaustive patterns on `Asset`, `CsmCascades`, `PostProcessConfig`, `ShadowConfig`, `FrameStats`, and `gltf::json` structs (`Animation`, `Image`, `Material`, `MaterialExtensions`, `MaterialSpecular`, `MaterialVolume`) should use `Default::default()` / `..`.

**Breaking Rust API changes (`leptoskit_game`).** Removed `hierarchy::propagate_transforms`, `sim::post`, and `sim::clear_posts` (use `GameApp::sender` / `RunningGame::sender` or `GameSender` instead). New variants/fields were added to `Error`, `ecs::schedule::Stage`, `physics::PhysicsRaycastHit`, and `render3d::Render3dSettings`.

#### Batch skinned crowds, compute bloom, keep inked scenes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #2017](https://github.com/leptoskit/leptoskit/pull/2017)

`Renderer` now retains static geometry across frames in inked and soft-shadow scenes as well as shadowed PBR scenes, merges static and posed draw lists linearly without re-culling or re-sorting static props when only animated characters move, and uploads only coalesced dirty instance and shadow-caster spans.

Skinned and morphed meshes now batch into single instanced draw calls across main, depth-first, shadow-cascade, outline, and TAA motion passes, reducing 50-character shadowed crowds from 51 main draws and 88 shadow draws to 2 main draws and 6 shadow draws. All vertex skinning shaders use skip-zero 3x4 affine row blending without 4x4 transposes, and `Renderer` wires live batched GPU compute skinning (`FrameSkinner`) for 8-bone meshes and cached still frames on compute-capable devices with automatic vertex-skinning fallback on WebGL2.

`HdrPostProcessor`, `OverTime`, `ModernLightingState`, and `ContactShade` cache steady-state GPU bind groups and execute Dual-Kawase bloom in a single compute pass instead of nine render passes, cutting steady-state frame allocations by 2.5x-3.3x and accelerating 2,000-object soft-shadow CPU prep by 11x on Apple M4 Metal.

### Features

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

#### Things in the shade stand on the ground

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A basket in the shade seemed to float, since the ground beneath it was as bright as the ground around it. Set `PostProcessConfig::contact_shadows` to `Some(ContactShadows::natural())`, and what is close to a surface keeps the sky's light from it: under feet, inside a hem, between folds of cloth.

```rust
settings.post_process.hdr = true;
settings.post_process.anti_aliasing = AntiAliasing::OverTime;
settings.post_process.contact_shadows = Some(ContactShadows::natural());
```

- **`ContactShadows::sky`** is how close something has to be, half a metre in `natural()`.
- **`ContactShadows::sun`** is how far each surface looks toward the sun, 20 cm in `natural()`. It finds the shadows of things that are too small for a shadow map, such as a wood shaving.
- It is off by default, and needs `AntiAliasing::OverTime`, a camera with perspective, and `Shading::Pbr`. It costs 0.6 to 0.8 ms a frame at 2560×1440 on an M4. A scene in which many leaves hide others takes less time than before.

`PostProcessConfig` has a new field, so code that writes it out in full needs `..PostProcessConfig::default()`. A native app needs a host built with this version before its interface sends `Op::SetPostProcess`.

- **Leave a wake behind a boat.** Call `Water::stroke` as a paddle leaves the water. Two eddies carry the bubbles away from the blade. Shallow ripples break up as they reach the bank, while longer waves travel on behind the boat. Water and floating props keep moving smoothly in long sessions. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

#### A game can say that the picture cuts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

The engine finds most cuts by itself, when the camera jumps two metres or turns by 20° within a 60th of a second. It can't see a shorter one, or a place that changes around the camera, and then a dark room opened up slowly after the cut. Insert `CameraCut` into the world in the frame that makes one, and the first picture is right already:

```rust
use leptoskit_game::CameraCut;

world.insert(CameraCut);
```

A host that draws a `leptoskit_3d` scene itself has `World::cut` for the same.

#### Release uploaded GLB textures and cache render graphs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

`Asset::from_file_with_reloadable_images` (and `Asset::from_file_with_reloadable_images_and_options`) drops both embedded GLB `bufferView` textures and external URI textures from CPU memory once uploaded to the GPU, seeking directly to the texture's byte range inside the `.glb` if another GPU ever uploads it. `Asset::reloadable` also releases embedded textures alongside meshes and reloads both in a single `load()` call on another device. On a shipped 78,926-triangle RPG character (`dad_L0.glb`), resident image RAM drops from 26.22 MB to 0 B, bringing total CPU heap to 18.16 MB (meshes hot for raycasts) or 11.27 MB (`Asset::reloadable`), down 9.7× from the original 109.32 MB while rendering bit-identical pixels.

`Renderer` now caches its compiled modern `RenderGraph` and transient pool mapping across frames with unchanged pass topology, and `HdrPostProcessor` stages all bloom and composite `PostParams` into a single pre-allocated uniform buffer instead of allocating ten GPU buffers per frame.

#### The picture adjusts to the dark, as eyes do

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

With one exposure for a whole game, a hut was black inside, or the beach outside it was white. Set `PostProcessConfig::adaptation` to `Some(Adaptation::natural())`, and the picture opens up under a roof within a second and a half, and closes again outside within half of one.

```rust
settings.post_process.adaptation = Some(Adaptation::natural());
```

- The exposure that you set stays where it starts from. While the middle of the picture is within `Adaptation::band`, no pixel changes, so an open view keeps its sky.
- `Adaptation::limits` are the most stops it closes and opens by, and `Adaptation::point` is a place that counts as much as the middle, such as the face of the person who is speaking.
- The sun, a lamp, and people who walk by hardly count. After a jump of the camera, the first picture is right already. `Renderer::cut` tells it of a jump that is too short to notice.
- It is off by default, works with WebGL2 too, and costs 0.09 ms a frame at 2560×1440 on an M4.

It takes the place of `PostProcessConfig::auto_exposure`, which still works and does nothing while `adaptation` is set. `PostProcessConfig` has a new field, so code that writes it out in full needs `..PostProcessConfig::default()`. A native app needs a host built with this version before its interface sends `Op::SetPostProcess`.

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

#### Ground takes its mask with it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

The mask of an `extras.ground` lay in the world, so a model with ground in it had to stay at the scene's origin. Turned or moved, it showed the wrong earth: silt on the path, and puddles on the bank. Now the mask lies on the model. Move, turn, or scale it, or show it in several places at once.

`LightProbes::bake` does the same, so the light that ground sends up has the colour that is seen there. Bake probes again if their ground isn't at the origin.

A model at the origin looks exactly as before. For one that isn't, `origin_xz` is now in the model's own space.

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

#### Hair can let the sun through by its alpha

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A pale beard or grey curls got near-black dots in the sun. Hair is cut out of cards at a low alpha, so every strand cast a full shadow on the ones behind it, even where it was mostly clear.

Now a material can say that its shadow is as thin as its alpha:

```json
{
	"name": "Beard",
	"alphaMode": "MASK",
	"alphaCutoff": 0.12,
	"extras": { "shadow_by_alpha": true }
}
```

In Blender this is a custom property of the material. In code it is `ProceduralMaterial::shadow_by_alpha()`. Where the alpha is 0.3, 0.7 of the sun gets through. The hair itself is drawn as before.

Materials that don't ask for it, such as leaves and nets, look exactly as they did. The shadow is made of fine dots that `AntiAliasing::OverTime` smooths away, so use the two together.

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

- **Add water to a 3D scene.** Draw a river or lake with a reflected scene and sky, depth-dependent colour and ripples from moving objects. Sample the current and long waves on the CPU to float a prop, and give the surface a hull outline to keep water out of it. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

#### Ground in the sun lights the roof above it

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Under a roof, only what came from the sky lit anything. Now the light that the ground, walls, and leaves send on is there too, in their colours: thatch over clay in the sun is warm from below, and a wall in the shade isn't as cold and dark.

It comes from the same light probes, `World::set_light_probes` or `LightProbes3d`. The files say more now, so **bake your places again**: a file from before gives `ProbesError::Version`. `ProbeSettings` has two new fields:

- `suns`: where the sun stands in your game. The light under a roof is then right for each of these places, and between them.
- `water`: how high a river or the sea stands. What lies below it sends no light back.

- It follows the sun and the weather. Move the sun, and the light under a roof follows within a second.
- People get it too, from wherever they stand.
- Probes cost 0.85 ms a frame with it at 2560×1440 on an M2 Max, instead of 0.5. Without probes, scenes draw as before.

#### Light follows the folds of clothes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A vertex turns with the bones it follows, and does not know that its neighbours go elsewhere. So a skirt that a knee lifts into a fold was lit as if it still hung flat.

`Asset::with_surface_normals` names the parts of a model whose light is to follow their surface, however bones and shapes move it:

```rust
let person = Asset::from_slice(&bytes)?.with_surface_normals(["Skirt", "Shawl"])?;
```

It works on every platform, with bump maps, and in every level of detail that asks for it. The shapes of such a part need no normals in the file. A name that is not in the file is an error, the new `LoadError::Part`.

Parts that are not named look as before and cost nothing. Adding up the shapes of a face takes a little less time than it did.

- **Sunlight shines through leaves in 3D scenes.** A leaf with the sun behind it now glows, and so do paper and thin cloth. Give the material `KHR_materials_diffuse_transmission` in the glTF file, and light from the sun, lamps, and the sky comes through it in the colour you choose. It works with WebGPU and WebGL2, and materials without it cost what they did. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

#### See into the shade without losing the sky

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A roof with the low sun behind it was either black, or the sky behind it white. Set `PostProcessConfig::local_exposure` to `Some(LocalExposure::natural())`, and shade is lifted while bright parts stay as they were, as a photographer does with a print. It goes by how bright the surroundings of each pixel are, so small contrasts stay and no edge gets a halo.

```rust
settings.post_process.hdr = true;
settings.post_process.local_exposure = Some(LocalExposure::natural());
```

- **`LocalExposure`** holds the settings, in stops: a `LiftCurve` of up to eight points, the most and the least that anything changes by, how much small contrasts grow, and how far surroundings reach.
- It is off by default, and needs `hdr` and `RenderTier::Modern`. It costs about 0.25 ms a frame at 2560×1440 on an M4.

`PostProcessConfig` has a new field, so code that writes it out in full needs `..PostProcessConfig::default()`. A native app needs a host built with this version before its interface sends `Op::SetPostProcess`.

#### Models take less memory

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A morph target moves a brow or a lip, but a model kept a number for every other vertex as well, and all of them were zero. Now only what moves is kept. A face with 52 shapes takes 5.3 MB and not 35.3, and looks the same to the last bit. Adding its shapes up takes half as long, too.

Models with few shapes or none take a quarter to almost half less, since what the ink line and the second four bones of a skin need is only kept where it says something new.

`Asset::reloadable` goes further. It takes a closure that loads the model, and lets go of the triangles once they are on the GPU. They are loaded again if a ray comes near, or another GPU asks. Use it for scenery that nobody picks.

#### Models in 3D scenes share the textures they have in common

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A picture that several models use is now decoded once and kept in memory once, on the GPU too. It used to be there once for each model. This helps most when a model has near and far versions, or when many props are cut from the same few materials. Nothing changes in how they look, and your files can stay as they are: it doesn't matter if the models refer to one file or each have a copy inside.

The memory is freed when the last model that uses the picture goes. `Gpu::uploaded_textures` says how many textures there are.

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

#### Give back the memory of pictures after upload

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Use `Asset::from_slice_with_reloadable_images` when a model's pictures live beside it and you can read them again. The model lets go of their bytes after upload and asks for them again if the GPU is replaced. Existing loaders keep their pictures as before.

`Renderer::texture_stats()` and the game's `TextureStats` resource report image bytes in ordinary memory and texture bytes on the GPU.

#### Sun shadows have smooth edges up close

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A shadow close to the camera had stairs along its edge, because the camera saw the single squares of the shadow map. Now the edge is drawn over three squares, and the map is turned so that level and upright edges no longer run along its rows. On ground half a metre from the camera, an edge that was 6.4 mm off a straight line is 3.5 mm off, and soft. This holds on water too, and a frame takes no longer to draw. Shadows of thin upright things, such as a post, are a little softer than before.

For close-ups there is `ShadowConfig::with_first_map_to`. It tells the finest shadow map how far to reach, in metres, so that all of its detail goes to a face and not to the ten metres behind it:

```rust
let shadows = shadows.with_first_map_to(1.6, camera.near);
```

#### Shadows are as soft as the sun is wide

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

With shadow maps on, a post's shadow is now sharp where the post meets the ground and soft at its far end, as it is outdoors. Small gaps between leaves throw round spots of light, 9 cm wide for each 10 m of height, and no longer their own shape. A tree 100 m away shades the ground without a hard edge.

- **`ShadowConfig::sun_width` replaces `pcss_light_size`.** It is how wide the sun looks, in degrees, and defaults to the real sun's 0.53. With 0, every edge is as soft as `pcf_radius` says, as before. A scene with a `Sky` uses its `sun_radius` instead. `pcf_radius` still sets how soft the shadows of spot lights are.
- **Shadows fade out** over the last tenth of `max_distance`. They used to end in a line.
- **Small things have shadows again.** Leaves and stones on the ground used to lose theirs.
- **Gathering what casts a shadow allocates nothing** once a scene runs.

Code that writes `ShadowConfig` out in full, or sets `pcss_light_size`, needs the new name. A shader of your own that calls `sun_visibility` needs no change.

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

#### Hair, nets, and leaves without flicker

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Beards, nets, and thatch are thinner than a pixel, so they broke up into dots that flickered whenever the camera moved. In a scene with water, every edge did. Set `PostProcessConfig::anti_aliasing` to `AntiAliasing::OverTime`, and each frame is mixed with the ones before it, which follow the camera and everything that moves: people, faces, props, and water. A picture that stands still ends up as smooth as with 64 samples in every pixel.

It is off by default, and needs `hdr` and `RenderTier::Modern`. Elsewhere, such as with WebGL2, a scene keeps its four samples.

- **`Renderer::cut`** starts over between two views that lie close together. A camera that jumps far does so by itself.
- **`Renderer::render_to_rgba`** draws the finished picture, so with this setting it draws 65 frames.
- **Cut-out textures have smooth edges with four samples as well.** Leaves, hair, and nets with `AlphaMode::Mask` used to be cut pixel by pixel. Scenes that have them look slightly different, unless something shows through their background.

`PostProcessConfig` has a new field, so code that writes it out in full needs `..PostProcessConfig::default()`. A native app needs a host built with this version before its interface sends `Op::SetPostProcess`.

#### Stills and still scenes draw less

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A picture from `render_to_rgba` is made of 65 frames, and each of them drew every shadow map, the bloom, and the tone curve again, though nothing in the scene moves and only the last one is seen. Now shadow maps are drawn once, and what only the eye needs comes at the end. A scene with four fine cascades and bloom takes less than half as long, and every pixel is the same as before.

The same goes for frames on a screen: a shadow map is drawn again only if something in it moved, or the light or the camera did. `FrameStats::shadow_maps` says how many a frame drew.

Scenes without shadows or bloom gain little, because the scene itself still has to be drawn 65 times.

`ComputeSkinner` can now deform several models in one command encoder. All of them used to get the numbers of the last one.

#### Everything around the camera casts a shadow

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

With shadow maps on (`Op::SetShadows`), a 3D scene is now shaded by what stands behind the camera and beside it, not only by what is in view. A post behind the player lays its shadow across the ground ahead, and shadows no longer appear and vanish as the camera turns. Models and skinned characters out of view cast the pose they are in.

- **Leaves and lace cast their holes.** A model whose material cuts it out (`MASK` alpha mode) used to cast its whole card.
- **Shadows start at the foot of what casts them,** and level ground no longer needs a bias to stay clean, at any height of the sun. `ShadowConfig::depth_bias` and `normal_bias` are now extra offsets in metres and both default to 0. Take out values you set to hide speckles.
- **Shadow edges hold still** while the camera moves. They used to crawl.
- **A model can leave its shadow out:** `Op::SetShadow` now also covers shadow maps.
- **`ShadowConfig::resolution` keeps the size you give,** rounded up to a multiple of 256. 1536 used to become 2048.
- **Shadows cost less.** On an Apple M4, a scene of 1.5 million triangles at 1920×1080 pays less than half of what it did. A scene that is lit by lamps and has no shadows no longer pays for them at all.

- **Turning shadows on holds no frame up.** Their shaders compile on another thread, and a scene that is on screen goes on as it was until they are done: about a second the first time an app runs, and a few frames after that. `World::needs_frame` stays true meanwhile. A scene's first frame, and `Renderer::render_to_rgba`, wait for them. In a browser they are made in the frame that first needs them.

`FrameStats` has `shadow_draws` and `shadow_triangles`, and `CsmCascades` has `texels` and `to_light`. Code that writes either struct out in full needs the new fields.

- **Reflect offscreen scenery in water.** Capture stationary parts of a scene once when the light changes. Water can now reflect those parts where its live reflection misses. An empty capture keeps the sky visible. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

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

#### Water in a game's world

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Insert a `Water` in a game's world and it is drawn with the 3D scene, in the window, in a browser, and in `GameRenderer3d::render_frame`, and moves on the game's clock. A game without water does no more work than before.

`Water::default` mirrors the scene's sky, and `Water::under` a picture of one, for a scene that has none. Neither needs a GPU, so a game can fill a creek before it has a window. `Renderer::render_to_rgba_with_water` draws water to pixels in memory, and `Renderer::can_draw_water` says whether the camera is where water can be drawn. Waves now carry on when the size of the picture changes.

Without HDR, water now has the exposure and the tone curve of the rest of the picture. It had neither before, so its brightness did not match what stood beside it.

- **Know when everything in a game's picture is there.** The first time a computer draws a kind of surface, it is drawn more simply for a moment, or comes in late. `RenderStats::waiting` now says how many parts of the picture that is true of. Keep your loading screen up until it is 0, and players see the whole place at once. Scenes outside a game have the same number in `FrameStats::waiting`, which also counts models that are still loading. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

### Fixes

#### A jaw mirrors the neck behind it, not the sky

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

With an outdoor sky, a thin pale line ran along the edge of a jaw in the shade. Skin mirrors most where you see it from the side, and there it showed the open sky, though the neck is in the way. With `PostProcessConfig::contact_shadows` set, everything shiny now mirrors the sky only where nothing close hides it: skin, wet stone beside a wall, metal things that touch each other.

Smooth things that nothing is close to keep all of their reflections. They lost up to a tenth before, so eyes, water, and metal get a little brighter.

There is nothing to turn on beyond contact shadows. They take 0.12 ms a frame longer at 2560×1440 on an M4, and 11 MB more of the GPU's memory. Without them, every picture stays as it was.

#### Bumps in 3D scenes are the right way up

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Normal maps were read upside down on models whose files have no tangents, which is how Blender exports them unless you ask for tangents. Pores looked like pimples in light from above or below, and wrinkles bent the wrong way. Models with tangents were right, and don't change.

The same models turn their brushed grain (`KHR_materials_anisotropy`) the way glTF says, instead of the opposite way.

If you turned a normal map's green channel over to work around this, turn it back.

- **Reflections in creases cost less.** Working out how much of a reflection a crease hides was slow. In a scene that fills the screen with detailed models at 2560×1440, an Apple M2 Max now draws a frame in 9.1 ms instead of 11.1 ms, and no pixel changes by more than 1 of 255. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Let boats and posts shade the water.** Water now reads the scene’s sun shadows. A low sun reflects more of its light before it reaches the silt. Wind softens distant reflections, posts disturb the surface, and small bubbles collect at the edges. Setting the first tide below world zero leaves the ground above the water dry. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Follow the canoe’s wake.** Paddle strokes no longer raise the water level as their swirls die away. The creek example tracks the canoe in a new `wake` view and shows a yellow leaf turning with the current. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **A face with every shape at work is quick to draw.** The GPU used to work out each morph target for each vertex of a face, and again for its shadow. A model with four or more of them at work is now added up once a frame instead, and the GPU draws it as if it had one. On an Apple M4, a recorded face of 57 shapes on a head of 4,600 vertices took more than 300 µs of GPU time. Now it takes 4 µs, and about 80 µs on the CPU. The pictures are the same. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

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

- **Light no holes in leaves.** With `PostProcessConfig::contact_shadows`, the holes in foliage and other cut-out materials are no longer lit and then thrown away, and water's planar reflections no longer light what others hide. A frame full of leaves takes 0.25 ms less on an M4 at 2560×1440, or 0.6 to 0.8 ms less with water. The picture stays the same. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

#### Light gets in under a body again

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

With contact shadows, the ground under an animal's belly could lose more than a third of the light that it should keep. The body and the ground behind it were taken for one thing, solid all the way back. Now light comes in from behind and from the sides, and the ground gets its share of the sky to within 0.10 of what ray tracing finds.

Three more things are closer to the truth:

- **Bare ground** keeps all of its light, however flat you see it. It used to lose up to 8%.
- **Corners, folds, and hands that hold something** get a little darker, since they were too bright.
- **Thin things before a wall**, such as twigs and bars, darken it less.

`ContactShadows` has the same settings as before, and costs the same.

- **The mesh shader is made of modules.** The shader that draws 3D models is now joined from separate WGSL modules for each way of drawing: plain, with shadow maps and many lights, and for both eyes of a headset at once. Before, the last two were made by replacing text in the first, so a small edit could break them without a word. Pictures look the same, and `forward_plus_shader_source` and `multiview_shader_source` still return the whole shader. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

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

#### The sun no longer shines through a face

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

With the sun behind a head, thin bright lines and specks showed on its shaded side: along the nose, in the nostrils, and at the corners of the mouth. They are gone. The same happened to anything round in front of something thick, wherever the sun just grazed it, and most of all in a coarse shadow map.

There is nothing to turn on, and flat things look as they did.

Braids and other thin things can still let specks of sun through when the shadow map is coarser than they are. For a close shot of a face, bring the first map to it:

```rust
// The face is 5 m from the camera, whose near plane is at 0.1 m.
let shadows = ShadowConfig::default().with_first_map_to(5.5, 0.1);
```

#### 3D scenes draw in two thirds of the time

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Every surface was drawn with one shader that could do everything: clear coat, sheen, glass, skin, toon, and print. Code like that slows a GPU down even where it never runs. Now each surface gets the smallest shader that has what its material uses. On an Apple M2 Max at 2560×1440, an outdoor scene that took 11.4 ms draws in 7.8 ms, and no pixel changes by more than 1 of 255. There is nothing to set.

A frame also no longer waits when something new comes into a scene that is already on screen. Ground used to hold one frame for up to a second while its shader was compiled. That now happens in the background: a surface with a clear coat is drawn without it until its own shader is ready, and ground appears a moment late. In a browser, where there are no threads, such a frame still waits.

An app's first frame is ready sooner on a desktop. With WebGL2, a page is about 0.1 s slower to start.

- **Leave a trail of bubbles behind a paddle.** A submerged blade fades with depth. The bright line against a hull softens with distance, and foam curls around a paddle in clusters of bubbles. Call `Water::drip` at the wet edge of a moving object to shed a drop that falls under gravity and makes a ring on landing. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Bake light probes from pictures that can be read again.** `LightProbes::bake` works with models from `Asset::from_slice_with_reloadable_images`. If the GPU has the only copy of a picture, its file is read again for the bake and let go afterwards. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

#### Rays hit the seam between triangles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

A ray aimed at the middle of a box could pass through the diagonal where two triangles meet. Both triangles now test their shared edge the same way.

Seated characters keep their legs exactly where the motion puts them while they breathe. Idle motion used to bend the legs again even when there was no weight to shift.

- **Draw no shadows for what a reflection can't show.** With water's planar reflection or a second eye, each shadow map drew everything that could fall on any part of it, far behind the camera too. It now draws only what can shade something that one of the views sees. In a scene with many trees beside water that halves the triangles in the shadow maps, and a frame takes 0.7 to 1 ms less on an M4 at 2560×1440. The picture stays the same. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

#### Eyes in shade no longer shine too much

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

3D scenes now read `specularTexture` in `KHR_materials_specular`: its alpha says how strongly each part of a surface reflects, times `specularFactor`. Eyes that carry the shade of brow and lid there no longer mirror sky that the lids hide.

It has to show the same picture as the material's occlusion or metallic-roughness texture, with the same texture coordinates. Another one is left out, as before, and the log now says so. Materials without it draw exactly as before.

- **Keep banks dark in water and let wet ground catch the sun.** A solid bank blocks the sky in rough water. Reflections of captured scenery follow changes in camera exposure. Use `ProceduralMaterial::tidal(true)` on a bank to let the falling tide leave a darker, smoother strip. Footprints can still hold pools. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Reflect the scene’s sky in water.** A creek now reflects the same clouds you see overhead. The scene’s skylight and haze reach the water, including on devices without compute shaders. Scenes without a sky keep using the panorama supplied to the water. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Darken submerged objects as they go deeper.** Light from a submerged post or blade now loses colour along its path through the water. Reflections of nearby objects stay visible when a ripple bends a ray past the edge of the picture. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Keep thin twigs dark while the camera moves.** With `AntiAliasing::OverTime`, dark twigs about a pixel wide in front of a bright sky turned pale and broke up while the camera moved, and came back when it stopped. They now keep about four fifths of what is dark of them at rest, where they lost half of it, and edges are smoother in motion everywhere. It costs about 0.13 ms a frame at 2560×1440 on an M4. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Show where water meets a hull.** Small ripples break up a boat's reflection as it stretches away from the hull. A narrow line of reflected sky follows the tide up posts and other steep surfaces. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Keep stirred mud close to the bed.** Footsteps lift a faint cloud of silt that fades through the water above it. Bubbles in a wake and against a hull now catch the sun on one side and soften into small dots with distance. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Keep reflected trees in view up to the edge of the picture.** Shallow water softens steps in reflections. Where a refracted ray leaves the picture, the bed shows through without stretching. A splash throws eight small translucent drops. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_3d` was updated to 0.5.2 as part of group `release`.**

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_3d` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Features

#### Add meshlet Hi-Z culling, TAA/GI, particles & world

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1403](https://github.com/leptoskit/leptoskit/pull/1403)

- Add global vertex/index mega-buffer sub-allocation (`MegaBufferAllocator`, `MegaBufferPool`) and capability-probed bindless material tables (`BindlessMaterialTable`).
- Add Nanite-style 64-vertex/124-triangle meshlet clustering with multi-level DAG LOD hierarchies (`MeshletMesh`) and GPU compute frustum, backface-cone, DAG-LOD, and Hi-Z depth pyramid occlusion culling emitting `DrawIndexedIndirectArgs` (`GpuMeshletCuller`, `cull_hiz.wgsl`).
- Add a 64-bit Visibility Buffer + motion-vector shader (`visbuffer.wgsl`), Halton subpixel jitter (`halton_jitter_ndc`), and GPU compute Temporal Anti-Aliasing (YCoCg variance clipping), Ground-Truth Ambient Occlusion (GTAO), and Hi-Z Screen-Space Reflections (`ScreenSpacePipelines`, `taa_ss.wgsl`).
- Add hybrid DDGI/SDFGI irradiance probe volumes (`IrradianceVolume`, `SdfScene`), physical Rayleigh/Mie atmosphere sky (`PhysicalSky`), froxel volumetric fog (`FroxelFogConfig`), and a GPU compute particle physics simulator (`GpuParticleSystem`, `particles.wgsl`).
- Add CDLOD heightfield terrain (`HeightfieldTerrain`), frustum-culled instanced foliage (`FoliageScatter`), polygon NavMesh A* pathfinding (`NavMesh`), RVO2 crowd steering (`CrowdSimulator`), and structured DevTools/MCP inspection (`Renderer::inspect_snapshot`).

#### glTF PBR extensions, KTX2, MikkTSpace, and compute skinning

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1400](https://github.com/leptoskit/leptoskit/pull/1400)

- Add glTF 2.0 extended PBR material loading and BRDF shading for `KHR_materials_clearcoat`, `KHR_materials_ior`, `KHR_materials_specular`, `KHR_materials_sheen`, `KHR_materials_anisotropy`, `KHR_materials_iridescence`, `KHR_materials_transmission`, `KHR_materials_volume`, and subsurface scattering (zero cost for standard metallic-roughness materials).
- Add a pure-Rust, security-bounded KTX2 v2.0 container parser and hardware-compressed GPU texture uploader (`Ktx2Image`, `Ktx2Format`, `KHR_texture_basisu` for BCn, ETC2, ASTC, and uncompressed mip chains).
- Add MikkTSpace-compatible orthogonalized vertex tangents (`Snorm8x4`), dual texture coordinates (`TEXCOORD_1`), 8-bone skinning (`JOINTS_1`/`WEIGHTS_1`), and a `RenderTier::Modern` GPU compute skinning & morph pre-pass (`ComputeSkinner`).
- Add procedural primitive mesh builders (`Asset::{sphere, box_mesh, plane, cylinder, capsule, torus, from_mesh_data}`), Sutherland-Hodgman surface decals (`ProjectedDecal`, `Asset::project_decal_onto`), and a composable WGSL `#import`/`#ifdef` hot-reload shader registry (`ShaderRegistry`).

#### 3D render graph, HDR bloom/AgX, CSM, and Clustered Forward+

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1399](https://github.com/leptoskit/leptoskit/pull/1399)

- Add a declarative `RenderGraph` with topological ordering, dead-pass culling, lifetime interval coloring for transient GPU texture aliasing (`TransientTexturePool`), and hardware `GpuTimestampProfiler` (`TIMESTAMP_QUERY`) support.
- Add an `Rgba16Float` HDR post-processing pipeline (`HdrPostProcessor`) with Dual-Kawase bloom (Karis firefly suppression + soft-knee threshold), 64-bin GPU log-luminance histogram auto-exposure, and filmic tonemapping (`ToneMapper::{PbrNeutral, AgX, AcesFitted, Reinhard}`).
- Add 4-cascade texel-snapped directional Cascaded Shadow Maps (`ShadowConfig`, Practical Split Scheme, 9-tap Vogel-disk PCF/PCSS with cascade blending) and a 16-tile local spotlight shadow atlas.
- Add 3D Clustered Forward+ GPU compute light culling (`16×9×24` frustum clusters, up to 1,024 dynamic `Point`, `Spot`, and `AreaRect` lights) wired cleanly into `RenderTier::Modern` while keeping `RenderTier::Compat` / WebGL2 on the zero-alloc single-pass path.
- Add pure-Rust Radiance `.hdr` (RLE + raw RGBE) and uncompressed OpenEXR v2 loaders (`HdrImage`), GPU compute GGX cubemap prefiltering (`IblBaker`, `BakedEnvironment`), and live spherical-harmonic `EnvironmentProbe` updates over additive `LK3D` protocol ops (`30..=33`).

#### Zero-alloc 3D frames, SAH-BVH raycast, and XR multiview

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1397](https://github.com/leptoskit/leptoskit/pull/1397)

- Eliminate per-frame heap allocations, `ModelState` cloning, and per-frame `globals`/`background` GPU bind-group and uniform buffer creation in `leptoskit_3d::Renderer`, and deduplicate material, morph, vertex, and index buffer bindings across draw calls.
- Add a compact 32-byte flat 8-bin SAH-BVH (`MeshBvh`) built once per primitive at glTF load time for fast local-space rigid raycasting, plus `World::raycast`.
- Add hardware single-pass stereo `TargetColor::Multiview` (using `wgpu::Features::MULTIVIEW` with automatic fallback to two-pass `Layers`), negotiate `max_multiview_view_count` in `leptoskit_gpu`, fix `openxr_vulkan` `MULTIVIEW` device enablement, and submit `XR_KHR_composition_layer_depth` stereo depth swapchains.
- Eliminate per-row depth conversion allocations in `leptoskit_xr::FrameTextures` and expose zero-copy external camera/depth `wgpu::TextureView` adoption hooks.

#### Unify 3D game renderer, parallel ECS, physics, audio & IK

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1402](https://github.com/leptoskit/leptoskit/pull/1402)

- Execute conflict-free ECS schedule waves concurrently across CPU cores via `rayon::scope` using zero-`unsafe` disjoint column extraction (`SystemConfig::{parallel_read, parallel_write_1, parallel_write_2}`, `EcsReadView`, `Schedule::waves_info`).
- Add full 3D TRS transforms and cycle-safe parent–child hierarchy propagation (`Transform3d`, `GlobalTransform`, `Parent`, `Children`, `set_parent`, `detach_parent`, `TransformHierarchyPlugin`).
- Add a pure-Rust 3D rigid-body physics engine (`RigidBody`, `Collider`, `PhysicsPlugin`, spatial-hash broadphase, SAT/sphere/capsule/plane narrowphase, sequential impulse solver with Coulomb friction, `physics_raycast`, `physics_sphere_cast`, and kinematic `CharacterController` with step-up & slope limits).
- Add a pure-Rust 3D spatial audio mixer (`AudioMixer`, `AudioClip`, `AudioListener`, `SpatialAudioSource`, `AudioPlugin` with inverse-distance rolloff, ITD/ILD pseudo-HRTF stereo panning, and Doppler pitch shift).
- Add 1D/2D animation blend spaces (`BlendSpace1D`, `BlendSpace2D`), additive pose layers (`SkeletonPose::apply_additive`), analytical 2-bone limb IK (`solve_two_bone_ik`), and iterative FABRIK multi-joint IK (`FabrikSolver`).
- Unify `leptoskit_game` with `leptoskit_3d` and `leptoskit_canvas` on one shared `GpuHub` device (`GameRenderer3d`, interactive `GameSession`), plus `Asset::textured_quad` and raycastable world-space VR/AR leptoskit UI panels (`WorldUiQuad`, `WorldUiStore`, `raycast_world_ui`).

#### Shared leptoskit_gpu substrate & 120 Hz ProMotion surfaces

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1381](https://github.com/leptoskit/leptoskit/pull/1381)

- Added `crates/leptoskit_gpu`: process-wide `GpuHub`/`GpuDevice` singleton, automatic `RenderTier::{Modern, Compat}` capability probing, opportunistic modern feature negotiation (compute, timestamps, HDR `Rgba16Float`, multiview, BC/ASTC/ETC2, indirect draw), runtime MSAA probing, unified surface configuration and frame acquisition, and device-lost generation tracking + automatic recovery.
- Rewired `leptoskit_3d` and `leptoskit_canvas` onto `leptoskit_gpu`, deleting duplicated platform `wgpu` feature tables, device initialization, and surface alpha-mode logic so 2D canvases and 3D scenes share one GPU device and queue per process.
- Upgraded `NativeScene3d.swift` to prefer 120 Hz ProMotion (`CAFrameRateRange(minimum: 30, maximum: 120, preferred: 120)`) with adaptive `presentsWithTransaction` during live resize for tear-free resizing without steady-state stalls.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

- **Textured models packed by gltfpack.** Scenes read `KHR_texture_transform`, so a textured model compressed by `gltfpack` draws its textures where they belong. gltfpack quantizes texture coordinates and records the scale and offset that undo it as a texture transform; scenes used to ignore it, and every texture was sampled from its corner. The transform is applied to a primitive's texture coordinates as the model loads. A material's textures share one transform, the first found starting from the base color texture, which is what gltfpack writes. _Owner:_ Ifiok Jr. · _Introduced in:_ [fa18362](https://github.com/leptoskit/leptoskit/commit/fa18362be9c37b7ccfb201dc4a1d103541c498ab) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Deliver primary-pointer drags, taps and cancellations from Android, iOS and macOS scene views through `Scene::next_pointer`.** Movement uses layout units and a bounded queue coalesces drags independently of model-loading events. _Owner:_ Ifiok Jr. · _Introduced in:_ [7237130](https://github.com/leptoskit/leptoskit/commit/723713098b125431f6e762cbf4b6f3ebe5506a23) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Additive light for glows, flashes, and sparks.** `Scene::set_blend(node, part, Blend::Additive)` (`Op::SetBlend`) makes a part of a model add its colour to what is drawn behind it, scaled by its opacity, instead of covering it. A muzzle flash, a spark, or a soft halo then reads as light over a camera picture, and black adds nothing, so a round glow needs no cut-out. `Blend::Normal` puts it back. Additive parts draw with the transparent parts. The op is new, so batches without it encode exactly as before. _Owner:_ Ifiok Jr. · _Introduced in:_ [284fd88](https://github.com/leptoskit/leptoskit/commit/284fd8831fbc6ae5e085c4270152e74863c2965c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **A hand-drawn style: banded light and ink lines.** `Scene::set_style` (`Op::SetStyle`) draws a scene like an inked drawing. `Shading::Toon` lights surfaces in 2 to 4 flat bands with antialiased edges, a coloured shade for the darkest band, flat ambient light, a hard highlight and a hard rim, and optional hatching fixed to the surface. `Ink` draws a line around every closed opaque model as an inverted hull in the same pass (alpha-masked cutouts, blended, faded, and additive parts skip the hull while keeping inner lines and hatching): its width is thousandths of the view's height, so it holds on every screen and in each eye, and it can thicken on the shadow side, wobble like a pen, and boil in steps on the scene's clock without asking for frames. Outline normals are welded at load, so hard edges stay closed, and the line follows skins, morph targets, and animation. `Scene::set_ink` (`Op::SetInk`) weighs, colours, or drops a part's line (weights below 1 taper the outline's 1-pixel floor smoothly to 0 so a line can fade out before fading the part), and a model can weigh its own per vertex in `COLOR_1`'s red channel. `Style::default()` is the physically based look, and scenes draw byte for byte as before without a style. The ops (`SetStyle` tag 23, `SetInk` tag 24) are additive `VERSION = 1` ops: batches without them encode identically and stay compatible with older v1 hosts, while batches containing them require a matching host/renderer version (older v1 hosts reject the batch as an unknown op). _Owner:_ Ifiok Jr. · _Introduced in:_ [596a217](https://github.com/leptoskit/leptoskit/commit/596a21736433d42e615466ece1de80ecf373b01f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Eased transforms and crossfades, and clips from a phase.** `Scene::ease_transform` (`Op::EaseTransform`) moves a node from wherever it is to a transform over a number of seconds along an `Easing` (`Linear`, `Smooth` for smoothstep, `In`, or `Out`), asking for frames until it arrives and landing on the exact transform sent; a `set_transform` or another ease takes over from where it has got to. `Play::fade_easing` eases a crossfade instead of blending at a steady rate, and `Play::phase` starts a clip part of the way through, so instances playing one clip need not move in step. Linear crossfades from the start of a clip stay the default. The ops (`EaseTransform` tag 25, eased/phased `Play` tag 26) are additive `VERSION = 1` ops: batches without them encode identically and stay compatible with older v1 hosts, while batches containing them require a matching host/renderer version (older v1 hosts reject the batch as an unknown op). _Owner:_ Ifiok Jr. · _Introduced in:_ [596a217](https://github.com/leptoskit/leptoskit/commit/596a21736433d42e615466ece1de80ecf373b01f) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Move a model's own parts from your app

_Owner:_ Ifiok Jr. · _Introduced in:_ [107f77a](https://github.com/leptoskit/leptoskit/commit/107f77af379ab2edaa493f6f6de56d4180cc84c4) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`Scene::set_part_offset(node, part, offset, seconds)` (`Op::SetPartOffset`) moves a named part of a model instance, a bone or any node, from where its rest pose or the playing clip puts it. The offset turns the part about its own origin and moves it along its own axes, and everything under the part follows, skinned meshes included, so an app can turn a creature's head towards the camera while its walk clip plays, swing a rigid leg, or open a hinged lid by exactly as much as its own state says.

The host moves the part there over `seconds`, in a straight line from where it is now, on its own display clock. An app that works out a pose on each tick of its own clock and sends it with the tick's length is drawn smoothly between ticks. `Transform::IDENTITY` puts the part back. The op is new, so batches without it encode exactly as before.

- **Relief-print shading, paper knockout, and camera lights.** `Shading::Print(Print)` and `Style::print()` add a three-band un-tonemapped relief-print shading mode to `Op::SetStyle`, paired with per-target `Op::SetPrint` (`Scene::set_print`) overrides (`Part` > `Material`, exact name over base name > `All`). Relief-print shading skips PBR textures (preserving their alpha for `AlphaMode::Mask` cutouts and `AlphaMode::Blend`) and tonemapping, draws symmetric `fwidth`-antialiased object-space hatching and cross-hatching that fade to their exact mean tone as pitch shrinks, adds turning-edge paper specular and backlit spot rim highlights, modulates key ink width with a smoothstep light-side curve, gives each part a deterministic IEEE CRC-32 wobble seed with per-figure 3-slot boil, and renders a single-pass stencil paper knockout (`Depth24PlusStencil8`) with per-figure stencil references so overlapping figures separate while models joined with `Op::Attach` have no interior seam and open single-sided sheets frame cleanly. Styles without a knockout stay on `Depth32Float` and draw byte-for-byte unchanged. `Light::camera_space` rotates the directional light per view, and `Asset::from_slice_with_options` (`LoadOptions::outline_smooth_rings` / glTF `extras.outlineSmoothRings`) optionally smooths welded outline normals across up to 8 vertex rings. _Owner:_ Ifiok Jr. · _Introduced in:_ [4653fcf](https://github.com/leptoskit/leptoskit/commit/4653fcfdc2d617e2201aa1cecf59b02367b60ea9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### 3D scenes over the live camera on iOS and Android

_Owner:_ Ifiok Jr. · _Introduced in:_ [c215d24](https://github.com/leptoskit/leptoskit/commit/c215d24d84051613fef7bf2171094a72208dabce) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A `Scene3d` whose backdrop is `Backdrop::Camera` now draws over the camera while an `xr` session runs on a phone. The generated iOS and Android apps hand the scene the session's newest frame: the camera picture behind the models, turned upright for the screen's rotation and cropped to fill the view, the session's own viewpoint in place of the scene's camera, and the room's measured depth hiding the parts of the scene behind real things. Start the session with `Features::CAMERA_IMAGE` (and `Features::DEPTH` for occlusion). Without a session the scene draws as before, transparent behind its models.

Android phones without ARCore, such as the Solana Seeker, now show the back camera in `Orientation` sessions too, through Camera2, with the rotation sensor turning the view and the camera's own field of view keeping the scene to the picture's scale. Such a session leaves the picture out, rather than failing, until the user allows the camera, unless it requires `CAMERA_IMAGE`.

On Android a `Scene3d` showing the camera moves below the window's own views, so the interface laid over it stays visible.

For hosts that draw scenes themselves, `leptoskit_3d::host::Hub::set_camera_feed` takes the picture a camera backdrop draws over, `View::set_rotation` the interface's rotation, and the bridge adds `lk_scene3d_view_set_rotation` and `lk_scene3d_view_shows_camera`. `leptoskit_xr`'s new `scene3d` feature makes the plugin's sessions that feed, and `leptoskit build` turns it on, with any other async plugin's `scene3d` feature, when the app shows 3D scenes. `leptoskit_xr::host::install_depth_estimator` (or `XrRuntime::set_depth_estimator`) takes a `DepthEstimator`, which turns small CPU copies of the camera picture (`CameraFrame`, with the camera's `Intrinsics`) into depth for phones that measure none.

#### Immersive sessions from Meta Quest panel apps

_Owner:_ Ifiok Jr. · _Introduced in:_ [e897f31](https://github.com/leptoskit/leptoskit/commit/e897f31c27dbc9cb0c39378f56f705e9ef8e83f8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A Quest app now draws its 3D scene into the headset. Start an `ImmersiveVr` or `ImmersiveAr` session and choose the scene with the new `Session::present(Some(scene_id))`: each eye sees the scene from the player's eye, over passthrough in `ImmersiveAr`. An app built with `[native.quest] immersive = false`, a 2D panel, opens an immersive activity over the panel for the session and comes back to the panel in Horizon Home when the session ends, while its code keeps running and receiving frames.

`leptoskit build --platform quest` declares that activity in every Quest app, marks a panel app's launcher with Horizon OS's 2D category and targets Horizon OS v69, and turns on `leptoskit_xr`'s new `quest` feature (or any async plugin's `quest` feature). For hosts that draw scenes themselves, `leptoskit_3d::host::Hub::draw_scene` draws a scene on another device, such as a headset's, and `Hub::forget_device` moves scenes off it again.

None of this has run on a headset yet.

### Fixes

- **Preserve scene transparency on iOS and macOS.** A scene with `Backdrop::Transparent` drew over solid black in a `CAMetalLayer`. wgpu lists only `Opaque` and `PostMultiplied` for one; the surface asked for premultiplied or inherited alpha, found neither, and wgpu fell back to opaque, which switches the layer's `isOpaque` on so the compositor drops the alpha the scene writes. Metal surfaces now take `PostMultiplied`, the mode wgpu draws as a non-opaque layer, so empty pixels and the room around a model show the page, the camera, or the views behind. Scenes with a colour or camera backdrop are unchanged: every pixel they write is opaque. Android's transparent `TextureView` and the browser's canvas already composite this way. _Owner:_ Ifiok Jr. · _Introduced in:_ [8382c91](https://github.com/leptoskit/leptoskit/commit/8382c91aa1546dfe2344f16206048e14f774ae5c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Leaving a scene cancels the frame it asked for.** A `Scene3d` canvas asks the browser for one display frame at a time, and asks for no more once the scene is idle. A view that unmounted while its frame was still pending released the closure that frame would call but left the frame scheduled, so the next display frame called a closure that no longer existed and the page threw. The attachment now cancels its pending frame before releasing the closure. Closing a view, navigating away, or replacing a scene no longer raises an exception, and a canvas still keeps at most one frame pending. _Owner:_ Ifiok Jr. · _Introduced in:_ [621580e](https://github.com/leptoskit/leptoskit/commit/621580ee13449b399edf3a93c1cfce05a64a49c2) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Transparent scenes show the page behind them in the browser.** A scene with `Backdrop::Transparent` drew over solid black in the browser. wgpu lists only `Opaque` as a WebGPU canvas's alpha mode, though every browser canvas also takes `premultiplied`, so the canvas was set up opaque. Browser canvases now composite premultiplied, as native surfaces already did. A 3D view over a photo, a camera picture, or another 3D view shows them through its empty pixels. WebGL2, where wgpu refuses anything but opaque, is unchanged. _Owner:_ Ifiok Jr. · _Introduced in:_ [33ad5e1](https://github.com/leptoskit/leptoskit/commit/33ad5e1171f97f4086bf6ec9290e75aef956cdc0) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
