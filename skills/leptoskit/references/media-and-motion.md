# Animations, Motion, Toasts, Media, 3D, XR, Games & Gestures

## Animations & transitions (`leptoskit::native::animation`)

- **Tailwind transitions & keyframes:** `transition`, `transition-all`, `transition-opacity`, `transition-transform`, `transition-colors`, `duration-*`, `delay-*`, `ease-*` (including `ease-[cubic-bezier(...)]`), `animate-spin`, `animate-ping`, `animate-pulse`, `animate-bounce`, `starting:*`.
- **Typed builder hooks:** `.transition(...)`, `.entering(...)`, `.exiting(...)`, `.layout_transition(...)`.
- **Best practice:** Change the target value once (or toggle `Show`); the platform compositor runs the animation (CSS/WAAPI on web, Core Animation on iOS/macOS, Android animators). Never step animations from a guest timer.
- **Platform notes:** Web does not run `exiting` or `layout_transition` yet; Windows, Linux, terminal, and HarmonyOS jump straight to resting values.

## Motion (`leptoskit::prelude::{Motion, Pose, Spring, Inset}`)

- Attach `.motion(Motion::enter(Pose::new().y(24.0).opacity(0.0)).spring(Spring::GENTLE))` and `.stagger(...)` directly on elements; compiles to zero-JS CSS animations on the web while native platforms render cleanly at rest.

## Toasts (`leptoskit::prelude::{Toaster, ToastViewport, WithToasts}`)

- Ding-inspired morphing toast pills built directly into `leptoskit_native` (`Toaster::success/error/warning/info/loading`, `ToastViewport`, `WithToasts`) with spring physics on platforms with compositor animations and clean resting display elsewhere.
- After every `success`/`update`/`dismiss`/`act`, loop `while let Some(wait) = toaster.poll_at(now) { sleep(wait).await }` with `leptoskit::query::{now_ms, sleep}` (feature `query`); without it a toast never opens or leaves. Chain `.on_hover(…)` on `ToastViewport` to call `pause_at(None, now)` / `resume(None)`, so a toast stays while the pointer is on it. `Toaster::poll(Instant)` is for hosts only: `Instant::now()` panics in Wasm.

## Rive vector animations (`leptoskit_rive`)

- Enable `leptoskit/rive`, load `.riv` bytes once via `Asset::new(include_bytes!(...))?`, and render with `Rive(playback)`.
- Renders across web, macOS, iOS, Android, Linux, Windows, and experimental HarmonyOS (unsupported in terminal).
- Native playback supports vector scenes only (native text, images, layout, scripts, audio, and view models inside `.riv` files are rejected).

## 3D scenes (`Scene3d` / `leptoskit_3d`)

- Enable `leptoskit/3d` (`leptoskit::scene3d`) and bundle `.glb` / glTF models (with PNG/JPEG textures, skins, morph targets, and animations) in `assets/`.
- Renders on GPU via WebGPU/WebGL2 (web), Metal (iOS/macOS), and OpenGL ES or Vulkan (Android). Windows/Linux leave an empty box, terminal draws a placeholder, HarmonyOS errors, watch refuses.
- Read normalized primary-pointer input via `Scene::next_pointer`.

## Augmented & virtual reality (`leptoskit_xr` — experimental)

- World tracking via ARKit (iOS), ARCore / Camera2 (Android), WebXR (browser), OpenXR (Meta Quest & desktop headsets), rotation-sensor fallback, and recorded playback.
- Enable `depth-model` in `[native.plugin-options.xr]` for `leptoskit_depth` monocular depth occlusion on phones without LiDAR / ARCore Depth API.
- On Meta Quest, panel apps can enter immersive 3D sessions with `Xr::new()?.start(SessionConfig::new(Mode::ImmersiveAr))` and `session.present(Some(scene_id))`.

## Audio, video, camera, maps & canvas

| Capability                   | Surface / Plugin                          | Platform coverage                                                                            |
| ---------------------------- | ----------------------------------------- | -------------------------------------------------------------------------------------------- |
| Polyphonic audio mixer       | `audio` (`leptoskit_plugin_audio`)        | iOS, Android, macOS, Linux, Windows, Web Audio (no HarmonyOS; no recording)                  |
| Continuous background mic    | `recorder` (`leptoskit_plugin_recorder`)  | iOS (`AVAudioEngine`) & Android (`AudioRecord` + foreground service); AAC-LC `.m4a` segments |
| Video playback               | `Video(player_id)` + `video` plugin       | iOS/macOS (`AVPlayer`), Android (Media3), Web (`<video>`)                                    |
| Live camera preview & stills | `Camera(session_id)` + `camera` plugin    | iOS/macOS (`AVCaptureSession`), Android (CameraX), Web (`getUserMedia`)                      |
| Native maps                  | `Map(session_id)` + `maps` plugin         | iOS/macOS (MapKit), Android (Google Maps; supply API key)                                    |
| Live Photos                  | `LivePhoto(session_id)` + `live-photo`    | iOS/macOS (`PHLivePhotoView`) only                                                           |
| Rich canvas text & ink       | `CanvistEditor(id)` + `leptoskit_canvist` | Experimental, web only (`ink` feature adds inline drawing sheets)                            |

## Game host (`leptoskit_game` / `lk game`)

- Write gameplay loops in Rust rendered over `wgpu` (with CPU software fallback when no GPU adapter exists), overlaid with standard leptoskit builder menus (`View`, `Text`, `Button`). Text over a window follows its size, line-height, and alignment classes in one typeface and weight; `GameWindow::font(include_bytes!("face.ttf"))?` brings your own.
- **In real time:** build a `GameApp` (ECS world plus systems; put movement in `Stage::FixedUpdate`), then run it with `GameWindow::new(app).hud(|world| …).run()` (feature `game-window`; macOS, Windows, Linux) or `GameCanvas::new(app).attach(canvas).await?` (features `game` and `web`; WebGPU, falling back to WebGL2, with the interface in the page's DOM). The window calls `hud` every frame: wrap parts that seldom change in `Element::memo(values_they_show, || …)`. See `game/carousel`.
- **People:** add `CharacterPlugin` and spawn `(Transform3d, Mesh3d, Character::new(&body, &motions).playing("stand"))`, with `Body::new(&model)?` and `Motions::new().with(&body, &Motion::new("walk").clip("Take").between(5.0, 6.2))?` shared through `Arc`s. Move the `Transform3d` yourself in `Stage::FixedUpdate` and call `character.play("walk")` on every step; steps follow the distance moved. Feet stay on slopes and steps made of `Collider`s, or on a model with `MeshCollider::new(Arc::new(TriangleMesh::new(model.pieces().filter(|piece| piece.node().starts_with("ground")))?))`, once the clip is labelled: in the tool that prepares the model, `Asset::label_clip(&file, "Take", &body.find_contacts("Take")?)?` returns the new file. `character.feet()` says how far each foot slides. `character.set_face("mouthSmileLeft", 0.25, 0.5)` eases a morph target to a weight over seconds, on top of the clip; models with `eyeBlinkLeft` and `eyeBlinkRight` blink on their own (`_L` and `_R` work too). `character.say(&line)` moves the lips, jaw, and brows with a recording: `line` is an `Arc` of `Speech::new(&voice, &letters)`, made once, and a `Letter` is one character with the seconds at which it starts and ends. The model needs `jawOpen`. `character.look_at(boy)` turns the eyes, the head, and the chest to someone, and lids follow the eyes with `eyeLookDownLeft`, `eyeLookUpLeft`, and the same on the right. `character.reach_for(Hand::Left, Touch::on(basket, "side_l"))` lays a palm on a point, an entity, a named part, or `Touch::on_bone(boy, "upperarm_l").above(0.03)`, and keeps it there while you move the thing; `character.hand(Hand::Left)` is `Reaching`, `There`, or `OutOfReach(metres)`, and `let_go` ends it. The hand is flat; `.relaxed()` rests on the fingertips, and `.grip(0.012)` closes around a bar of that radius, whose middle is then the place. `character.hold(Hand::Right, Touch::at(mango).facing(Vec3::Y).grip(0.025))` keeps a thing in the hand from then on, best once `hand` is `There` or when a clip has the hand on it; don't parent it to the character or copy a bone's place. `let_go` puts it down, or throws it when it has a `RigidBody::dynamic`. Someone who stands shifts their weight, breathes, and looks about on their own; `character.set_idle_motion(0.0)` stops that for a guard or the dead. `Animation3d` is for props.
- **Without a window:** implement `Game` and run `lk game build` / `lk game run` (see `game/lantern`). Desktop Linux, macOS, and Windows binary; renders final frame to PNG.
- **Parts of a model:** `Parts3d::default().with("lid", Part3d::from_rotation(turn))` beside a `Mesh3d` moves, turns, or hides (`Part3d::HIDDEN`) parts by their node names. `translation` and `rotation` are along the axes of the whole model, in metres, not the part's own. Change them in `Stage::Update` with `parts.part("lid")`. A name the model lacks is `Error::Part`.
- Read `RenderStats` from the world for CPU and GPU time, draws, and triangles. Lower `Render3dSettings::resolution` when the GPU is the slow part. Count each `RenderStats::gpu` once, by its `frame` number. No input mapping yet: send messages and work from buttons and listeners with a `GameSender` (`GameApp::sender`, `RunningGame::sender`), and read raw window events with `GameWindow::on_event`. To turn a camera with the mouse, call `capture()` on the world's `Pointer` when the player clicks and read `motion()` in a system; Escape and losing focus let go of it, and `is_captured()` says so. `post` is the short form when there is one game.

## Gesture arena (`leptoskit::prelude::Gesture`)

- Attach `.gesture(Gesture::pan()...)` (`tap`, `long_press`, `pan`, `pinch`, `rotation`, `fling`, `simultaneous`) in one competitive arena (winning drags cancel underlying button clicks).
- Active on the Android widget backend and Linux GTK backend; web, iOS, macOS, Windows, terminal, HarmonyOS, and generated Swift/Kotlin renderers currently deliver press/click events only.
