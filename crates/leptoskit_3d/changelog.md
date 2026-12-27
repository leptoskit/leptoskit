# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.5.3](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.3) (2026-12-27)

### Changed

- **No package-specific changes were recorded; `leptoskit_3d` was updated to 0.5.3 as part of group `release`.**

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-26)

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
