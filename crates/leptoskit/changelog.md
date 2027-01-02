# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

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

#### Default Axum compression, smart static caching, and web SSR

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1898](https://github.com/leptoskit/leptoskit/pull/1898)

Turns on dynamic Brotli/Gzip compression and tuned HTTP/2 windows by default for Axum servers, upgrades static and SPA caching, shrinks SSR HTML/CSS/hydration payloads, adds LIS keyed DOM reconciliation, and re-exports `leptoskit::wire`:

- **`leptoskit_axum`**: Auto-mounts `compression_layer()` in `serve_listener_with` (skipping `1xx`/`204`/`304`, `Content-Digest`, and already-compressed responses), configures 2 MiB stream / 4 MiB connection / 64 KiB frame HTTP/2 windows, adds `is_content_hashed_asset` + `StaticCacheControl` (`immutable` for hashed assets, `must-revalidate` for unhashed assets), and upgrades `SpaFallback` to async cached `index.html` + `.br`/`.gz` serving with weak `ETag`, `304`, and `HEAD` body suppression.
- **`leptoskit_web`**: Embeds non-string JSON hydration payloads directly without double-encoding/`\"` escaping (with backward-compatible zero-dependency parsing in `dom.rs`), omits duplicate inline Tailwind CSS on SSR when `static_tailwind` is enabled, deduplicates multi-native stylesheets, trims CSS `f32` precision noise to 4 decimal places, caches release `theme_head` reads via `OnceLock`, uses `O(N log N)` LIS keyed list reconciliation, and batches overlay layout reads/writes with rAF-throttled scroll teardown.
- **`leptoskit` and `leptoskit_cli`**: Re-exports `leptoskit_wire` as `leptoskit::wire` (`wire` and `rpc` features), routes `leptoskit serve` proxies through `leptoskit_axum::serve_listener`, and applies `CARGO_PROFILE_RELEASE_PANIC=abort` and `CARGO_PROFILE_RELEASE_STRIP=symbols` (preserving build-override strip safety) on default release Wasm builds.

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

#### Desktop CodePush, native auto-updater, and Cloud updates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1908](https://github.com/leptoskit/leptoskit/pull/1908)

- **Desktop CodePush (macOS, Windows, Linux)**: Generated macOS, Linux, and Windows hosts now support over-the-air Wasm updates, including seamless **in-app hot refresh** without restarting (`WasmHost::replace_guest` / `App::replace_guest` / `launch_staged_in_app`), background staging, startup crash rollback, and automatic old-bundle cleanup.
- **Native Desktop Auto-Updater (`leptoskit_plugin_updater`)**: Full Electron `autoUpdater`-class updates for macOS, Windows, and Linux supporting **LeptosKit Cloud** feeds (`/_leptoskit/updates/{org}/{project}/{env}`) and **self-hosted** update servers (`updater_router` / `lk updater serve`) or static CDNs. Supports user prompts (`Prompt`), **forced / mandatory background download, atomic binary/bundle swap, and runtime restart** (`ForceBackground` / `mandatory: true`), and `InstallOnQuit`. Enforces cryptographic Ed25519 + OS-native signatures by default on **macOS and Windows**, while keeping signatures **optional/configurable on Linux**. Includes automatic post-boot cleanup of old versions and caches (`RetentionPolicy` & `VersionStore::cleanup`).
- **LeptosKit Cloud & CLI**: Built-in CodePush (`/_leptoskit/codepush/...`) and native desktop auto-updater (`/_leptoskit/updates/...`) endpoints with O(1)-RAM streaming delivery, signed release enforcement, staged rollout controls, and automatic retention sweeping. New `lk updater` subcommands (`keygen`, `release`, `publish`, `serve`, `check`, `prune`, `rollout`, `retention`), plus `lk codepush publish --cloud`, `lk codepush release --binary-deltas`, and `lk codepush prune`.
- **Configuration & Schemas**: Added `[updater]` (and per-target `[targets.<name>.updater]`) plus desktop `[codepush]` `activation` (`in-app`, `next-launch`, `force-restart`) and `retain_previous_versions`, and regenerated the published JSON Schemas.
- **OTA Performance**: Gear rolling-hash delta generation with flat chained tables and L1 bucket bitset, compact `LKD2` binary delta wire format (`.lkdelta`), 64 KiB constant-memory streaming patching, header-only container reads, O(1) `ReleaseStore` lookups, SHA-256-keyed `VerifiedCache`, and shared `wasmi::Engine` pooling for fast in-app Wasm hot reload.

#### Sign-in emails in your app's look

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1822](https://github.com/leptoskit/leptoskit/pull/1822)

`.email_brand(brand)` on the `AuthBuilder` puts your name, colors, logo and footer on every email that sign-in sends. Without it they have the same layout in black and white. An app with its own `email_renderer` keeps the emails it writes.

The sign-in code is no longer in the subject or in the line an inbox shows after it, because a locked phone shows both. If your tests read the code from the end of the subject, use the new `mail.code()`, which finds it wherever it is. A custom `EmailRenderer` gets the new look for the emails it leaves to their defaults: `confirm_email_code`, `new_device_code`, `domain_code`, `organization_invitation` and `setup_link`. The first three no longer have their code in the subject.

LeptosKit Cloud's notice of a new sign-in now sets its advice apart, as its other notices do.

#### Describe your brand once and get finished emails

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1820](https://github.com/leptoskit/leptoskit/pull/1820)

`Brand::new("Harbor", Color::hex(0x1f5f8b))` is enough for an email that looks like your app: light and dark colors, text that is readable on any button color, a line round a button too pale to show on the card, a header with your name or logo, and a footer. `brand.email("Your export is ready")` lays out your own content in it, with parts such as `brand.heading`, `brand.button` and `brand.details`.

What people typed is escaped and stays on one line, and a web address in it isn't made into a link. Email addresses are left whole for people to copy, so a mail app may still link those, or a phone number. `WebUrl` takes only `http` and `https`. `Message::problems` says when Gmail would cut an email short.

`ThemedImg` shows one picture on a light page and another on a dark one.

- **See every email in your brand on one page.** `leptoskit::email::gallery(&brand)` returns a web page with every template in your brand, light and dark, and with pictures off. The new guide, "Send emails that look like your app", starts from an app without any. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1823](https://github.com/leptoskit/leptoskit/pull/1823)
- **Emails every app sends, ready to use.** `leptoskit::email::templates` has a one-time code, a link to sign in or confirm an address, a welcome, an invitation, a security notice, a reminder, and a receipt or invoice with its lines. Fill in a small struct, call `.render(&brand)`, and send the subject, HTML and plain text it returns. `.words(&brand)` has the English words, to replace any of them or translate them all. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1821](https://github.com/leptoskit/leptoskit/pull/1821)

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

#### Guard app-wide recovery across mobile scenes

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1519](https://github.com/leptoskit/leptoskit/pull/1519)

On iOS and Android, call `leptoskit::guest::rollout::capture_recovery` before saving or reconciling all scenes. Pass the captured receipt to `saved_or_recovered_with` only after the save is durable. A new grant invalidates the receipt even if the operation finishes during the save. Capture again and reconcile the newer work before acknowledging it.

An older host cannot acknowledge a guarded save. An explicitly disabled host returns `RecoveryCapture::Disabled`. Keep `saved_or_recovered` for single-owner flows that exclude new grants through acknowledgement.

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

- **Know when everything in a game's picture is there.** The first time a computer draws a kind of surface, it is drawn more simply for a moment, or comes in late. `RenderStats::waiting` now says how many parts of the picture that is true of. Keep your loading screen up until it is 0, and players see the whole place at once. Scenes outside a game have the same number in `FrameStats::waiting`, which also counts models that are still loading. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

### Fixes

#### Bumps in 3D scenes are the right way up

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Normal maps were read upside down on models whose files have no tangents, which is how Blender exports them unless you ask for tangents. Pores looked like pimples in light from above or below, and wrinkles bent the wrong way. Models with tangents were right, and don't change.

The same models turn their brushed grain (`KHR_materials_anisotropy`) the way glTF says, instead of the opposite way.

If you turned a normal map's green channel over to work around this, turn it back.

- **Walking and ray casts stay quick among many colliders.** `move_character`, `physics_raycast`, and `physics_sphere_cast` used to look at every collider in the world, and `move_character` copied them all for each person who walked. They now look only at what is near, with the same record of where colliders are that a character's feet use. In a town of five thousand colliders, moving a person takes under a microsecond instead of over four hundred. They find exactly what they found before, and you call them as before. A ray that goes on forever still looks at every collider, so give it the distance that matters. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Reflections in creases cost less.** Working out how much of a reflection a crease hides was slow. In a scene that fills the screen with detailed models at 2560×1440, an Apple M2 Max now draws a frame in 9.1 ms instead of 11.1 ms, and no pixel changes by more than 1 of 255. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **A face with every shape at work is quick to draw.** The GPU used to work out each morph target for each vertex of a face, and again for its shadow. A model with four or more of them at work is now added up once a frame instead, and the GPU draws it as if it had one. On an Apple M4, a recorded face of 57 shapes on a head of 4,600 vertices took more than 300 µs of GPU time. Now it takes 4 µs, and about 80 µs on the CPU. The pictures are the same. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)
- **Feet find the ground quickly in a world full of colliders.** A `Character` that holds its feet to the ground used to look at every collider in the world on every fixed step. The game now remembers where the colliders are and takes in only the ones that moved, changed, came, or went, so a town of five thousand costs about as much as a yard with fifty. Feet stand exactly where they did before. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

#### 3D scenes draw in two thirds of the time

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

Every surface was drawn with one shader that could do everything: clear coat, sheen, glass, skin, toon, and print. Code like that slows a GPU down even where it never runs. Now each surface gets the smallest shader that has what its material uses. On an Apple M2 Max at 2560×1440, an outdoor scene that took 11.4 ms draws in 7.8 ms, and no pixel changes by more than 1 of 255. There is nothing to set.

A frame also no longer waits when something new comes into a scene that is already on screen. Ground used to hold one frame for up to a second while its shader was compiled. That now happens in the background: a surface with a clear coat is drawn without it until its own shader is ready, and ground appears a moment late. In a browser, where there are no threads, such a frame still waits.

An app's first frame is ready sooner on a desktop. With WebGL2, a page is about 0.1 s slower to start.

#### Eyes in shade no longer shine too much

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1804](https://github.com/leptoskit/leptoskit/pull/1804)

3D scenes now read `specularTexture` in `KHR_materials_specular`: its alpha says how strongly each part of a surface reflects, times `specularFactor`. Eyes that carry the shade of brow and lid there no longer mirror sky that the lids hide.

It has to show the same picture as the material's occlusion or metallic-roughness texture, with the same texture coordinates. Another one is left out, as before, and the log now says so. Materials without it draw exactly as before.

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

#### Add DirectHost direct-native runtime and iOS AOT support

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1486](https://github.com/leptoskit/leptoskit/pull/1486)

- Add `leptoskit_native::DirectHost` (re-exported from `leptoskit::native` and `leptoskit::prelude`) to render portable Rust views directly onto `NativeSurface` without linking `wasmi`, `wasmtime`, or the Wasm wire ABI. Supports reactive signals, bindings, `For`/`Show` regions, `remember` screen state, `direct::viewport()`/`direct::unchanged()`, and `Element::memo` subtree skipping.
- Skip Wasm guest compilation and `app.wasm`/`app.cwasm` bundling in `leptoskit native build` for Linux, Windows, and TUI desktop runners that mount through `DirectHost`.
- Export `leptoskit::wasm` when `leptoskit/compiled-only` is enabled, and configure Wasmtime explicit bounds checks (`signals_based_traps(false)`, zero guard reservation) for `aarch64-apple-ios` and `aarch64-apple-ios-sim` via `leptoskit_wasm::precompile_ios`.
- Add the `screen-direct.*` native benchmark suite to `leptoskit_bench` to compare direct-native execution alongside `wasmi` and `wasmtime` across all native targets (including iOS).

#### Lay out right-to-left languages from the root

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1564](https://github.com/leptoskit/leptoskit/pull/1564)

Set the direction once, on the outermost element, and everything inside follows: `View().direction(l10n.locale().direction())`. Before, an Arabic or Hebrew screen had to set `Direction::Rtl` on every element. `Locale::direction` says which way a language runs.

Tailwind's logical utilities work on every platform: `ms-*`, `me-*`, `ps-*`, `pe-*`, `start-*`, `end-*`, `border-s`, `border-e`, and `rounded-s`, `-e`, `-ss`, `-se`, `-es`, `-ee`. The `ltr:` and `rtl:` variants apply a class in one direction only.

On the web, an element that sets its direction gets the HTML `dir` attribute instead of the CSS `direction` property.

`Direction` is in the prelude, and has a third value, `Inherit`, and it is the default. A `match` over it needs one more arm; `Direction::is_rtl` is usually shorter.

#### Say which language a screen is in

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1634](https://github.com/leptoskit/leptoskit/pull/1634)

`Element::language` names the language of an element and everything inside it, so a screen reader speaks Arabic with an Arabic voice instead of an English one. Set it on the outermost element, beside the direction:

```rust
View().language(l10n.locale()).direction(l10n.locale().direction())
```

On the web it is HTML's `lang` attribute, and the outermost element's is also the `lang` of a server-rendered page. VoiceOver and TalkBack get it in generated iOS and Android apps. Words in another language can name their own.

- **Check mobile rollout decisions from a Wasm guest.** On iOS and Android, `leptoskit::guest::rollout` lets an app check for a signed deadline, protect an operation before it starts and acknowledge recovery after saving. An explicit disabled reply keeps the app's existing flow. A missing or failed host cannot grant new sensitive work. Cancelling a wait or closing the guest never clears the hold on updates. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1515](https://github.com/leptoskit/leptoskit/pull/1515)
- **Start a native app in the user's language.** `leptoskit_l10n::native_locales()` asks the device for the user's languages in a native app, as `browser_locales()` does in the browser, and `L10n::set_preferred_locales` switches to the best one. It needs the `localization` runtime plugin and the crate's `native` feature, which `leptoskit`'s `guest` feature turns on. A message can no longer be named `setPreferredLocales`. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1573](https://github.com/leptoskit/leptoskit/pull/1573)

#### Build-time static Tailwind CSS and slimmer Wasm bundles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1485](https://github.com/leptoskit/leptoskit/pull/1485)

- Extract static Tailwind utilities at build time into `pkg/leptoskit-tailwind.css` for release web and browser extension builds, stripping the runtime Tailwind parser, palette tables, and CSS emitter from the `.wasm` binary while automatically falling back when dynamic class parsing (`try_class`, `Tailwind::parse`, `leptoskit_agent_ui`, `leptoskit_auth_ui`) is used.
- Target-gate `leptoskit_yoga`'s layout solver, `leptoskit_native`'s `NativeSurface` / gesture arena, and `leptoskit`'s `config` / `plugin` crates off `wasm32` targets, and parse SSR hydration payloads without pulling `serde_json` into browser clients.
- Gate `--emit-relocs` on actual `#[lazy]` / `wasm_split` usage, make `schemars` optional behind `server` in scaffolded `shared` crates, and count `pkg/*.css` honestly in `BundleReport` and `size_bench.ts`.

### Fixes

- **Move `leptoskit_skribble` to the skribble repository.** `leptoskit_skribble` is now maintained and published from the [skribble repository](https://github.com/openbudgetfun/skribble) at `rust/leptoskit`. Version 0.5.1 stays on crates.io, and later versions are published from there. Existing apps need no action. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1508](https://github.com/leptoskit/leptoskit/pull/1508)

#### Slim native host features, linker flags, and size profiles

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1480](https://github.com/leptoskit/leptoskit/pull/1480)

- Generate native host manifests with `leptoskit_bridge_ffi`'s slim `app-core` feature and enable `updates`, `codepush-http`, `dev-reload`, `detailed-errors`, and `rive` only when the app or build mode requires them.
- Gate desktop runner `dev-reload` and `rive` hooks behind optional features and drop unused `codepush-http` from TUI runners; apply `bundle.optimize` release profiles to Linux, Windows, and TUI desktop runners too.
- Disable default `wat` and `detailed-errors` features on `leptoskit_wasm` in the `leptoskit` facade crate.
- Gate the full Rust widget backends in `leptoskit_appkit` and `leptoskit_uikit` behind a default `backend` feature so `leptoskit_bridge_ffi` only compiles `AppKitTextMeasurer` and `UIKitTextMeasurer` for generated macOS and iOS apps.
- Add `strip = "symbols"` and `opt-level = 3` overrides for hot runtime crates (`wasmi`, `wasmi_core`, `wasmi_ir`, `leptoskit_yoga`, `leptoskit_native`) in `HOST_SMALLEST_PROFILE`.
- Add `-fvisibility=hidden -fvisibility-inlines-hidden -Wl,--exclude-libs,ALL -Wl,--icf=safe` to Android CMake builds and Swift `-Osize` + whole-module optimization + Clang `-Os` to Apple Release builds.

#### Optional wasmi host feature, cached wasm-opt, fast imports

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1482](https://github.com/leptoskit/leptoskit/pull/1482)

- Make `wasmi` optional behind the default `interpreted` feature on `leptoskit_wasm` and add `compiled-only` features on `leptoskit` and `leptoskit_bridge_ffi` so precompiled Wasmtime AOT hosts without OTA Wasm fallback can omit `wasmi` (~647 KB / 30% smaller stripped host shared library).
- Cut `leptoskit_wasm` `node_insert` hot-path map lookups from 11 to 4, avoid allocating in `budget::commit_bytes` when no node sets `id` or `aria`, and cache the host `wasmtime::Engine` in a `OnceLock` across precompiled guest loads.
- Add content-addressed caching (`optimize_guest_cached`) for native guest `wasm-opt` runs under `<target_dir>/leptoskit/cache/guest-opt/`.

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Features

#### Cut Wasm bundle size and runtime overhead across crates

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1466](https://github.com/leptoskit/leptoskit/pull/1466)

Reduces Wasm binary size and runtime overhead across the LeptosKit stack:

- Removes `url` (`idna` / ICU tables) from `leptoskit_router` and `leptoskit_plugin_http` on `wasm32`, and removes `parking_lot` from `leptoskit_reactive` and `leptoskit_web` on `wasm32`.
- Gates `#[track_caller]`, `flight_recorder`, and arena tombstones in `leptoskit_reactive` behind the opt-in `diagnostics` feature, switches `SourceSite::file` to `Cow<'static, str>`, and avoids `Vec` allocations on `Store` field hits.
- Fixes `leptoskit_web` hydration SSR style duplication, latches `lift_splash_after_render`, gates `MemoryDom` out of `wasm32`, fixes `props_changed` / `bindings.text` / allocation-free hydration child walking, and outlines `Pattern::href` and high-fanout `Element` builders.
- Adds a release guest `Tailwind::from_guest_raw` fast path, drops workspace-wide `serde_json/float_roundtrip`, caches `leptoskit_skribble` rough drawings, inlines simple `leptoskit_l10n` plural rules, gates `leptoskit_agent_ui` prompt docs behind `reference`, and tightens `leptoskit_cli` release/guest profiles and `.ttf`/`.otf` precompression.

### Fixes

- **Fix Huddle history pagination and unread counts.** The Huddle example no longer skips messages when identical timestamps span a page boundary. It also preserves unread counts when you send messages in quick succession. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1467](https://github.com/leptoskit/leptoskit/pull/1467)

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Breaking changes

#### Drop external Leptos stack in favor of owned runtime

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1220](https://github.com/leptoskit/leptoskit/pull/1220)

Completes the migration of the entire `leptoskit` workspace, CLI templates, examples, and docs off the external upstream Leptos stack (`leptos`, `leptos_axum`, `leptos_meta`, `leptos_router`, `tachys`, `reactive_graph`, `reactive_stores`, `hydration_context`, `any_spawner`, `typed-builder`, `server_fn`):

- **Owned Web & Reactive Core (`leptoskit_web`, `leptoskit_reactive`, `leptoskit`):** Removes the `leptos` feature and `leptos`/`leptos_axum`/`leptos_meta`/`leptos_router` re-exports from `leptoskit`, wiring `web`, `csr`, `hydrate`, `islands`, `ssr`, and `server` directly to `leptoskit_web` and `leptoskit_axum`. Removes the legacy `leptos-bridge` compatibility layer from `leptoskit_reactive` and moves web rendering out of `leptoskit_native` into `leptoskit_web`.
- **Owned Server Functions & Data (`leptoskit_rpc`, `leptoskit_rpc_macros`, `leptoskit_query`, `leptoskit_router`, `leptoskit_auth`, `leptoskit_idp`):** Provides owned `#[server]`, `ServerFn`, `ServerFnError`, HTTP codecs, `ArcAsyncDerived`, `Action`, and `SuspenseContext` with zero dependency on external `leptos` or `any_spawner`.
- **Owned HTML Tooling & UI (`leptoskit_docs`, `leptoskit_db`, `leptoskit_admin*`, `leptoskit_deploy_console`, `leptoskit_cli`):** Ports the docs generator, database studio, admin console, deploy console, project scaffolds (`leptoskit new` / `generate auth`), examples, and benchmarks onto `leptoskit_web` and `leptoskit_reactive`.

#### The facade's `analytics` alias of `apm` is gone

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1134](https://github.com/leptoskit/leptoskit/pull/1134)

The `leptoskit` facade no longer has an `analytics` feature or a `leptoskit::analytics` module. They were the old names of `apm` and `leptoskit::apm`, kept for one release. If your `Cargo.toml` turns on `analytics` on `leptoskit`, turn on `apm` instead, and change `leptoskit::analytics` imports to `leptoskit::apm`.

Product analytics, the events your app records about its people, comes from the `leptoskit_analytics` crate, which you depend on directly.

### Features

#### Ask Cloudflare Turnstile before emailing codes or passwords

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1257](https://github.com/leptoskit/leptoskit/pull/1257)

Apps can now ask for proof a person, not a bot, is there before a sign-in code is emailed (which signs in, signs up, and resets a password) and before a password is checked. Cloudflare Turnstile is built in: turn on `leptoskit`'s `auth-turnstile` feature (`leptoskit_auth`'s `turnstile`) on the server and add `[auth.human_check]` with `kind = "turnstile"`, the widget's `site_key`, and `secret_env` (default `TURNSTILE_SECRET_KEY`). `AuthBuilder::human_check` takes `auth::Turnstile` or any `auth::HumanCheck` of your own.

A request without proof is refused with `AuthError::NotHuman` (`human_check`) before rate limits count it. The browser client then reads `GET /auth/human-check`, runs Turnstile's widget in `interaction-only` mode, showing its box over the page only when Turnstile asks something, and sends the request again with the token in the `leptoskit-human` header; after that it runs the check first. The server accepts a token only from `siteverify`, only for its action (`send_code` or `password_sign_in`), and only on the host of `[auth] origin`, and refuses when Cloudflare can't be reached.

Native apps can't run the widget yet: their requests carry `leptoskit-client: native`, and `native_apps = true` lets them through without a token, which any client can claim. `leptoskit generate auth` turns `auth-turnstile` on for the server when `[auth.human_check]` is set, and `leptoskit auth doctor` checks the secret and warns about native apps.

#### Organizations sync their people over SCIM 2.0

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1303](https://github.com/leptoskit/leptoskit/pull/1303)

With `leptoskit_auth`'s new `scim` feature (`auth-scim` in `leptoskit`), an organization's identity provider, such as Okta or Entra ID, adds its people, changes them, and turns them off over SCIM 2.0. Someone with `sso:manage` reads `Auth::organization_directory` for the base URL, `/auth/scim/{organization}/v2`, and makes a bearer token with `Auth::create_directory_token` after a fresh sign-in. The token starts with `lkscim_`, is shown once, and replaces the older one at once; `Auth::remove_directory` turns sync off. The routes are `GET` and `DELETE /auth/organizations/{id}/directory` and `POST /auth/organizations/{id}/directory/token`.

The endpoint serves discovery and `Users`: pages with `eq` filters, create, read, `PUT`, `PATCH` (with Entra ID's capitalised ops and string booleans), and `DELETE`. `Groups` lists none and refuses changes with `501`. `Auth::scim` answers a `ScimRequest` for servers on other frameworks. Active users at the organization's DNS-proven domains are joined to the account with the address, or a new one, and join with the default role. Turning a user off disables an account the organization manages and ends its sessions, keeping its role for when it's turned back on; any other account leaves the organization, never its last owner. Two tables, `auth.scim_directories` and `auth.scim_users`, and four event kinds come with it: run the new migration.

#### Remember how this device signed in last

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1219](https://github.com/leptoskit/leptoskit/pull/1219)

`leptoskit::auth::client::last_sign_in()` and `use_last_sign_in()` say how this device signed in last, as a `SignInMethod`: an emailed code, a password, a passkey, a provider such as `google`, or a wallet such as `Phantom`. Every first step that works keeps its way, in the browser's `localStorage` or a native app's secure store. It never leaves the device, and signing out keeps it.

`SignIn` puts that way first and marks it "Last used", so the person comes back the way they came before instead of making a second account. The words come from `Messages::last_used`.

#### Operators find organizations and fix what owners can't

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1360](https://github.com/leptoskit/leptoskit/pull/1360)

`Operator::search_organizations` finds organizations by name, slug or ID, 50 at a time (`GET /auth/operator/organizations?q=&before=`), and `Operator::organization_overview` shows one's members, invitations, domains, policy, single sign-on, directory and setup link (`GET /auth/operator/organizations/{id}`). `AccountOverview` lists the account's organizations.

Operators can change a member's role, remove a member, make or end the IT admin's setup link, and delete an organization (`POST /auth/operator/organizations/{id}/members/{account}/role`, `…/remove`, `…/setup-link`, `…/setup-link/revoke`, `…/delete`). Each change needs a fresh proof, goes through `OnOrganization`, keeps an owner, and never touches the operator's own membership. A platform's tokens name them as `manage_members`, `manage_setup_links` and `delete_organization`.

#### Operators page through accounts and see the app at a glance

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1358](https://github.com/leptoskit/leptoskit/pull/1358)

`Operator::search_before` reads the next 50 accounts after the last one a search listed (`GET /auth/operator/accounts?q=&before=`). `Operator::sign_out_everywhere` ends every session an account has (`POST /auth/operator/accounts/{id}/sign-out`, `PlatformOperation::SignOut` for a platform). `Operator::summary` gives the app's sign-in at a glance (`GET /auth/operator/summary`, `AuthSummary`): its accounts, how many signed up and how many used a session in the last 30 days, and the ways in it offers.

`leptoskit_db` gains the `CountDistinct` total, `count(DISTINCT column)`, for `Query::aggregate`.

#### Organizations: teams, roles, and invitations by email

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1264](https://github.com/leptoskit/leptoskit/pull/1264)

`leptoskit_auth`'s new `organizations` feature (`auth-organizations` in `leptoskit`) and `[auth.organizations]` (or `AuthBuilder::organizations` with `OrganizationOptions`) let people make organizations, invite others by email, and give each member a role. `owner` may do everything, `admin` may change the organization and its members, `member` may see who else is there, and `[auth.organizations.roles]` adds the app's own roles and permissions, such as `billing = ["billing:manage"]`; `Auth::organization_allows` checks one. Every organization keeps an owner: its last one can't leave, step down, or delete their account while others are in it.

An invitation's emailed link (`EmailRenderer::organization_invitation`) opens the app's `invitation_page` (`/join` by default), works once for `invitation_days` (7), and only for someone signed in with the invited address. Each session works in one organization, which `GET /auth/session` reports as `organization` with its role and permissions; `POST /auth/session/organization` switches it, and a new sign-in starts where the last one was. Deleting an account deletes the organizations it was alone in, and merging accounts moves memberships. The routes live under `/auth/organizations`, `/auth/invitations`, and `/auth/session/organization`, and exist only when the app has organizations. `lk generate auth` turns `auth-organizations` on for the server when the table is there.

Auth tables gain `organizations`, `memberships`, `invitations`, and `sessions.organization_id`, with new event kinds for making, deleting, joining, leaving, removal, role changes, and invitations: run `lk db migration create` in apps with their own migrations. LeptosKit Cloud has its migration.

#### The platform hosting an app can act on its accounts

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1356](https://github.com/leptoskit/leptoskit/pull/1356)

With `leptoskit_auth`'s new `platform` feature (`auth-platform` in `leptoskit`), an app trusts the platform hosting it, such as LeptosKit Cloud, to act on its accounts as its operators do: `AuthBuilder::platform(Platform { issuer, audience, name })`, or `LEPTOSKIT_PLATFORM_ISSUER` and `LEPTOSKIT_PLATFORM_AUDIENCE` for `Auth::from_config`. The platform calls the `/auth/operator` routes with a token in the `leptoskit-platform` header (`PLATFORM_HEADER`): a JWS of type `lk-platform+jwt`, signed with a key its OpenID discovery document publishes, whose `PlatformClaims` name this deployment, one `PlatformOperation`, and the person acting, and which works once and lives five minutes at most. A refused token answers `401` with `platform_token` (`AuthError::PlatformToken`).

Changes keep an operator's rules: a sign-in at the platform in the last five minutes, never an operator's account, and the app's own hooks. Events gain `actor_name`, such as "LeptosKit Cloud: Ana Lima", which operators see on `Activity`; owners see only `by_operator`. Sessions gain a private `impersonator_name`. The platform's impersonation link needs no session and keeps its reason as the event's detail, so `Auth::impersonate_with` takes `Option<&SignedIn>`, and `Operator::account` is an `Option`. Cloud and Huddle gain a migration for each database, and the admin shows who acted for the platform in an account's activity.

#### Organizations sign their people in over SAML too

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1294](https://github.com/leptoskit/leptoskit/pull/1294)

With `leptoskit_auth`'s new `saml` feature (`auth-saml` in `leptoskit`), an organization's single sign-on can speak SAML 2.0 as well as OpenID Connect. `SaveSsoConnection` has a `protocol` (`SsoProtocol::Oidc` or `SsoProtocol::Saml`). A SAML connection takes the identity provider's `metadata`, as its XML or the `https` URL it's published at, or its entity ID (`issuer`), `sso_url`, and signing `certificates` as PEM. Saving reads each certificate, and `SsoConnectionInfo` lists them (`SsoCertificate`: subject, SHA-256 fingerprint, and expiry). `OrganizationSso::saml` (`SamlServiceProvider`) gives what to type in at the provider: the app's entity ID, `/auth/sso/{organization}/metadata`, which serves the app's SAML metadata, and its ACS URL, the `/auth/callback/sso-{organization}` an OpenID Connect provider returns to. Switching protocols forgets the old identities, as a new issuer does.

The sign-in request goes by HTTP redirect. The signed response is posted back and checked strictly, in Rust, with no C library. It must answer this browser's request, once, and be sent to the ACS URL. It must be meant for the app's entity ID, come from the provider's, and be in force now. It must hold exactly one assertion, signed, or inside a signed response, by a key in the saved certificates. The person is read from that assertion only. With `trust_idp_mfa`, an authentication context of REFEDS MFA or Microsoft's `multipleauthn` counts as the second step, and sign-in gates see it as `amr: ["mfa"]`. Encrypted assertions, transient name IDs, and native apps aren't supported yet.

`SsoConnectionInfo::client_id` is now an `Option`: SAML connections have none. `auth.sso_connections` gains `protocol`, `sso_url`, and `certificates`, and its `client_id` may be empty: apps that export the auth tables need a migration (`lk db migration create`).

#### Owners send their IT admin a setup link

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1312](https://github.com/leptoskit/leptoskit/pull/1312)

Someone with `sso:manage` makes a setup link for their organization's IT admin with `Auth::create_setup_link`, after a fresh sign-in, naming what it sets up: the domains, single sign-on, directory sync, or several. It's emailed when it names an address and shown once either way, works for seven days, and replaces the organization's older link. `Auth::setup_link` reads it and `Auth::revoke_setup_link` ends it, at `GET`, `POST`, and `DELETE /auth/organizations/{id}/setup-link`.

The IT admin signs in and opens it: `POST /auth/setup/lookup` says what it asks, even signed out, and `POST /auth/setup/claim` opens it, each with the token in the body. The first person to open it holds it, and a link sent to an address needs that address confirmed. They then set up what it covers through the usual routes, without joining the organization, so the app's own membership checks keep its data from them. Removing domains and choosing how people there join stay the owners'. `POST /auth/organizations/{id}/setup/finish` ends the link when they're done.

`[auth.organizations] setup_page` (`/setup` by default) is the page the link opens, and `setup` can't name an app's role. `EmailRenderer::setup_link` renders the email. A new table, `auth.setup_links`, and four event kinds come with it: run the new migration.

#### Drop in an account page with `Account`

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1213](https://github.com/leptoskit/leptoskit/pull/1213)

`leptoskit_auth_ui::Account` is a drop-in account page, like Clerk's `<UserProfile />`, on the web and natively. Call `leptoskit_auth_ui::provide(appearance)` once when the app starts, then draw `Account::new()` wherever the app keeps its settings.

- **Profile** lists the person's email addresses with Primary and Unconfirmed badges. They add another with a code sent to it, make a confirmed one primary, or remove one.
- **Security** lists their active devices ("Firefox 133 on macOS", "Lagos, NG · 203.0.113.9", "This device") with a sign-out button for each and for every other device, then their recent activity a page at a time, then deleting the account once they type "delete my account". `Account::delete_account(false)` hides that for apps that turn `[auth] account_deletion` off.
- A change the server wants fresh proof for opens a "Confirm it's you" dialog that offers only the factors the account has: a passkey, the authenticator app, or a backup code. Then the change goes through. When the server wants a fresh sign-in instead, the dialog says so and offers to sign out.
- `Account::page("Billing", billing)` adds the app's own pages after Security.

Every word comes from the new `Messages` trait, with English defaults for each method. Override the ones you change, or answer them from `leptoskit_l10n`, and pass yours to `provide_messages`. Each page's queries run only while it's shown. New `Element` parts (`Sidebar`, `SidebarHeader`, `Overlay`, `RowText`, `RowHeading`, `RowActions`) take classes like the rest.

#### Connected accounts, wallets, and merging on Account

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1216](https://github.com/leptoskit/leptoskit/pull/1216)

The `Account` page's Profile page now has everything Clerk's does, plus merging:

- **Connected accounts** list each provider the person signs in with ("Google", "Ada Lovelace · connected 18 November 2026"), with Disconnect, and a Connect button for each provider the server offers that isn't connected yet. Coming back from the provider, the page says whether it connected, was already connected, or why it failed. When a provider gave an address it doesn't vouch for, "Add ada@users.example" sends that address a code through Email addresses.
- **Merging.** When connecting a provider or a wallet, or adding an address, finds another account of the person's, the page offers to merge it in. The offer says when that account was made and what moves (addresses, connected accounts, wallets, passkeys). The person chooses whether its data comes too, with the app's preview ("Moves 12 posts."). The page asks for the other account's code or passkey when it has two-step verification.
- **Wallets**, when the server takes them: each linked Solana wallet with Private or Public and Can sign in, showing or hiding it on the profile, letting it sign in or not, and unlinking it. There is a Link button for each wallet app the browser offers.
- `Account::profile_details(render)` puts the app's own profile details, such as a name and picture, at the top of the page.

New `Element` parts `Choice` and `ChoiceSelected` take classes like the rest, and `Messages` gains the words for these sections.

#### Manage passkeys and two-step on the Account page

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1215](https://github.com/leptoskit/leptoskit/pull/1215)

The `Account` page's Security page now covers every way the person signs in, above their devices:

- **Password**, when the server takes passwords: set one, change it (which signs out other devices), or remove it. The rules show under the field, and an empty, short or long password is caught before it's sent.
- **Passkeys**, each named ("1Password"), with when it was created and last used and whether it's synced. Add one, rename it in place, or remove it.
- **Two-step verification**: set up an authenticator app from a QR code drawn on the device (or the setup key, in groups of four), turn it on with a code from it, or turn it off. Backup codes show how many are left and can be made again. New codes, from the first second factor or made again, show once with "I've saved them".

Every change goes through "Confirm it's you" when the server asks for it. Closing a passkey prompt shows no error. New `Element` parts `QrCode`, `Secret` and `Codes` take classes like the rest, and `Messages` gains the words for these sections.

#### Style the drop-in sign-in screens with an Appearance

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1212](https://github.com/leptoskit/leptoskit/pull/1212)

A new crate, `leptoskit_auth_ui` (the `auth-ui` feature, `leptoskit::auth_ui`), will hold drop-in sign-in and account screens. This first part is the `Appearance` they draw with, on the web and natively:

- `Variables` sets a light and a dark colour for each `Role` (`primary`, `card`, `muted-foreground`, and the rest), the corner radii, and a typeface. Each colour is a CSS custom property (`--lk-auth-primary`, `--lk-auth-primary-dark`) with the appearance's colour as its fallback, so a stylesheet or `Theme::set_color` can recolour the screens too.
- `Appearance::element(Element::PrimaryButton, "rounded-full")` gives any part more Tailwind classes. A default class gives way to an app class that sets the same properties, so `bg-violet-600` replaces the default background in light and dark and on hover without `!important`, while `px-6` refines the default padding.
- `Appearance::unstyled()` keeps only the classes each part needs to work.
- `Layout` holds the app's logo and name, where the provider buttons go, and the footer's links.

`provide_appearance` and `use_appearance` pass it to the screens. The default colours reach WCAG's 4.5:1 for text and 3:1 for field edges in both appearances.

#### Drop-in consent and device screens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1238](https://github.com/leptoskit/leptoskit/pull/1238)

With the `idp` feature (on in `leptoskit` when `auth-ui` and `idp` are), `leptoskit_auth_ui` has the two screens "Sign in with your app" needs, in the look of the other drop-in screens. `Consent::new(request)` names the app asking, and the host it's served from when it signs in by URL. It lists what the app asks for, warns when it sends people back to their own device, and goes back to the app after either answer. `DeviceCode::new(user_code)` takes the code a CLI or a TV shows, or reads it from the device's link, then asks the same way. Someone signed out sees `SignIn` first. `Element::Permissions` and `Element::Permission` style the list of what an app asks for, and `Messages` has their words.

`leptoskit_auth::client::go_to` sends the browser to an address, such as back to the app a consent page answered.

#### Drop-in Organizations and Organization screens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1363](https://github.com/leptoskit/leptoskit/pull/1363)

`leptoskit_auth_ui::operator::Organizations` lists an app's organizations for its operators, searched by name, slug or ID, 50 at a time, each with its slug, how many people are in it, and an Open that goes where the app says. `operator::Organization` shows one whole: its members (with Open, Make owner and Remove), waiting invitations, domains, sign-in policy, single sign-on, directory sync, and the setup link for its IT admin, which it makes or ends. Deleting it asks for its slug to be typed, and a change the server wants fresh proof for opens "Confirm it's you". Like `Users` and `User`, both take `.routes(…)`.

`OrganizationOverview::offers` says what a setup link can cover in the app: its domains always, single sign-on and directory sync when the app has them.

#### Drop-in Users and User screens for support staff

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1361](https://github.com/leptoskit/leptoskit/pull/1361)

`leptoskit_auth_ui::operator::Users` lists an app's accounts for its operators: a search by address, part of one, or ID, newest first, 50 at a time, with whether each is disabled or locked and an Open that goes where the app says. `operator::User` shows one account whole (its state, addresses, password, second factors, passkeys, connected accounts, wallets, devices, organizations, and activity naming who made each change) with Disable (asking why and for how long), Enable, Unlock, Sign out everywhere, Reset two-step verification, Sign in as them, and Delete account (once its address is typed). A change the server wants fresh proof for opens "Confirm it's you". Both read `/auth/operator`, or another path that passes it on, through `.routes(…)`.

The client gains `operator_summary()`, `operator_accounts()`, `operator_account()`, `operator_activity()`, `operator_change()` and `operator_impersonate()`, and for organizations `operator_organizations()`, `operator_organization()`, `operator_organization_change()` and `operator_create_setup_link()`, each taking where the routes are first (`OPERATOR_ROUTES` for the site's own).

A row's buttons in every drop-in screen now wrap onto another line when they don't fit on one, rather than run off its edge.

#### Passwords and provider marks on SignIn

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1218](https://github.com/leptoskit/leptoskit/pull/1218)

`SignIn` signs in with a password when the server takes them. "Sign in with a password" opens the address and password fields, which tell password managers what they hold. "Forgot your password?" emails a code, and the reset step takes the code and a new password, checked against the server's length rules before it's sent.

Provider buttons show the provider's mark: all 20 built-in providers have one, Google's and Microsoft's in their colours and the rest in the button's text colour, so they read in light and dark. Past three providers, the `Layout`'s automatic style shows a row of marks, each named for screen readers. A provider without a mark shows its name. Wallet buttons show the wallet app's own icon.

#### Drop-in SignIn and SecondStep screens

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1217](https://github.com/leptoskit/leptoskit/pull/1217)

`leptoskit_auth_ui::SignIn` is the sign-in screen, like Clerk's `<SignIn />`, drawn from leptoskit's components so it renders in the browser and natively:

- An email address, then the code emailed to it. The same steps sign up a new address. The code field offers the code from the email where the system can, and a rate limit counts down on the button ("Try again in 30 s").
- "Continue with …" for every provider the server set up, above or below the address as the `Layout` says, as buttons with words or, past three, a row. Coming back from a provider, the screen says how it ended, and offers a separate account when the provider's address belongs to another one.
- A passkey, from its button or the email field's suggestions, and a Solana wallet when wallets may sign in.
- The second step for an account with two-step verification, after any first step: the authenticator app, a backup code, or a passkey, offering only what the account has.
- The `Layout`'s logo and app name ("Sign in to Acme") and its footer links. `SignIn::redirect_to` names the page a provider sign-in comes back to, and `SignIn::signed_in` shows the app's own screen once someone is signed in.

`SecondStep` shows the second step on its own, for a page a provider sign-in comes back to that doesn't show `SignIn`. New `Element` parts `Providers` and `ProviderRow` take classes like the rest, the footer's links sit further apart, and `Messages` gains the sign-in words.

#### Add the drop-in UserButton

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1221](https://github.com/leptoskit/leptoskit/pull/1221)

`UserButton` is the signed-in person's picture, or their initials, like Clerk's `<UserButton />`. Pressing it opens a menu with their name and primary address, "Manage account", the app's own entries (`item` and `link`), and "Sign out". "Manage account" opens the `Account` page in a dialog, or runs the app's `manage_account`, such as going to a settings route. The app gives the person's name and picture with `name` and `picture`, and `show_name` shows the name beside the picture. The button shows nothing while no one is signed in, and the menu and dialog close when the person is signed out some other way.

New `Element` parts restyle the menu's top (`MenuHeader`, `MenuTitle`, `MenuDetail`) and the dialog (`Dialog`, `DialogClose`). New `Messages`: `account_menu`, `manage_account`, `close`.

#### Add cross-platform composable UI kit components

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1307](https://github.com/leptoskit/leptoskit/pull/1307)

Adds higher-level accessible UI components composed from LeptosKit primitives so they render natively across Web, Desktop, Mobile, and Terminal:

- Feedback & display: `Callout` (`CalloutTone`), `Avatar` (`AvatarSize`), `Skeleton`, `SkeletonCircle`, `SkeletonText`, `EmptyState`, `StatCard`.
- Navigation & selection: `Breadcrumb` (`BreadcrumbItem`), `Pagination`, `SegmentedControl` (`SegmentedOption`).
- Disclosure & overlays: `Accordion` (`AccordionItem`), `Tooltip`, `AlertDialog`, `Sheet` (`SheetSide`).

#### Cross-platform pointer, layout, gesture, and boundary APIs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1371](https://github.com/leptoskit/leptoskit/pull/1371)

`Element` gains unified `on_pointer`, `on_hover`, `on_wheel`, `on_context_menu`, and `on_layout` listeners across web and native platforms, with bubbling for pointer/wheel/context-menu events and target-only delivery for hover and layout notifications.

`Gesture` trees now serialize across the Wasm guest boundary via `GestureSpec` with bounded nesting depth and node counts so the host gesture arena drives guest gesture callbacks deterministically without requiring closures in Wasm host code. `WasmHost::pointer` and `WasmHost::advance_gestures` feed the arena and forward recognized callbacks to the guest, and `on_layout` notifications flow back to guests with bounded recursion depth.

`leptoskit_native` and `leptoskit::prelude` add fallible `Result`-based `ErrorBoundary` and `Suspense` builders that recover reactively on both web (`wasm32` with `panic = "abort"`) and native surfaces. The generated macOS, iOS, and Android native renderers now forward keyboard events through the bridge FFI (`kind = 11`) with normalized W3C key names and modifiers, and the bridge FFI event decoder supports append-only kinds `11..=16` (`Key`, `Pointer`, `Hover`, `Wheel`, `ContextMenu`, `Layout`).

- **Run release desktop apps as machine code.** `leptoskit build --release` for Windows, Linux, and the terminal compiles the app's guest to machine code for the build machine, `assets/app.cwasm` beside `app.wasm`, with the new `leptoskit_wasm::package`, which heads the code with a fingerprint of the wasm it came from, and builds the runner with the facade's new `compiled` feature. New runners load it through `runtime::host`, which calls the new `WasmHost::packaged`: it runs the machine code when this build can and the fingerprint matches the wasm, and otherwise logs why and interprets the wasm, as on a machine whose CPU lacks what the code was compiled for or after code push replaced the guest. Debug builds, and builds of runners that don't call `WasmHost::packaged`, package no machine code and leave the compiled engine out, so an older runner keeps building as it did. A guest the compiler refuses is packaged without machine code, with a warning. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1169](https://github.com/leptoskit/leptoskit/pull/1169)

#### A size-class allocator for native Wasm guests

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1127](https://github.com/leptoskit/leptoskit/pull/1127)

A native guest that rebuilds its screen after an event allocates thousands of blocks of a handful of sizes, and frees most of them in the next frame. The allocator Rust gives `wasm32-unknown-unknown`, dlmalloc, is charged about 1,750 units of fuel to place each element list, between a seventh and a fifth of such a frame's fuel. The new `allocator` feature of `leptoskit_native` installs an allocator that keeps a free list per size class, so taking or returning one of those blocks costs a few dozen instructions; larger and over-aligned requests still go to dlmalloc. `leptoskit/guest` turns it on. A guest that sets its own `#[global_allocator]` now gets a conflict: depend on `leptoskit_native` with `guest` alone to keep yours.

In the native screen benchmark, the host's CPU instructions fall 5% for a ticker frame, 2–4% for creating or updating 1,000 cards, 3% for mounting the 10,000-item feed, and 4–8% for a scroll step through it. The guest's fuel, which the performance check tracks, falls 17%, 20%, 18%, and 12–28%. Memory a class frees stays with that class, so a guest's heap holds the most each class held at once.

#### Sticky layout, scoped themes, 2D grids & virtual tables

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1377](https://github.com/leptoskit/leptoskit/pull/1377)

- Added `PositionType::Sticky`, per-axis `overflow-x`/`overflow-y`, `z-index` (clamped `-100_000..=100_000`), `CornerRadii` (`rounded-{t,r,b,l,tl,tr,br,bl}-*`), and `BoxShadow` (`shadow-*`) across `leptoskit_yoga`, `leptoskit_native` Tailwind/wire, `leptoskit_bridge_ffi`, and `leptoskit_web`.
- Added semantic light/dark theme tokens (`Theme::set_semantic_color`) and panic-safe scoped sub-themes (`ThemeScope`, `ThemeOverrides`) with strict CSS custom-property validation against injection, plus rich `TextSpan` `font_size`, `underline`, and XSS-filtered `href`.
- Added `DynamicVirtualList` (automatic variable-height measurement via `Element::on_layout`) and 2D `VirtualGrid` to `leptoskit_virtual`.
- Added custom `Element` cell renderers (`Column::cell_view`), multi-column sorting (`for_multi_header_press`, `TableState::extra_sorts`), sticky headers (`DataTableOptions::sticky_header`), and `VirtualizedDataTable` to `leptoskit_table`.

#### Add leptoskit_mcp server, macros, levels, and PATs

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1368](https://github.com/leptoskit/leptoskit/pull/1368)

Adds first-class Model Context Protocol (MCP) support behind the `leptoskit/mcp` feature:

- **Owned MCP `2026-07-28` + stateless legacy protocol layer**: Zero-`unsafe` wire model aligned with `modelcontextprotocol/rust-sdk` (`rmcp-v3.12.1`) supporting `server/discover`, `resultType: "complete"`, `Mcp-Method`/`Mcp-Name` header validation (`-32020`), version negotiation (`-32022`), legacy stateless `initialize` (`2025-11-25`, `2025-06-18`, `2025-03-26`, `2024-11-05`), per-tool `securitySchemes`, in-band `_meta["mcp/www_authenticate"]` step-up challenges, W3C `traceparent`/`tracestate`/`baggage`, and `io.modelcontextprotocol/skills` (SEP-2640) with `sha256:` digests.
- **Ergonomic macros & dynamic registration**: `#[mcp::tool]` (both as a decorator above `#[api]` / `#[rpc::*]` operations and for standalone async functions), `#[mcp::hidden]`, `#[mcp::resource]` (static & `{param}` URI templates), `#[mcp::prompt]`, plus programmatic `DynamicTool`, `DynamicResource`, `DynamicPrompt`, and `BearerVerifier` traits.
- **Hierarchical access levels (`mcp::levels!`)**: Cumulative access tiers with optional consent `#[default_cap = ...]` that automatically implement `leptoskit_rpc::Scopes`.
- **Single-source-of-truth `mcp::Guide`**: Publishes one rule set as level-aware server instructions (with built-in prompt-injection guard), an MCP prompt, an MCP resource, and a SEP-2640 skill manifest.
- **Dual authentication & hardening**: Integrates `leptoskit_idp` OAuth 2.1 alongside the new `mcp` database schema pack for scoped SHA-256 Personal Access Tokens (`pat_...`, `/mcp-tokens` management endpoints, and `Server::layer()` for dual OAuth + PAT composition with `IdpLayer`), pre-auth `1 MiB` body caps (`413`), strict browser `Origin` allowlists (`403`), per-caller rate limiting (`429`), secret-free `AuditSink`, `/.well-known/openai-apps-challenge`, `/.well-known/mcp-connect.json`, `stdio` transport, `spec::export_if_requested`, and `testing::TestClient`.

#### Add leptoskit_mcp_ui screens and Consent access levels

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1376](https://github.com/leptoskit/leptoskit/pull/1376)

Add drop-in MCP UI components (`leptoskit_mcp_ui`, exposed via `leptoskit/mcp-ui`) and downgradeable access-level consent pickers (`Consent::access_levels` in `leptoskit_auth_ui`):

- `ConnectAi` with extensible `ProviderCardRegistry` (Claude, Claude Desktop, ChatGPT/Codex, Gemini, Grok/xAI, Meta Muse, Cursor & VS Code deeplinks, plus custom provider registration/hiding/reordering).
- `ConnectedAiApps` unified screen for OAuth 2.1 connected AI assistants and Personal Access Tokens with access-level badges and instant Disconnect / Revoke.
- `PersonalAccessTokens` creation sheet with `default_cap` preselection, expiry presets, one-time secret reveal, and revocation.
- Typed `leptoskit_mcp::ConnectMetadata` shared between `/.well-known/mcp-connect.json` and client UIs.

#### Show agent interfaces inside AI chat apps

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1430](https://github.com/leptoskit/leptoskit/pull/1430)

An agent connected over MCP can now show the person the same interfaces it writes in your app: figures, charts, and sliders that explore a what-if, drawn inside the conversation by any MCP Apps host.

- `leptoskit_mcp`'s new `agent-ui` feature (`mcp-agent-ui` in `leptoskit`) adds `AgentUiViews`. `ServerBuilder::agent_ui` registers its widget and render tool, `.ui(views.uri())` links a tool to it, and `AgentUiViews::result` builds the tool's result. The server renders the document to HTML, because these hosts do not run WebAssembly, and the widget asks it to render again when the person changes an input. Buttons with `action="ask"` send their value to the conversation. The HTML travels in the result's `_meta`, which hosts keep out of the model's context, and problems in the document go back to the agent in the result's text.
- The widget completes the MCP Apps handshake (`ui/initialize`, then `ui/notifications/initialized`), follows the host's light or dark theme and its colour variables, and reports its height with `ui/notifications/size-changed`.
- `DynamicTool::visibility(ToolVisibility::App)` sends `_meta.ui.visibility: ["app"]`, so hosts keep a tool that only a widget calls out of the model's list.
- `format="money"` no longer assumes dollars: `<Stat>`, `<Chart>`, `<Slider>`, `<Stepper>`, `<Progress>` and `<DataTable>` take a `symbol` prop, such as `symbol="£"`, so a chart of pounds says so on its axis.
- `AgentUi::set_input` sets an input variable as a control would, and `Value::to_json` writes a value as JSON.
- Controls in agent documents name what they change in `data-agent-bind`, `data-agent-set`, `data-agent-to`, `data-agent-action`, and `data-agent-value`, which `Element::data` adds to server-rendered HTML. Native backends and the wasm client leave them out.

#### Add native Form, HiddenInput, and named form controls

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1254](https://github.com/leptoskit/leptoskit/pull/1254) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds first-class cross-platform form primitives and HTML form attributes so forms round-trip cleanly through web SSR/CSR (including progressive enhancement without JavaScript) and coordinate submission natively:

- `Form()` (`NativeKind::Form`) renders `<form>` on web with safe `action`, `method` (`FormMethod`), `enctype` (`FormEnctype`), `novalidate`, and `on_submit` (preventing default only when handled). On native surfaces, pressing a descendant `Button::submit()` dispatches `NativeEvent::Submit` to the enclosing `Form`.
- `HiddenInput(name, value)` (`NativeKind::HiddenInput`) renders `<input type="hidden">` on web and stays non-visual on native hosts.
- `Button::submit()` / `Button::button_type(ButtonType::{Button, Submit, Reset})` and `name`/`value` support on `Button`.
- `.name(...)`, `.required(...)`, `.pattern(...)`, `.value(...)` (for `Checkbox`, `Radio`, `Switch`, `HiddenInput`, `Button`, including checkbox groups like `repositories[]`), and `.indeterminate(...)` on `Checkbox` (`aria-checked="mixed"` + live DOM `.indeterminate`).
- Upgrades `leptoskit_form` (`input`, `submit_button`, and new `form_element`) to emit named, required inputs, `<button type="submit">`, and `<form>`.

#### Add NumberInput, FileInput, ColorPicker, and date pickers

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1304](https://github.com/leptoskit/leptoskit/pull/1304)

Adds first-class cross-platform HTML input controls and builder helpers:

- New primitives: `NumberInput()` (`NativeKind::NumberInput`), `FileInput()` (`NativeKind::FileInput`), and `ColorPicker()` (`NativeKind::ColorPicker`), plus `.step(...)` and `.accept(...)` builders.
- Ergonomic date/time builders: `DatePicker()`, `TimePicker()`, and `DateTimePicker()`.
- Web (`leptoskit_web`): renders native `<input type="number|file|color|date|time|datetime-local">` with `<label for>`, bounds/step/accept/multiple attributes, controlled listeners, and browser-safe `FileList` filename reading.
- Native & TUI: wired across wire ABI (codes 29–31), terminal keyboard/mouse stepping, and desktop/mobile backends and bridge renderers.

#### Port reactive runtime and wire causal observability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1173](https://github.com/leptoskit/leptoskit/pull/1173)

Core UI, routing, hooks, plugin, and app crates now run on `leptoskit_reactive` instead of `reactive_graph`, `reactive_stores`, and `any_spawner`, removing `wasm-bindgen` imports completely from native Wasm guests (verified on `hooks_guest_probe`, `agent_ui_guest_probe`, `soundboard_example`, and `leptoskit` with `guest,devtools`).

Causal reactive graph snapshots and zero-PII flight-recorder breadcrumbs are now wired end to end:

- `leptoskit_log` panic reports include recent reactive flight-recorder breadcrumbs with exact `file:line:col` call sites and zero signal values.
- `leptoskit_apm` snapshots carry zero-PII `ReactiveEvidence` breadcrumbs.
- `leptoskit_devtools_protocol`, `leptoskit_plugin_devtools`, and `leptoskit_devtools` expose live reactive graph nodes, edges, causal execution triggers, dependency cycles, disposal records, use-after-dispose violations, and flight-recorder trails.
- `leptoskit mcp` adds `inspect_reactive_graph`, `why_rendered`, and `flight_recorder` tools and surfaces reactive cycles and use-after-dispose faults in `runtime_errors`.
- `leptoskit_reactive` adds `ArcField<T>`, `From<T>` / `From<&str>` conversions on `Signal<T>`, callable write syntax on `WriteSignal` / `ArcWriteSignal`, and a transitional `leptos-bridge` feature (enabled only for web/query builds, never for native guests).

#### Add Props, slot, Store, Patch, island, and lazy macros

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1162](https://github.com/leptoskit/leptoskit/pull/1162)

Adds the core component, props, slots, store, and code-splitting macros to `leptoskit_macros` and re-exports them through `leptoskit`:

- `#[derive(Props)]` generates compile-time-checked builders for explicit prop structs with required/optional/default/`into`/single & repeated `#[prop(slot)]` fields and `.child(...)`/`.children(...)` helpers without `typed-builder`.
- `#[slot]` declares Leptos-style slot structs with typed builders and the `Slot` marker trait.
- `#[component]` supports uppercase explicit prop-struct components (`fn Card(props: CardProps)` and destructured `fn Card(CardProps { .. }: CardProps)`), `#[component(props)]`, `#[component(island)]`, `#[component(island, lazy)]`, and the `#[island]` shorthand.
- `#[derive(Store)]` and `#[derive(Patch)]` target `leptoskit_reactive::store` for zero-capture `Subfield` getters and path-minimal `.patch(next)` diffing.
- `#[lazy]` provides unified fallible-by-default Wasm code splitting through `wasm_split_helpers` (`leptoskit::split::SplitLoaderError`).

#### Remove `rstml` and `leptoskit::view!` in favor of builders

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1168](https://github.com/leptoskit/leptoskit/pull/1168)

- Removes `rstml`, `proc-macro2-diagnostics`, and the `leptoskit::view!` markup macro from `leptoskit_macros`, `leptoskit`, `leptoskit_fmt`, `leptoskit_lint`, and `leptoskit_docs`.
- Converts all workspace examples, tests, playground starters, and documentation snippets to typed uppercase builder calls (`View()`, `Text(…)`, `Button(…)`, `#[component]`, `#[derive(Props)]`, and `#[slot]`).
- Simplifies `leptoskit_fmt` to delegate directly to parallel cached `rustfmt` with no markup parser.
- Defaults `[lint] markup` in `leptoskit_config` to `"builder"` and replaces `rstml` in `leptoskit_lint` with a lightweight `proc_macro2` root-tag check.

#### Retained Canvas element, LK2D protocol & WebGL2 portability

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1383](https://github.com/leptoskit/leptoskit/pull/1383)

- Add `NativeKind::Canvas`, `Element::canvas(CanvasId)`, and the `Canvas(CanvasId)` component builder (rendering `<canvas data-lk-canvas="id">` on web with accessible `role="img"` / `aria-label` or `aria-hidden` semantics), plus the `canvas` and `canvas-renderer` features on `leptoskit`.
- Add the compact binary `LK2D` retained display-list protocol (`CanvasId`, `PathId`, `ImageId`, `PictureId`, `CanvasOp`, `RetainedCanvas`, `encode_ops`/`decode_ops`) and `CanvasHub` sharing `leptoskit_gpu::GpuHub::global()`.
- Replace storage buffers in `leptoskit_canvas/src/shader.wgsl` with a universal `Rgba32Float` 2D paint texture, switch stencil attachments to `Depth24PlusStencil8` with dynamic `1×`/`4×` MSAA probing, and validate shader translation across MSL, SPIR-V, HLSL, and GLSL ES 3.0 (WebGL2) via `naga`.
- Add a reusable `TessellatorPool` with a collision-free bounded LRU path tessellation cache, hardware `set_scissor_rect` fast-path and culling for axis-aligned rectangular clips, clip-bounded layer texture allocation and compositing, final-pass `StoreOp::Discard` for TBDR GPUs, and render-pass state deduplication.

#### Add RichText sanitized HTML and Link target/rel support

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1306](https://github.com/leptoskit/leptoskit/pull/1306) · _Closed issues:_ [#766](https://github.com/leptoskit/leptoskit/issues/766), [#767](https://github.com/leptoskit/leptoskit/issues/767)

Resolves #766 and #767:

- `RichText(html)` / `SanitizedHtml(html)` (`NativeKind::RichText`, wire code 32): sanitizes HTML fragments via a built-in allow-list sanitizer (stripping `<script>`, `<iframe>`, `on*` handlers, and unsafe URLs), renders sanitized HTML on web SSR & CSR, and automatically extracts clean, entity-decoded plain text on native desktop, mobile, and terminal backends.
- Link `target` & `rel`: adds `Element::rel(...)`, `Element::target_name(...)`, `LinkTarget::{Parent, Top}`, and ergonomic `Link(label, href)` while always preserving `noopener noreferrer` on `target="_blank"` anchors.

#### Add cross-platform `Select` component with optgroups

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1255](https://github.com/leptoskit/leptoskit/pull/1255) · _Closed issues:_ [#763](https://github.com/leptoskit/leptoskit/issues/763)

Adds a first-class `Select()` (`NativeKind::Select`) dropdown/picker control and `SelectOption`:

- Builders: `Select()`, `.option(value, label)`, `.option_item(SelectOption::new(v, l).group(...).disabled(...))`, `.options(...)`, `.multiple(bool)`, alongside `.name(...)`, `.value(...)`, `.placeholder(...)`, `.required(...)`, and `.on_change(...)`.
- Web (`leptoskit_web`): renders native `<select>` with `<option>`, `<optgroup>`, `<label for>` auto-wiring, live `HtmlSelectElement.value` syncing, and controlled `"change"` event dispatch (supporting both JS-enhanced reactive selection and no-JS SSR form submission).
- Terminal (`leptoskit_tui`): keyboard-focusable selector rendering `[ selected v ]` with Up/Down/Left/Right/Enter/Space and click option cycling.
- Wired across wire ABI (code 28), native backends, and Swift/Kotlin bridge renderers.

#### Switch toolchain to stable Rust and drop `nightly` features

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1163](https://github.com/leptoskit/leptoskit/pull/1163)

Removes the nightly Rust compiler requirement across the workspace, scaffolds, CI, and formatting:

- Pins `rust-toolchain.toml`, generated app scaffolds, Dockerfiles, and CI workflows to stable Rust `1.98.0` (retaining MSRV `1.95.0` due to `wasm_split_cli_support`'s `if let` match guards and `Atomic*::try_update`).
- Removes unstable-only `rustfmt.toml` options and defaults `[format] rustfmt_toolchain` to `"stable"`.
- Removes the `nightly` Cargo feature from `leptoskit`, `leptoskit_query`, and `leptoskit_rpc`.

- **Paste lands as text; unhandled reports keep the session.** A terminal app ran without bracketed paste mode, so whatever a person pasted reached the app as a burst of raw keystrokes: a Tab moved focus out of the field being typed into, Enter submitted it or pressed the button behind it, and an escape could dismiss an overlay — a paste of untrusted text could act as live interface input. The terminal now enables bracketed paste on setup and disables it on restore, and a paste is inserted into the focused field as literal text like typed characters, obeying the same caps (control characters never become text, read-only fields refuse it, `max_length` and date formats hold), or dropped when no field is focused. Separately, an input the backend does not route — a mouse release, the terminal's focus reports — made the host report the source as ended and stop the session; the event stream is now read on past them. The trade: `SourceEvent` is no longer `Copy` and gains a `Paste(String)` variant. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1288](https://github.com/leptoskit/leptoskit/pull/1288)

### Fixes

- **Connecting a provider comes back to the same page.** `link_provider()` without a `redirect_to` used to come back to `/`, so the drop-in `Account` page, wherever an app mounts it, never saw how connecting GitHub or Google went. A browser now comes back to the page it was on, such as `/account`, which reads the outcome from its address. A `redirect_to` the app gives still wins, and signing in with a provider keeps the server's default. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1225](https://github.com/leptoskit/leptoskit/pull/1225)
- **Binary props expansion and native platform parity.** Extended the `LKB1` binary render transaction with typed fields for `direction`, `italic`, `line_height`, `font_family`, `checked`, `running`, `border_widths`, and `spans`, eliminating JSON fallback on hot widgets and cutting wire size by >3x. Updated macOS, iOS, and Android renderers with full WAI-ARIA roles/states/live announcements, RTL layout and text alignment, system-font italic, per-edge borders, rich `TextSpan` rendering, controlled text input rollback, OS reduced-motion support, and native `Select`/`ColorPicker` controls, and wired OS dark-mode propagation in Linux, Windows, and TUI hosts. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1367](https://github.com/leptoskit/leptoskit/pull/1367)
- **Generational NodeId recycling for native surfaces.** Long-running native apps that replace views or scroll dynamic lists now recycle torn-down `leptoskit_yoga` and `NativeSurface` arena slots with incremented generations instead of leaking shadow slots until `MAX_RENDER_ALLOCATED_NODES` traps the guest. Stale `NodeId` handles are rejected by generation checks across layout, surface inspection, and event dispatch while keeping dense integer wire serialization unchanged. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1362](https://github.com/leptoskit/leptoskit/pull/1362)

#### Draw focus by hand on Skribble controls

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1187](https://github.com/leptoskit/leptoskit/pull/1187)

A focused Skribble control now shows focus by redrawing its own hand-drawn outline in the focus colour with a heavier stroke, and no platform focus ring appears on it. Before, a focused `WiredInput` on macOS showed AppKit's crisp blue rounded ring around the real text field, inset inside the pen-drawn frame and over a bezelled fill of its own, so the field read as a box inside a box; browsers drew their outline the same way.

- `WiredInput` redraws its frame while the field holds focus. `WiredButton`, `WiredCheckbox`, `WiredRadio`, `WiredSwitch`, the map's zoom buttons and pressable pins redraw their outline after keyboard navigation and not after a click, as the web's `:focus-visible` does. Each takes a `focus` tone; the default, `focus::FOCUS`, is a blue ballpoint that keeps 3:1 against the paper in light and dark, drawn at twice the theme's line (at least 3 points). On a filled control the outline is drawn over a band of paper, so it stands apart from a fill close to the pen. The outline covers the control like its border does, so focus moves nothing.
- `leptoskit_skribble::focus` holds the rule and `FocusOutline`, which a control you draw yourself uses to follow it: put `indicator()` after the border and pass the focusable element through `control()`.
- `Element::draws_own_focus` says the app draws a control's focus indicator, so the platform draws none: the web sets `outline: none`, macOS turns off the field's or button's focus ring, iOS sets a focus effect that draws nothing, and Android turns off the default focus highlight. `Element::focus_indicator` marks the drawn indicator; the web shows it only while focus is inside its frame (`FocusIndicator::WhileFocused`) or the control has keyboard focus (`FocusIndicator::WhileFocusVisible`).
- The generated macOS app draws no bezel or fill of its own inside a text field the app paints (a background, border, or corners), as the AppKit backend and text areas already did, and reports focus when a field gains it rather than at the first keystroke.
- The AppKit backend turns a painted field's focus ring off only when the app draws its own, so a painted field without a drawn indicator keeps the system ring.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Keyboard shortcuts for the whole app on the web

_Owner:_ Ifiok Jr. · _Introduced in:_ [8de3f4c](https://github.com/leptoskit/leptoskit/commit/8de3f4c497639561553ce1d2767baabbe41f2933) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`use_shortcut` runs a function when the person presses a key, wherever focus is, even when nothing has focus. It suits ⌘K to search or a single letter that opens a drawer, which `on_key` can't express because it only hears keys pressed inside its element.

```rust
let search = FocusRequest::new();
use_shortcut(Shortcut::primary("k"), move || search.request());
use_shortcut(Shortcut::key("w").unless_typing(), move || toggle_drawer());
```

`Shortcut::primary` holds ⌘ on Apple devices and Ctrl elsewhere. `.shift()` and `.alt()` add modifiers, and `.unless_typing()` leaves the key alone in a text field. A shortcut stops when its component goes, the newest of two matching shortcuts wins, and a key an element's `on_key` handled never reaches one.

Shortcuts work on the web today. Native hosts and the terminal don't deliver keys to them yet, so there a shortcut does nothing for now.

#### Ask a provider to sign in again

_Owner:_ Ifiok Jr. · _Introduced in:_ [f25ea8c](https://github.com/leptoskit/leptoskit/commit/f25ea8c94f5875355ce081afae5ac92a652cee48) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`StartProvider` has a `prompt` field. `Some(Prompt::Login)` asks the provider to sign the person in again even when someone is already signed in there, which is how a person switches to another account. `Some(Prompt::SelectAccount)` shows the provider's account picker. The value reaches the provider's authorization page as OpenID Connect's `prompt` parameter, and a provider that doesn't know the parameter ignores it.

```rust
sign_in.mutate(StartProvider {
	provider: "main".into(),
	redirect_to: Some("/admin/sign-in".into()),
	prompt: Some(Prompt::Login),
});
```

Code that builds a `StartProvider` needs `prompt: None` to keep today's behaviour.

#### CanvistEditor: a place for a canvist text editor

_Owner:_ Ifiok Jr. · _Introduced in:_ [5c71502](https://github.com/leptoskit/leptoskit/commit/5c71502b830239c1bcbf9301497142aa2003aa9a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`CanvistEditor(id)` is a new element, with its own `NativeKind::CanvistEditor`, that marks where a [canvist](https://github.com/canvist/canvist) text editor shows. The app owns the editor through a state handle and gives the element the handle's id, so the document never travels through props. `placeholder`, `read_only`, and an accessible label work as on a `TextArea`, and the element must have a name like any text field.

This change adds only the place. On the web the element renders an empty `<div data-lk-canvist-editor="id">` that the editor's host looks for, and a server-rendered page names the browser's own editor on it when it hydrates; the host is the experimental, unpublished `leptoskit_canvist` crate, and the `leptoskit` component that joins the two comes next. macOS, iOS, Android, Linux, and Windows show an empty view, the terminal a dim block, and the watch surfaces refuse the element. The Swift and Kotlin renderers that generated apps use show an empty view too; the Swift ones used to stop on a kind they did not know.

The wire name is `canvist_editor`, appended last in the wire kind table, so existing codes keep their meaning.

#### Add ergonomic platform features and capability catalog

_Owner:_ Ifiok Jr. · _Introduced in:_ [65c9b66](https://github.com/leptoskit/leptoskit/commit/65c9b66b6d97b26fece49f1003ceb73cb80ae59a) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Expose opt-in Cargo features on `leptoskit` (`live-activities`, `home-widgets`, `app-shortcuts`, `android-intent`, `menu`, `window-state`, `updater`, plus the `mobile-surfaces` and `desktop-extras` bundles) that re-export those plugins under `leptoskit::platform::*` and forward `leptoskit/guest`.

Expand `leptoskit_native::target::Capability` with exhaustive iOS and Android OS capabilities (including both wired built-in plugins and transparent entries for OS capabilities not yet wired as native plugins), along with `Capability::ALL`, `as_str()`, `plugin_crate()`, `runtime_plugin_name()`, `cargo_feature()`, `has_builtin_plugin()`, `summary()`, `TargetPlatform::supports()`, `PlatformCapabilities::supported_capabilities()`, and `PlatformCapabilities::available_capabilities()`.

#### Move keyboard focus once with `FocusRequest`

_Owner:_ Ifiok Jr. · _Introduced in:_ [f9752b8](https://github.com/leptoskit/leptoskit/commit/f9752b87d178230e24d89cb8df527e6f7e9518b6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`FocusRequest::new()` makes a `Copy` handle. Give it to a widget with `focus_on(request)` and call `request()` from any handler: focus moves to that widget once, after the screen next updates, and later updates leave focus where the person has since put it. Use it to land in the code field after a code is sent, to return to the button that opened a menu, or to put a screen reader on an error summary. `focused(true)` is unchanged and still suits a widget that should always hold focus.

It works on every backend: `focus()` on the web (text and containers get `tabindex="-1"` so they can take it), the focus ring in the terminal, `grab_focus` on GTK, first responder on macOS and iOS, `SetFocus` on Windows and `requestFocus` on Android. Where a platform has no keyboard focus for a widget, iOS and Android move the VoiceOver or TalkBack cursor instead, and macOS and Windows leave focus alone. On macOS, Windows, iOS and Android the widget does not hear a `Focus` event for a requested move.

Renderer authors: `NativeProps` gains `focus_request`. `NativeSurface` sends it only with the commit that makes a new request, so a backend focuses `MutationList::focus_target()` after applying a batch and keeps no state.

- **Gestures on a view.** A view can follow a finger. `gesture(Gesture::tap())`, `pan`, `long_press`, `pinch`, `rotation`, and `fling` recognize the pointer in one arena shared by the Android widget backend and Linux. `simultaneous`, `exclusive`, and `race` compose recognizers the way a pinch and a rotation share one gesture, or a pan wins over a tap. A drag that wins claims the pointer so the control underneath does not also click. A tap does not, so a button still presses. iOS, macOS, Windows, the web, the terminal, and the generated Swift and Kotlin renderers still deliver presses and clicks only. _Owner:_ Ifiok Jr. · _Introduced in:_ [955a1bf](https://github.com/leptoskit/leptoskit/commit/955a1bf7d00666992a8ccd52032131c7ae97cca1) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### A field's label focuses it on the web

_Owner:_ Ifiok Jr. · _Introduced in:_ [0170294](https://github.com/leptoskit/leptoskit/commit/0170294ffef2da84f21c303fb7859fc8eec160e8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A `Text` that names a field through `aria_labelled_by` now renders as `<label for="…">` on the web, so a click on the label focuses a `TextInput`, `PasswordInput`, `TextArea` or `Slider` and toggles a `Checkbox`, `Switch` or `Radio`, with no handler and no script. It applies when the field has an `id`, is named by exactly one plain `Text`, and no other field is named after the same text. `leptoskit_aria::Field` and `leptoskit::form` already build this shape. The markup for such a text changes from `<span>` to `<label>`; its styles and its `id` stay the same.

On Android, the label's view gets `labelFor`, so TalkBack knows which field it names. Other platforms are unchanged: clicking a label is not a convention there, and the field already carries the label's text as its name.

#### Responsive HTML emails with `leptoskit_email`

_Owner:_ Ifiok Jr. · _Introduced in:_ [a1483bc](https://github.com/leptoskit/leptoskit/commit/a1483bc734b5615aa5f878d221eeb9d7989959ea)

Adds a new `leptoskit_email` crate (re-exported as `leptoskit::email` behind the `email` feature) modeled on React Email for building responsive, cross-client HTML emails with automatic plain-text fallbacks:

- **Components**: `Html`, `Head`, `Font`, `Style`, `Preview`, `Body`, `Container`, `Section`, `Row`, `Column`, `Heading`, `Text`, `Button`, `Link`, `Img`, `Hr`, `CodeInline`, `CodeBlock`, `Markdown`, `Badge`, `Callout`, `Span`, `Strong`, `Em`, `Br`, and `RawHtml`.
- **Pixel-based Tailwind CSS inlining**: static utilities compile directly into inline `style` attributes in pixels for Outlook compatibility, while `dark:`, `sm:`, `md:`, `max-sm:`, and `hover:` variants emit deduplicated stylesheet rules in `<head>`.
- **Cross-client hardening**: XHTML 1.0 Transitional DOCTYPE, Outlook VML/Office XML 96 DPI scaling, MSO ghost-table container widths, MSO hair-space button padding, Yahoo/AOL body table wrapping, Outlook/Klaviyo `<td>` padding splitting, and spam-filter-safe inbox preheader padding.
- **HTML + plain-text delivery in `leptoskit_auth`**: `Mail` now carries an optional `html` body; `SmtpMailer` sends RFC 2046 `multipart/alternative` messages (`text/plain` fallback + `text/html`), `WebhookMailer` includes `"html"` in its signed JSON payload, and `AuthBuilder::email_renderer` lets apps customize templates (defaulting to `DefaultEmailRenderer`).
- **Branded LeptosKit Cloud emails**: sign-in verification codes, organization invitations, and account security notifications sent from LeptosKit Cloud now use `leptoskit_email` in the cloud console's paper-and-ink palette with dark mode support, mobile responsiveness, and plain-text fallbacks.

#### Open links in a new tab, save them, or open them natively

_Owner:_ Ifiok Jr. · _Introduced in:_ [e5e6912](https://github.com/leptoskit/leptoskit/commit/e5e6912ebad6fcc21582314d0aa6355cca54c554) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A `Pressable` link can now say where it opens and whether it is a download.

```rust
Pressable("Open the admin")
	.href("https://admin.example.com/")
	.target(LinkTarget::NewTab)
	.child(Text("Open the admin ↗"));

Pressable("Export").href("/people/7/export").download("person-7.json");
```

On the web, `LinkTarget::NewTab` renders `target="_blank" rel="noopener noreferrer"` and tells screen reader users the link opens in a new tab. `download(name)` renders `<a href download>`, so the browser saves the file under that name. A name that is not one plain file name is ignored.

Native apps used to ignore `href`. With the new `links` feature, pressing a link that has no `on_press` handler opens an absolute HTTP(S), `mailto:`, `tel:` or `sms:` link outside the app, through `leptoskit_plugin_linking`: directly on macOS, Windows and Linux, and through the host's `linking` plugin in a Wasm guest on iOS and Android. A link with a handler, a relative link and a disabled link behave as before.

- **Person attributes, segments, and send to everyone.** The service keeps a registry of the people it knows — registered when the app's server sets their attributes, when they subscribe to a topic, set a category preference, or enroll a push endpoint, and backfilled from those tables by the migration; a person named only in a recipients send is never registered. The app's server describes people with `set_person_attributes` (batch, ≤1,000 people, idempotent; keys `a-z0-9_` ≤64 bytes, values ≤256 bytes, ≤50 attributes per person with cap-skipping counted; `person_attributes` reads back; `forget_person` removes the person from the registry with their attributes and topic subscriptions, keeping their inbox) — app-only by design, so a segment can't be forged from the client side. The condition grammar extends FCM's with `user.<key> == 'v'`, `!=`, `in ['a','b']`, `has(user.<key>)`, and finite-number `<`, `<=`, `>`, `>=` (true only when both sides parse as finite numbers; `NaN`/`inf` literals refused), mixing freely with `'t' in topics` under `&&`/`||`/`!`/parens with byte-offset errors and bounds (≤5 topics, ≤10 attribute predicates, depth ≤8, ≤1 KiB); an absent attribute answers false to every predicate, and the everyone-in-disguise refusal now checks topics _and_ attributes. `SendTarget::Everyone` reaches every registered person, and a condition no longer needs to be anchored on a topic: one that structurally requires a topic still fans out over the topic index, while an attribute-anchored one (and everyone) fans out over the registry — same batched, cursor-advancing, idempotent fanout job, same opt-out/visibility/push/live behaviour, `validate_only` counting every target. SQLite and Postgres migrations add `persons` and `person_attributes` with the registry backfill. _Owner:_ Ifiok Jr. · _Introduced in:_ [644b0a3](https://github.com/leptoskit/leptoskit/commit/644b0a354e16352b37cfb3c78934d5c4e5b76a6e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_notifications`, the first-party notifications service: an app's server sends idempotently to explicit user ids, and each recipient gets one durable inbox row in the service's own database — scheduled visibility with cancel-before-due, expiry, category opt-outs enforced at send and at visibility, and per-person read and dismissed state shared across devices, read through bounded, live-paginated queries on every platform the app's screens run.** Time reaches open screens: every send enqueues a wake job when it becomes visible and at its expiry, so a scheduled item appears and an expired one leaves a watching screen without any other write; preference changes update open inboxes the same way. An accepted send answers its stored outcome forever, however the clock moves on, and a known zero-fanout send cancels idempotently. Delivery is authenticated inbox retrieval while the app runs; OS background push (APNs, FCM, Web Push) and device enrollment are not part of this change. The `leptoskit` facade re-exports the shared types behind a `notifications` feature, and the guide is under Services. _Owner:_ Ifiok Jr. · _Introduced in:_ [b782f13](https://github.com/leptoskit/leptoskit/commit/b782f1372a8b11ae1338a003c937282609188021) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Audience partitioning by topics and conditions, with a durable batched fanout.** A send can now target `SendTarget::Topic` or `SendTarget::Condition` beside today's `SendTarget::Recipients`: the app's server subscribes people to per-person topics in idempotent batches (`subscribe_to_topic`/`unsubscribe_from_topic`, at most 1,000 people per call; a person holds at most 500 topics, and a full person is skipped and counted rather than refusing the batch), and a person may subscribe themselves (`subscribe`, `unsubscribe`, `my_topics`, live and paginated) to the topics the operator opened in `LEPTOSKIT_NOTIFICATIONS_OPEN_TOPICS` — patterns like `news.*`, nothing open by default, and the person always read from the forwarded identity. Conditions use FCM's grammar verbatim (`'a' in topics && ('b' in topics || !('c' in topics))`), validated on both sides with byte-offset errors, FCM's bounds (≤5 topics, depth ≤8, ≤1 KiB), and unanchored conditions — ones true for a person holding no topics — refused, since there is no everyone audience. A topic or condition send answers `fanning_out` immediately and a job walks the audience in 500-person batches — one transaction per batch for the inbox rows, push deliveries, and the stored cursor, unique per send and person so a crashed or replayed batch never duplicates, the audience snapshotted as the fanout reaches each person. `send_status` answers the state and counts; `validate_only` counts the audience without writing; `cancel` stops a fanout mid-walk and cancels the rows written so far. SQLite and Postgres migrations add the `topic_subscriptions` table, the fanout bookkeeping on `sends`, and the per-send-per-person uniqueness on `notifications` (existing rows backfilled). Breaking: `Send` and `check_send` take the target — `recipients: vec![…]` becomes `target: SendTarget::Recipients(vec![…])` — and `SendResult` gains `state` and `targeted`. _Owner:_ Ifiok Jr. · _Introduced in:_ [ed7b1e7](https://github.com/leptoskit/leptoskit/commit/ed7b1e77bb3ac93482b58819cdad9df80fdaa166) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Modal and Popover show content above the screen

_Owner:_ Ifiok Jr. · _Introduced in:_ [08a70cb](https://github.com/leptoskit/leptoskit/commit/08a70cb0dbd8a153b2b8eb285099920fb6d2252c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`Modal(open)` blocks the screen until it is answered, and `Popover(anchor, open)` hangs from the element with that `id`. Both stay in the tree while closed. `.on_dismiss(...)` hears Escape and a press outside as a request to close, and the overlay closes when the next build says so. `.initial_focus(id)` names what takes focus on opening, and `.placement(Placement::BelowEnd)` picks a popover's side. In `view!` they are `<Modal open=…>` and `<Popover anchor=… open=…>`.

On the web a `Modal` is a `<dialog>` opened with `showModal()` and a `Popover` uses the `popover` attribute, so the browser supplies the top layer, the inert page, the focus trap and focus restore. The terminal draws overlays last, keeps Tab inside an open modal, and gives focus back on close.

macOS, iOS, Android, Linux and Windows draw an overlay as a layer in the right place for now. Nothing asks to dismiss it there, focus is not moved or kept inside, and a parent that clips or scrolls cuts it off.

For backend authors: `NativeKind` gains `Modal` and `Popover`, `NativeEvent` gains `Dismiss`, and `NativeProps` gains `overlay`. A backend that returns `true` from the new `NativeBackend::presents_overlays` is told the real kinds and given open overlays' frames in viewport coordinates. Every other backend is given a `View` with a frame relative to its parent. The guest event ABI gains kind 9 (dismiss), and the bridge event codes gain 10.

#### Add platform targeting and capability queries

_Owner:_ Ifiok Jr. · _Introduced in:_ [fee46c0](https://github.com/leptoskit/leptoskit/commit/fee46c0e80a311139a43d5b33ea3f559aae84df6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit::target` adds a shared runtime and compile-time platform API (`TargetPlatform`, `PlatformFamily`, `PlatformSwitch`, `PlatformCapabilities`, `Capability`, `CapabilitySupport`, `with_platform`, and `on_ios` / `on_android` / `on_mobile` / `on_macos` / `on_windows` / `on_linux` / `on_desktop` / `on_apple` / `on_web` / `on_extension` / `on_watch`) so universal apps can cleanly opt into platform-specific features and test every platform branch from any host.

`leptoskit_build::platforms()` now also recognizes `harmonyos`, `wearos`, `watchos`, and `quest` alongside the existing platform features.

#### Screen state and queries survive a rebuild

_Owner:_ Ifiok Jr. · _Introduced in:_ [c7a85ef](https://github.com/leptoskit/leptoskit/commit/c7a85ef05c4a1a510f6136b444ad4a0c2ef1af5e) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

leptoskit builds a screen again whenever a signal it read changes. Two things broke under that: a `RwSignal::new(..)` inside a screen ran again with every rebuild, so a chosen filter or a typed field reset as soon as the screen redrew, and a `use_query` in a screen refetched in a loop, because the rebuild its data caused mounted the query again while the data already counted as stale.

- `leptoskit_native`: `remember(|| initial)` returns the same `RwSignal` on every build of the screen, told apart by its place in the source and by order. `remember_keyed(&key, || initial)` names the value by a key instead, for rows that move. A value is released once a whole build no longer reaches it, such as after navigating to another route. `guest::mount` keeps the values for native apps. In the browser, `web::screen(move || ..)` replaces `move || web::render(..)` and does the same. `ScreenState` is the store underneath, for hosts of their own. Both functions are in `leptoskit::prelude`, and the module is `leptoskit::remember`.
- `leptoskit_query`: a query mounted within two seconds of this client's last fetch of it takes that fetch's data or error instead of fetching again, like SWR's deduping interval. The window covers `RefetchOn::Always` and `retry_on_mount`, and not invalidation, `refetch()`, focus, reconnect, or intervals. Data from `set_query_data`, initial data, or hydration doesn't count as a fetch. Set it with `with_mount_dedupe` on `QueryDefaults`, `QueryOptions`, or `QueryObserverOptions`; `Duration::ZERO` gives TanStack's behaviour. `QueryOptions`, `QueryDefaults`, and `ResolvedQueryOptions` gain a `mount_dedupe` field, so code that builds them with struct literals needs it too.

An app with its own keyed store and a long stale time to work around this can switch to `remember` and drop both.

- **Set the browser tab's title.** `leptoskit_router::set_title("Plans · Admin")` names what the person is looking at. On the web it sets the document's title, so the tab and the history entry follow the screen as the person moves around without a page load. A server-rendered page still writes its first title in its own `<title>`. Native windows keep the title they were opened with for now, and on a phone it does nothing. _Owner:_ Ifiok Jr. · _Introduced in:_ [edcb32f](https://github.com/leptoskit/leptoskit/commit/edcb32f5b4424abc33d17a784c8afb896ea06a14) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Arrow keys move through tabs and radio cards

_Owner:_ Ifiok Jr. · _Introduced in:_ [bc7c851](https://github.com/leptoskit/leptoskit/commit/bc7c8510366147ca4e256b1a1f3896717f4c50d4) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_aria::Tabs` is now one stop for the Tab key. Only the selected tab is in the Tab order; Left and Right (Up and Down after `.orientation(Orientation::Vertical)`), Home and End move to another tab, select it, and take focus with it.

**Breaking:** the selection callback moved from each tab to the list. Write `tabs.list(move |index| …)` and `tabs.tab(index, label)` where you wrote `tabs.list()` and `tabs.tab(index, label, move |index| …)`. `Tabs` no longer implements `PartialEq`.

`leptoskit_aria::RadioGroup` is new: a choice of one option among several where each option shows any content, such as a card. `RadioGroup::new(id, labels, selected).option(index, content).on_change(…)` becomes an element with `Element::from`. Options carry the `radio` role, their checked state and their position; the group is one Tab stop, and the arrow keys, Home and End move, choose and take focus along.

The arrow keys work on the web and in the terminal. macOS, iOS, Android, Windows and GTK do not deliver key presses to the app yet, so every tab and option stays reachable with Tab there, as before.

`leptoskit_testing::WidgetTester::press_key(finder, key)` presses a key on a widget and bubbles it to the nearest `on_key` handler.

#### Scroll an element into view with `Reveal`

_Owner:_ Ifiok Jr. · _Introduced in:_ [6aef48a](https://github.com/leptoskit/leptoskit/commit/6aef48a580ac38f8dc06b281c49c9036faf04151) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A screen can now bring one element into view without knowing where layout put it. Create a `Reveal`, give it to the element with `reveal_on(&reveal, ScrollAlign::Nearest)`, and call `reveal.request()` from any handler. Each request scrolls once, after the next update, and the person scrolls freely afterwards. `ScrollAlign` is `Start`, `Center`, `End` or `Nearest`, and `Nearest` does nothing when the element is already in view.

On the web this is the browser's `scrollIntoView`, smooth unless the person asked for reduced motion. In native apps the surface works out the offset from layout and scrolls the nearest `ScrollView` around the element. Only that one view scrolls, and an element outside any `ScrollView` is left alone.

The GTK, Windows, AppKit and UIKit backend crates now apply `scroll_offset`, which they ignored before, so `Reveal` and `VirtualList`'s programmatic scrolling work in the generated Windows and Linux apps. GTK, Windows and AppKit jump to the offset; UIKit animates when asked. The terminal and HarmonyOS still don't scroll from code.

`NativeProps` gains a `reveal` field, which the surface answers itself and never sends to a backend.

#### Service workers and stronger extension messaging

_Owner:_ Ifiok Jr. · _Introduced in:_ [363ebad](https://github.com/leptoskit/leptoskit/commit/363ebadd2effe51d9b954c31ab0b6bcbfdc46ab8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Web apps can enable the `service-worker` feature to register a worker script, exchange messages, describe caching strategies, open Cache Storage, and manage Web Push subscriptions. Calls return `Unavailable` outside a secure browser context.

Browser extensions gain long-lived `runtime::connect` ports (with `Background::on_connect`), storage `clear` / `keys` / `get_bytes_in_use`, and permissions `get_all` / `on_added` / `on_removed`. The generated background worker keeps ports alive so the wasm side can post and disconnect by id.

#### Serve streams from a server that has no database

_Owner:_ Ifiok Jr. · _Introduced in:_ [f7bf762](https://github.com/leptoskit/leptoskit/commit/f7bf762393787df34f5c07c85f9741e6cf6be5e9) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

A `#[rpc::stream]` used to need the full live server, which reads a database's change log, so a service with something to stream and no database could not serve one.

- **`rpc::StreamCx`** is a new context for a stream's body. It holds who is calling (`get`, `require`, `signed_in`, `identity`) and no database. A stream that takes it runs on any live server. A stream that reads the database keeps `rpc::QueryCx`.
- **`rpc::server::LiveStreams`** serves streams alone, on the same routes as `Live` (the WebSocket, its server-sent events, and their frame posts) with the same limits. It takes `identify`, `origin`, `for_service`, `rpc_config`, `stall_timeout`, and `drain`. `Live::streams_only()` returns one too. A query, mutation, action, or channel sent to it is answered with a `501` that says why.
- **`live-streams`** is a new feature of `leptoskit_rpc` (`rpc-live-streams` through `leptoskit`). It needs no database driver and opens no connection. `live` now includes it.

Nothing changes for a client: `use_stream` reads either server.

Things to know when upgrading:

- A stream with no context argument no longer requires a database driver in the build. It needs `live-streams` or a driver, and `rpc::cx()` inside it works only where the server has a database.
- `StreamOperation::pump` and `StreamRegistration::open` now take the hidden `rpc::server::StreamOpen` in place of a `QueryCx`. Code generated by `#[rpc::stream]` follows by itself; a registration built by hand needs the new type.
- `LiveStreams` keeps an identity until its lease expires or the connection ends. It can't watch the rows a lease reads, because it has no change log.

#### TextArea: a field for several lines of text

_Owner:_ Ifiok Jr. · _Introduced in:_ [ce9d470](https://github.com/leptoskit/leptoskit/commit/ce9d470863cd327cdd87a36a12738c0fd356986c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`TextArea()` is a new component, with its own `NativeKind::TextArea`, for notes, comments and messages. Enter adds a line instead of submitting, long lines wrap, and the field scrolls its own content. It is controlled like `TextInput`: `on_change` receives the proposed text with lines separated by `\n`, and `placeholder`, `read_only`, `max_length`, `capitalize`, `autocorrect` and `autocomplete` apply. It never raises `Submit`.

The web renders a `<textarea>`; macOS an `NSTextView` in an `NSScrollView`; iOS a `UITextView`; Android a multi-line `EditText`; Linux a `gtk::TextView` in a `gtk::ScrolledWindow`; Windows a multi-line `EDIT` control; the terminal a wrapping editor with line-wise arrow keys. The Swift and Kotlin renderers that generated apps use draw it too. GTK and Windows show no placeholder, and HarmonyOS and the watch surfaces do not draw the component.

`aria_multiline(true)` on a `TextInput` or `PasswordInput` now fails validation, because a single-line field that calls itself multi-line misreports itself to assistive technology. Use `TextArea` instead.

- **Typed text-input hints.** `TextInput` now carries the keyboard and text-editing hints that hand-written JavaScript used to provide, so every interface stays in leptoskit's own Wasm tree: `keyboard` (Text, Email, Number, Decimal, Phone, Url, Search), `read_only`, `max_length`, `capitalize` (None, Words, Sentences, Characters), `autocorrect`, and `submit_label` (Done, Go, Next, Search, Send). Each platform maps them to its own controls: the web to `type`, `inputmode`, `readonly`, `maxlength`, `autocapitalize`, `autocorrect`, `spellcheck`, and `enterkeyhint`; iOS to `keyboardType`, `autocapitalizationType`, `autocorrectionType`, `spellCheckingType`, and `returnKeyType`; Android to `inputType`, `imeOptions`, `InputFilter.LengthFilter`, and a cleared key listener for read-only fields; GTK to `set_input_purpose`, `set_editable`, `set_max_length`, and `InputHints`; macOS to `isEditable` and delegate truncation plus the field editor's correction and spell checking; Windows to `EM_SETREADONLY` and `EM_LIMITTEXT`. `read_only` implies `aria-readonly`. The Swift and Kotlin bridge renderers and the terminal backend honour the same props. _Owner:_ Ifiok Jr. · _Introduced in:_ [6d42b06](https://github.com/leptoskit/leptoskit/commit/6d42b068273560b572fa4c7f5f4475b33a03563b) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Ding-inspired toast pills.** Status toasts arrive as a 44px shape, spring open into a pill, morph in place when a newer message arrives, and shrink before they leave — the same phase model and spring tunings as [Ding](https://github.com/YusufCeng1z/ding). Hold a `Toaster`, call `success` / `error` / `warning` / `info` / `loading`, rebuild from `toaster.state()`, and advance phases with `poll`. `ToastViewport` draws the stack from shared builders, so every backend that already draws `View`, `Text`, `Button`, and `Vector` can show a toast. _Owner:_ Ifiok Jr. · _Introduced in:_ [ab77e98](https://github.com/leptoskit/leptoskit/commit/ab77e9807ae2c781c3d7a80ff5e00c270cfac4b6) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Add `use_clock`, a clock that advances by itself

_Owner:_ Ifiok Jr. · _Introduced in:_ [95d9169](https://github.com/leptoskit/leptoskit/commit/95d9169b4306a60430916d2d39ab8d4f4afe6785) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

`leptoskit_use::use_clock(interval)` returns a `Clock` signal holding the time since it was called, updated about once per `interval` on the platform's own timer: `setTimeout` in the browser, the timer plugin in a native app, and tokio or a timer thread elsewhere. Pass it to `use_timeout_fn`, `use_interval_fn`, `signal_debounced` and the other hooks that take a clock, or read it in a `Text` closure for a countdown. Until now a host had to advance a clock signal itself.

The time is measured from the wall clock and never goes back, so a tab that slept catches up in one step. The timer stops when the owner the clock was made under is cleaned up.

It is behind a new `clock` feature, because it is the one hook in `leptoskit_use` that needs a task executor and depends on `leptoskit_query`. In `leptoskit`, the `clock` feature turns on `use` and `query` too.

#### The camera is off while the app is out of sight

_Owner:_ Ifiok Jr. · _Introduced in:_ [4d0921b](https://github.com/leptoskit/leptoskit/commit/4d0921b29b073143d13c18226ecee964b02ba06a)

On iOS and Android, an `xr` session on a phone now uses the camera and the sensors only while the app is on screen. Before, an app could open the camera from behind another app, such as behind Settings when the person allowed it there, and kept it open when they switched away. A session is suspended when the app leaves the screen and runs again, with the configuration it was last given, when it comes back. A session started or changed out of sight opens nothing until then, and the call answers with the features it got. A permission dialog over the app, the app switcher, and split screen suspend nothing. Headset sessions are left to their own runtime.

On Android phones without ARCore, a session whose camera another app took closes it, goes on without the picture, and opens it again when it can.

Apps can follow the same signal. `leptoskit::lifecycle::app_state` answers `AppState::Active`, `Inactive`, or `Background`, and `app_state_change(from)` waits for it to be something else, on iOS, Android, and in the browser, where it follows `document.visibilityState`. Other platforms, and apps built before this, answer `Unavailable`.

On Android, `next_frame` no longer resolves while the app is out of sight; the wait lasts until it is back, as it already did on iOS and in a browser.

For hosts, the bridge adds `lk_app_enable_lifecycle` and `lk_guest_set_lifecycle`; `AppContext::lifecycle` gives Rust plugins the app's state. For backends, `leptoskit_xr` adds `Backend::{pause, resume}`, `CameraSource::running`, and `XrRuntime::{with_lifecycle, sync_lifecycle, settled}`, each with a default or beside what was there.

### Fixes

- **Over the air updates get their own section.** The home page and README now lead with one component tree and real native widgets. Over-the-air updates have their own section, describing code push for installed native apps and which generated hosts install releases. _Owner:_ Ifiok Jr. · _Introduced in:_ [8a98548](https://github.com/leptoskit/leptoskit/commit/8a98548690f1654a63c9b6adffe8b603ba3bbfb5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Check independent consumers before crate publication

_Owner:_ Ifiok Jr. · _Introduced in:_ [b6a1990](https://github.com/leptoskit/leptoskit/commit/b6a1990a574a7c077e4f31d408550ae64045a016) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

Compile eight separate browser, guest, server and auth feature combinations from the actual Cargo package payloads before publication. Require complete package resolution and reject server features in client builds. Retain per-consumer build logs and exact archive and lockfile hashes; failed or incomplete runs produce no successful acceptance report.

Reject archive paths and directory names that alias by case on every host, so Linux validation also catches archives that cannot extract on a case-insensitive filesystem.

Run validation during release dry runs without publisher credentials. Before upload, require freshly prepared archives to match the hashes from the successful consumer run on the same revision.

- **Fix the platform module guide's path from the source root.** The creating-an-app guide now uses `components/heading` for a module in `src/components/heading.rs`, matching `platform_module!`'s source-root-relative paths. The generated application's end-to-end test uses the same corrected declaration and still verifies adding and removing a platform override. _Owner:_ Ifiok Jr. · _Introduced in:_ [d9a66d1](https://github.com/leptoskit/leptoskit/commit/d9a66d1e73141c14be24d3e57bcd4f1cf600bdca) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_background_task` for named OS background-task register/unregister/status/complete (`BGTaskScheduler` / `WorkManager`), distinct from `leptoskit_plugin_background` AppService keep-alive.** Guaranteed cadence and suspended Wasm execution remain later scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [d5f4657](https://github.com/leptoskit/leptoskit/commit/d5f4657d76a38bde21d61af21eff755964a6ac13) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_calendar` for calendar permission, listing calendars (max 64), and creating or reading bounded events on iOS and Android.** Desktop and browser hosts report unavailable. _Owner:_ Ifiok Jr. · _Introduced in:_ [7b07d8f](https://github.com/leptoskit/leptoskit/commit/7b07d8f5999a34ede92c671fbe1c524dd49b7313) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_contacts` for contacts permission, system pick-one, and a bounded query (max 32) on iOS and Android.** Desktop and browser hosts report unavailable. _Owner:_ Ifiok Jr. · _Introduced in:_ [3820e86](https://github.com/leptoskit/leptoskit/commit/3820e86dfca1283e2ed1f36e4a34befdfc03a564) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_device_motion` for fused attitude, user acceleration, and rotation-rate readings on iOS, Android, and the browser.** Desktop hosts report unavailable. _Owner:_ Ifiok Jr. · _Introduced in:_ [dda0a88](https://github.com/leptoskit/leptoskit/commit/dda0a88a43b312383c51c7b0c1f46cdad7005e05) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_live_photo` with create/start/stop/status/release and a `LivePhoto` surface bound by session id (`PHLivePhotoView`).** Android and browser remain Unavailable; editing remains later scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [13da9d6](https://github.com/leptoskit/leptoskit/commit/13da9d61f3252c056816f1da31516fd4e5040f9c) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_maps` with create/camera/markers/status/release and a `Map` surface bound by session id (MapKit / Google Maps).** User location and shapes remain later scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [10ddb6f](https://github.com/leptoskit/leptoskit/commit/10ddb6fef86dc107d73054a9e2f2542f6e922da8) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_media_library` for bounded photo-library permission, asset listing, and saving an app-owned file into the system library.** Change observation remains later scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [5e5b6cd](https://github.com/leptoskit/leptoskit/commit/5e5b6cd704fae36b0331982beb725e9a61d1a1e5) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_print` for HTML and PDF URI print dialogs on iOS, Android, and macOS.** Completion means the dialog finished or the platform accepted a job, never that paper left a printer. _Owner:_ Ifiok Jr. · _Introduced in:_ [47c9196](https://github.com/leptoskit/leptoskit/commit/47c9196669b4cabf82c712a83d94f2adeb8eb3dd) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)
- **Add `leptoskit_plugin_video_thumbnails` to extract one JPEG frame from an app-owned video URI at a time offset (`AVAssetImageGenerator` / `MediaMetadataRetriever`).** Multi-frame extraction remains later scope. _Owner:_ Ifiok Jr. · _Introduced in:_ [88c385c](https://github.com/leptoskit/leptoskit/commit/88c385c35553dfab40a5e0270b848bd2805f2367) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

#### Keep focus across web rebuilds and inside modals

_Owner:_ Ifiok Jr. · _Introduced in:_ [a1dd169](https://github.com/leptoskit/leptoskit/commit/a1dd169266d9fc0c2bc17705cdcc0afe846fb584) · _Last updated in:_ [0345a2b](https://github.com/leptoskit/leptoskit/commit/0345a2ba9c6a078d0c676584c2142cbab8ce1d89)

On the web, a screen that rebuilt replaced every landmark (`main`, `nav`, `header`, `footer`, `aside`, `article`, `section`, `search`), every heading, list, paragraph and label with a new element, instead of updating the one already there. Anything inside went with it: a text field lost its focus and its selection, and a person typing was dropped back to the top of the page.

Those elements now update in place, as `div` and `span` always did, so focus stays where it was after any rebuild.

A rebuild also no longer takes a node's `id`, `role`, `aria-*` and `tabindex` attributes off and puts them back: it sets the ones whose value changed and removes the ones that are gone. Before, a focused element that is only focusable through `tabindex`, such as a dialog's heading, lost focus to the page on every rebuild.

A `Modal` on the web now wraps Tab: past its last control focus comes back to its first, and Shift+Tab past its first goes to its last, instead of leaving the page for the browser's toolbar.

## [0.3.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.3.0) (2026-11-06)

### Breaking changes

#### leptoskit: the one dependency

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #429](https://github.com/leptoskit/leptoskit/pull/429)

`leptoskit` is the crate an app depends on. It re-exports the components, Tailwind styles, layout engine, renderer, and Wasm runtime, with one feature per optional part, so an app names `leptoskit` alone and never keeps the versions of its parts in step by hand.

Pick how the interface runs: `web` with `csr`, `hydrate`, `ssr`, or `islands` renders through leptos, and a backend feature (`macos`, `ios`, `android`, `linux`, `windows`, or `tui`) commits the same tree as real widgets or as terminal cells. `server` adds the Axum toolkit, and `analytics` beside it keeps request and browser measurements. Everything else is opt-in: `rpc`, `query`, `form`, `aria`, `table`, `virtual`, `l10n`, `rive`, `db` with `db-postgres` or `db-sqlite`, `auth` (passwords, passkeys, and providers through their own `auth-*` features), `idp`, `extension`, `codepush`, and `devtools`. `leptoskit::secrets` reads values that Monosecret, the default secret manager, or a trusted host supplies.

### Features

- **Theme tokens in leptoskit.toml and deeper CSS var().** `[theme.colors]` and `[theme.lengths]` in `leptoskit.toml` name design tokens that `Theme::install_maps` loads into the process-wide Theme map. Arbitrary color and length utilities accept `var(--name)`, one nested `var()` fallback, and `/opacity` on color vars. The web adapter prepends `Theme::css()` so the browser sees the same `:root` custom properties native resolves through Theme. Tailwind `@theme` / `tailwind.config` files remain unsupported. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #538](https://github.com/leptoskit/leptoskit/pull/538)

### Fixes

- **Correct README claims about generated renderers, accessibility, runtime plugin registration, password screens, RPC macros, and interpreter updates.** Share crate summaries with Rust documentation and derive MSRV badges from Cargo through MDT templates, with a documentation drift check. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #515](https://github.com/leptoskit/leptoskit/pull/515)
