# 3D scenes

Use a 3D scene when your app shows models that move: a character that walks and waves, a product turning on a stand, creatures standing in a room seen through the camera. A `Scene3d` view shows a scene of glTF models, their animations, a light, and a camera, drawn on the GPU.

You describe the scene once, with ops: load a model, place it, play a clip. From then on the app's host animates it on the display's own clock. Your interface code never re-renders to move a model, and a scene that is still costs nothing.

Add `3d` to your app crate's `leptoskit` features, put your models in the app's `assets/` folder, and show a scene:

```rust
use leptoskit::prelude::*;
use leptoskit::scene3d::Light;
use leptoskit::scene3d::Op;
use leptoskit::scene3d::Play;
use leptoskit::scene3d::SceneId;
use leptoskit::scene3d::Transform;
use leptoskit::scene3d::client::ClientError;
use leptoskit::scene3d::client::Scene;

const TURNTABLE: SceneId = SceneId(1);

#[component]
fn Turntable() -> Element {
	View()
		.class("flex-col gap-4 p-6 w-full h-full")
		.child(Text("Turntable").class("text-2xl font-bold"))
		.child(
			Scene3d(TURNTABLE)
				.aria_label("A character turning on a stand")
				.class("w-full flex-1 rounded-2xl"),
		)
}

async fn start_turntable() -> Result<(), ClientError> {
	let scene = Scene::new(TURNTABLE);
	let model = scene.load("models/character.glb");
	let character = scene.spawn(model);
	scene.play(character, Play::new("spin"));
	scene.push(Op::SetCamera {
		transform: Transform::from_translation(0.0, 1.1, 3.6),
		fov_y: 0.75,
		near: 0.1,
		far: 50.0,
	});
	scene.push(Op::SetLight(Light::default()));
	scene.flush().await
}
```

`Scene3d` takes the scene's id. Give it a size with classes, like any `View`, and either an accessible label (assistive technology reads it as an image) or `aria_hidden=true` when it is decoration. `Scene` queues ops and hands back the ids it chose; `flush` sends them. The repository's `examples/scene3d` is this app, with its model.

## Changing a scene

Everything that changes a scene is an op, sent with the next `flush`:

| You want to                             | Call                                                                                        |
| --------------------------------------- | ------------------------------------------------------------------------------------------- |
| place, scale, or turn a model           | `set_transform(node, Transform::from_translation(x, y, z).with_yaw(radians))`               |
| glide a model somewhere                 | `ease_transform(node, Transform::from_translation(x, y, z), 0.4, Easing::Smooth)`           |
| play, crossfade, or stop a clip         | `play(node, Play::new("walk").fade(0.2))`, `.once()`, `.speed(1.5)`, `stop(node, fade)`     |
| ease a crossfade, or start a clip later | `play(node, Play::new("walk").fade(0.3).fade_easing(Easing::Smooth).phase(0.5))`            |
| show one of a model's variants          | `set_part_visible(node, "head_1", true)`, by the part's node name in the file               |
| change a face or a robe's shape         | `set_morph_weight(node, "smile", 1.0)`, by the morph target's name                          |
| turn a head or swing a leg yourself     | `set_part_offset(node, "head", Transform::IDENTITY.with_yaw(0.4), 0.1)`, by the part's name |
| tint, light up, fade, or outline a part | `set_material(node, Some("robe"), MaterialOverride { … })` (colour, emissive, opacity, rim) |
| make a part glow like light             | `set_blend(node, Some("flash"), Blend::Additive)`                                           |
| get something wet                       | `set_wetness(node, Some("shirt"), 0.8)`, from 0 for dry to 1 for soaked                     |
| draw the scene by hand, in ink          | `set_style(Style::hand_drawn())` or `set_style(Style::print())`                             |
| override relief-print shading           | `set_print(node, PrintTarget::Material("cloth".into()), PrintOverride { … })`               |
| weigh, colour, or drop a part's line    | `set_ink(node, Some("cape"), PartInk { weight: Some(0.0), color: None })`                   |
| pin the directional light to the camera | `set_light(Light { camera_space: true, ..Light::default() })`                               |
| put a sword in a hand                   | `attach(sword, character, "socket_weapon")`                                                 |
| ask what is under a tap                 | `raycast_screen(x, y)`, answered by an `Event::RaycastHits`                                 |
| remove a model                          | `remove(node)`                                                                              |

Ops that name a part, a clip, or a morph target apply even when they arrive before the model has loaded, and ops for names a model does not have do nothing. A clip played with `once()` holds its last pose; the others loop. A new clip crossfades from the one playing; clips don't layer on top of each other. A crossfade blends at a steady rate unless `fade_easing` eases it, and `phase` starts a clip part of the way in, from 0 to 1, so a crowd playing one clip doesn't move in step. `ease_transform` moves a node from wherever it is, and the scene draws every frame of the way; another ease, or a `set_transform`, takes over from where it has got to.

`set_part_offset` moves one named part of a model, a bone or any node, from where its rest pose or the playing clip puts it: the offset turns the part about its own origin and moves it along its own axes, and everything attached below it follows. Use it for what your app decides as it runs, such as a creature turning its head towards the camera while its walk clip plays, or a drum turning one chamber on each shot. The last argument is how many seconds the part takes to get there, in a straight line from where it is now, on the host's own clock. An app that works out a pose on every tick of its own clock and sends it with the tick's length is drawn smoothly between ticks, at the display's rate. Zero moves it at once; `Transform::IDENTITY` puts it back.

`Blend::Additive` adds a part's colour to whatever is behind it instead of covering it, scaled by its opacity: a muzzle flash, a spark, or a halo stays bright over a camera picture of a dark room, and black adds nothing, so a soft round glow needs no cut-out. Light added to something already bright barely shows, so for a glow that must read over a white wall, put a darker, normally blended halo behind it. Additive parts draw with the transparent parts and hide nothing behind them.

`set_wetness` makes a part look wet: rain on a roof, a shirt after a swim, a boat pulled out of the water. Water darkens what soaks it up and gives it a smooth skin that shines, so it shows most on rough things such as earth, wood, and cloth. Metal only gets shinier. Change the number a little at a time, and things dry before your eyes.

## A hand-drawn look

`set_style(Style::hand_drawn())` draws the whole scene like an inked drawing: the light falls in a few flat bands instead of a smooth gradient, and every model gets an ink line around it. `Style::default()` is the physically based look, and a scene that never sets a style draws exactly as it did before styles existed.

```rust
scene.set_style(Style {
	shading: Shading::Toon(Toon {
		bands: 3,
		shade: [0.42, 0.40, 0.58],
		..Toon::default()
	}),
	ink: Some(Ink {
		width: 2.0,
		facing: 0.6,
		shade_weight: 0.8,
		..Ink::default()
	}),
});
```

- **`Toon`** shades in 2 to 4 `bands`, with antialiased edges a pixel wide that `softness` (0 to 1) widens. The darkest band takes the `shade` tint rather than going black, the ambient light is flat, the highlight is a hard spot (`specular`, 0 for none), and a part's rim (`MaterialOverride::rim`) gets a hard edge. `hatch` (0 to 1, off by default) draws ink hatching in the darkest band, fixed to the surface at 60 lines to a metre of the model, fading out where the lines would crowd closer than a few pixels.
- **`Ink`** draws its line in `color`, exactly, `width` thousandths of the view's height wide (2 is a firm pen line), so it looks the same on every screen and in each eye of a headset, and does not thin as a model walks away. `wobble` (0 to 1) makes the width wander like a pen's; the wander is fixed to the model's surface, so it never crawls. `boil` draws the wander afresh that many times a second, in steps, and only on frames the scene draws anyway; `seed` picks its pattern, and the same scene time always draws the same line. `shade_weight` makes the line heavier on the side away from the light, and `facing` adds a line inside a model where its surface turns away from you.
- **`set_ink`** changes one part's line, with everything under it: `weight` multiplies the width (0 for none, up to 8; at 1 and above the outline keeps a 1-pixel floor, while weights below 1 taper that floor to 0 so a line can fade out smoothly) and `color` replaces the ink's. A field left `None` keeps what a setting on an enclosing part gave it, so `PartInk::default()` returns a part to what encloses it. Unlit parts have no line unless one is set; parts too small on screen for a line to read get none.
- **A model can weigh its own line**, per vertex, in the red channel of its `COLOR_1` attribute: 0.5 is the part's line, 0 none, and 1 twice as heavy. Green, blue, and alpha of `COLOR_1` are reserved for app-specific masks and are ignored by the renderer. A model without `COLOR_1` has the part's line everywhere. gltfpack keeps `COLOR_1` as written.
- **Relief-print shading (`Style::print()` / `Shading::Print`)** skips PBR textures and tonemapping to output exact linear colours in three bands (`lit`, `shade`, `deep`, their edges blended over about a pixel) or flat colour (`PrintMode::Flat`, the default for unlit materials). Use `set_print` (`Op::SetPrint`) to assign palettes, hatching, turning-edge paper specular, backlit spot rim, line weight, knockout participation, and per-figure 3-slot boil (`boil_step % 3`) by `PrintTarget::All`, `PrintTarget::Material` (matching an exact material name, or every material sharing its base name before `.`, the exact name winning), or `PrintTarget::Part` (highest precedence). Setting `Print::knockout_width > 0` draws a single-pass stencil paper knockout (`Depth24PlusStencil8`) around each figure outside its key line: overlapping figures separate cleanly, models joined with `attach` (`Op::Attach`, such as held weapons) share their figure's silhouette with no interior seam while a model spawned under another (a figure on a stage) keeps its own, and open single-sided sheets frame along their open edges. Styles without a knockout stay on `Depth32Float`.
- **Camera-space lighting & smoothed outline hulls:** setting `Light::camera_space = true` rotates the directional light into each view's camera space on the host so rapid camera motion stays locked to the light. When loading faceted models directly, `Asset::from_slice_with_options` (`LoadOptions::outline_smooth_rings`) or glTF `extras.outlineSmoothRings` (0 to 8; default 0) optionally runs vertex-adjacency Laplacian smoothing on welded outline normals.
- **Wire format:** relief-print styles (`Shading::Print`), `Op::SetPrint`, and `Light::camera_space = true` encode as v1 op tags (`27..=29`) alongside the core scene ops.

The line is a slightly larger copy of each model drawn behind it, so it follows skins, morph targets, and animation, and real-world depth hides it like the model. It outlines closed shapes: an open sheet, such as a robe's hem with no thickness, gets no line along its open edge, so give such edges a little thickness (Blender's Solidify modifier) to ink them. Alpha-masked (cutout), blended, faded, and additive parts never draw the outline, even with a weight set (they still keep inner lines and hatching where visible); to fade a model out, fade its line out with `set_ink` first.

`next_events` waits for what the host has to say: a model loaded (with its clips' names) or failed to, a clip played once has finished, or what a raycast hit, nearest first, with the part's name, the distance, and the point.

## Models

Scenes load glTF 2.0: `.glb` files, or `.gltf` files with their buffers and images beside them or embedded. Meshes may be compressed with meshopt (`EXT_meshopt_compression`) and quantized (`KHR_mesh_quantization`), with texture coordinates scaled and offset by `KHR_texture_transform`, as `gltfpack` writes them. A material's textures share one transform: the first one found, starting from its base color texture. Skins, morph targets, and animations of transforms and morph weights (step, linear, and cubic spline) play; metallic-roughness, unlit, and emissive materials draw, with opaque, masked, and blended alpha. A file that needs any other required extension, such as Draco, fails to load with an event that says which.

### Textures

Textures are PNG, JPEG, or KTX2. PNG and JPEG work everywhere, and the engine makes their smaller copies (mips) for you: leaves and hair keep their fullness from afar, and glossy bumps don't sparkle.

KTX2 textures stay compressed on the GPU, so they load faster and take about a quarter of the memory. The GPU has to know the format, and a phone doesn't know a desktop's:

| Platform       | Colour and surface       | Normal maps              |
| -------------- | ------------------------ | ------------------------ |
| macOS          | BC7 or ASTC              | BC5 or ASTC              |
| Windows, Linux | BC7                      | BC5                      |
| iOS, Android   | ASTC                     | ASTC                     |
| Web            | as the computer or phone | as the computer or phone |

A material whose texture the GPU can't read is drawn in its plain colour, and the log names the texture. BC5 normal maps work everywhere, because the engine unpacks them where the GPU can't.

Models that use the same picture share it. A bench and a fence cut from one wood, or a tree's near and far versions, take the memory of one set of textures, even if each file has its own copy inside. When you swap one model for another, load the new one before you unload the old one, and the textures stay where they are. In Rust, `Gpu::uploaded_textures` says how many there are.

The engine uses the mips in a KTX2 file as they are, so the tool that writes them has to do two things:

- Average colours as light, not as the sRGB values in the file. Otherwise fine patterns get darker from afar.
- For a cut-out material (`alphaMode` `MASK`), scale each mip's alpha so that the same share of it passes the cutoff. Otherwise leaves, nets, and eyebrows thin out and vanish from afar.

### Free the image after upload

By default a model keeps its pictures so it can draw again if the GPU goes away. If the pictures are files beside the model, a desktop game can give back that memory and reopen the files when needed.

```rust
use leptoskit::game::leptoskit_3d::Asset;

let folder = std::path::PathBuf::from("assets/village");
let bytes = std::fs::read(folder.join("square.glb"))?;
let square = Asset::from_slice_with_reloadable_images(&bytes, move |path| {
	std::fs::read(folder.join(path)).map_err(|error| error.to_string())
})?;
```

The reader gets paths relative to the model. Once all the materials have their textures, the model lets go of the external images, including ground layers. Pictures embedded in the model stay in memory. Another model that keeps a shared picture can still hold its bytes.

Keep the files unchanged. Renderers sharing a GPU reuse its textures. A new GPU can call the reader again during upload. A missing or changed file leaves its slot empty, names the file in the log and adds to `FrameStats::unreadable_textures`. The reader runs synchronously, so keep it independent of the renderer. On the web, use this only if you can supply the bytes synchronously. If you need to fetch them over the network, keep the default.

`Renderer::texture_stats()` reports the bytes of images still held by uploaded models and the bytes of their GPU textures. Freeing an image makes its memory available for reuse. The process or WebAssembly heap can stay the same size.

### Free the meshes after upload

A town of detailed buildings also takes up memory for its triangles, and once the GPU has its own copy, your game may never look at them again. Load such a model with `Asset::reloadable`, and it lets go of them after the first frame that draws it:

```rust
use leptoskit::game::leptoskit_3d::Asset;
use leptoskit::game::leptoskit_3d::gltf::LoadError;

let tower = Asset::reloadable(|| {
	let file = std::fs::read("assets/village/tower.glb");
	let file = file.map_err(|error| LoadError::Resource(error.to_string()))?;
	Asset::from_slice(&file)
})?;
```

The closure runs now, and again whenever the triangles are needed: for a second GPU, or for a ray that comes near the model. That ray waits for the whole file to load. So use this for what nobody picks or bumps into, and keep the default for the rest. Morph targets, clips, and pictures stay in memory.

Keep the file unchanged. If it is missing or has changed when it is needed again, the log says so, and the model is drawn and hit as if it had no triangles. On the web, use this only if you can supply the bytes synchronously.

### Shine

Three things in the file decide how much a material shines, besides its roughness:

- **`specularFactor`** in `KHR_materials_specular` is how strongly it reflects the sun, lamps, and the sky. Leave it at 1 for most things. Dry earth in low sun looks glazed at 1 and dusty at about 0.03, and 0 reflects nothing.
- **`specularTexture`** in the same extension weakens that from place to place, by its alpha. An eye needs it: brow and lid keep the sky out of its upper half. Put the alpha in the same picture as the occlusion or the metallic-roughness texture, with the same texture coordinates, because only a picture that the material shows already is read. The log says so if it is another one, and the material then shines as `specularFactor` says.
- **`occlusionTexture`** says where the sky is hidden. It also takes reflections out of creases, so give one to anything with folds, such as a face. Without it, nostrils and lips get pale edges.

Base colour and emissive textures are always read as sRGB and all others as plain numbers, as glTF says, even if the KTX2 file is labelled differently. Normal maps need only red and green, with green pointing up.

### Leaves

A leaf with the sun behind it glows, and without that glow a tree at noon looks cut out of card. Give the material `KHR_materials_diffuse_transmission`, for leaves, paper, and thin cloth:

```json
{
	"name": "leaves",
	"doubleSided": true,
	"pbrMetallicRoughness": {
		"baseColorTexture": { "index": 0 },
		"metallicFactor": 0
	},
	"extensions": {
		"KHR_materials_diffuse_transmission": {
			"diffuseTransmissionFactor": 0.4,
			"diffuseTransmissionColorTexture": { "index": 0 }
		}
	}
}
```

- **`diffuseTransmissionFactor`** is how much of the light that the surface scatters comes out on its other side. A fresh leaf passes about 0.4 of it, and a dry one less. The sun, lamps, and the sky all shine through.
- **`diffuseTransmissionColorTexture`** and **`diffuseTransmissionColorFactor`** are the colour of that light. The base colour texture works well, and costs nothing to read twice. Vertex colours and tints change this light as they change the leaf.
- **A material has room for one more texture**, for the colour or for the share (`diffuseTransmissionTexture`, in its alpha), and only if it has no emissive texture. The log names a material with more, and its light comes through evenly.
- **Its shadow stays whole**: a leaf lets no light through onto what is behind it.

### Skin

Light gets into skin, spreads, and comes out again a millimetre or so away, red light the furthest. Without that, a face looks like painted clay: pores are hard and grey, and ears stay dark with the sun behind them. Three glTF extensions together say how it works, for skin, wax, or milk:

```json
{
	"name": "skin",
	"pbrMetallicRoughness": {
		"baseColorTexture": { "index": 0 },
		"metallicFactor": 0
	},
	"extensions": {
		"KHR_materials_transmission": { "transmissionFactor": 0.64 },
		"KHR_materials_volume": {
			"thicknessFactor": 0.03,
			"thicknessTexture": { "index": 1 },
			"attenuationDistance": 0.0016,
			"attenuationColor": [0.37, 0.09, 0.018]
		},
		"KHR_materials_scatter": {
			"scatterStrengthFactor": 1,
			"multiscatterColorTexture": { "index": 0 }
		}
	}
}
```

- **`transmissionFactor`** is how much of the light gets in. The rest comes back from the surface in the base colour.
- **`multiscatterColorTexture`** and **`multiscatterColorFactor`** are the colour that light comes out in. The base colour texture works well, and costs nothing to read twice.
- **`attenuationDistance`** and **`attenuationColor`** say how far light goes before it hits something: after that many metres, that much of its red, green, and blue is left. The numbers above are 1.6 mm for red, 0.7 mm for green, and 0.4 mm for blue. They have to be in the model's true size.
- **`thicknessTexture`** says in its green channel how thick the body is, as a part of `thicknessFactor` in metres. Thin parts, such as ears, let the sun through. Give everything else its full thickness: eyelids, lips, and the sides of a nose are thin too, but behind them is more of the head, and they would glow red. Without the texture, everything is as thick as the factor says. A material that also has an emissive texture can't read it, and the log names such a material.

Pores and wrinkles belong in a normal map. Store it as PNG, or as BC5 in a KTX2 file: from those the engine knows how rough small bumps are together, and the highlights on a face stay calm. A normal map in BC7 or ASTC doesn't say, so its bumps glitter.

`KHR_materials_scatter` is [still a draft](https://github.com/KhronosGroup/glTF/pull/2579), so its names can change. Without a `KHR_materials_volume` it describes a thin sheet, much as [`KHR_materials_diffuse_transmission`](#leaves) does. `scatterStrengthTexture` isn't read.

For a shape made in code, use `ProceduralMaterial::subsurface`: `.subsurface(0.6, [1.0, 0.35, 0.2], 0.001)` is near to skin.

### Ground

One texture repeated over a whole place looks like wallpaper. A ground is made of up to three layers of earth instead, such as dry clay, damp clay, and silt. A mask that lies over the whole place says where each one shows, where it's wet, and where water stands.

Put `extras.ground` on every material that is part of the ground:

```json
{
	"name": "path",
	"extras": {
		"ground": {
			"mask": "mask.ktx2",
			"origin_xz": [-18, 5],
			"size_m": 40,
			"layers": ["dry_clay", "damp_clay", "wet_silt"]
		}
	},
	"normalTexture": { "index": 3, "texCoord": 1 }
}
```

Each layer has three textures, named after it. They and the mask can be images in the file, or KTX2, PNG, or JPEG files beside it:

| Texture            | Red               | Green          | Blue             | Alpha                                  |
| ------------------ | ----------------- | -------------- | ---------------- | -------------------------------------- |
| `mask`             | how wet it is     | how much silt  | how worn by feet | how deep water stands, up to 5 cm      |
| `dry_clay_colour`  | colour            | colour         | colour           | height: the taller grain covers others |
| `dry_clay_normal`  | the grain's slope | its slope up   |                  |                                        |
| `dry_clay_surface` | occlusion         | roughness, dry |                  |                                        |

- **The mask lies over the whole model**, seen from above. Its first corner is at `origin_xz` in the file's own metres, its columns run toward +X, and its rows toward −Z for `size_m` metres. Move, turn, or scale the model, and the mask goes with it. You can show the same ground in several places.
- **The layers repeat** with the first texture coordinates. Choose how large they are there. About two metres works well for soil. Far away they grow by themselves, and their colour changes slowly from place to place, so you don't see the repeat.
- **The first layer turns into the second** as the mask's red goes from 40 to 128 of 255. The third shows where green is high.
- **The material's own `normalTexture` still counts**, for shapes too small for the mesh, such as footprints. It may use the second texture coordinates, which must run the same way as the first.
- **Layers must match.** The three colour textures need the same size, format, and number of mips, and so do the normal maps and the surfaces. If they don't, or if one is missing, the model fails to load and the error names the file.

You can also set:

| Field           | What it does                                                                                                | Default       |
| --------------- | ----------------------------------------------------------------------------------------------------------- | ------------- |
| `normal_scale`  | how strong the layers' normal maps are                                                                      | 1             |
| `specular`      | how strongly the ground reflects, `{ "dry": 0.034, "wet": 0.65 }`. Dusty earth in low sun needs a low `dry` | 1 and 1       |
| `wet_roughness` | how rough soaked ground is at most                                                                          | 0.25          |
| `wet_colour`    | what water multiplies the colour by, as linear light                                                        | 0.7, 0.7, 0.7 |

`set_wetness` wets ground too, for rain or a flood. In a scene with `Water`, the falling tide leaves a wet strip on it, and what is under the water doesn't shine. Of all that wets a place, only the wettest counts, so nothing gets darker for being wet twice. The material's `baseColorFactor` tints its ground. It's also the plain colour of the material where no ground is drawn: in the print style, and on GPUs that can't read the textures.

A model loaded by several scenes, or spawned many times, is read and uploaded to the GPU once. Identical static parts draw together in one call.

## How it draws

Each frame lights the scene with one directional light and a soft studio environment, puts a soft shadow under each model, and tonemaps the result so bright highlights roll off rather than clip. Ink lines draw in their own colour, untouched by exposure and tonemapping, in the same pass as the models. Edges are smoothed with 4× multisampling, and so are the leaves and hair that a texture cuts out, unless the view is transparent. Where the view is transparent, what is behind it shows through.

`Op::SetBackdrop` chooses what is behind the models: nothing (`Backdrop::Transparent`, the default), a colour, or `Backdrop::Camera`. On iOS and Android the camera backdrop is the live camera picture while an [`xr` session](34-augmented-reality.md#draw-over-the-camera) runs, drawn from the session's viewpoint; without one it is transparent.

For a scene outdoors, `Op::SetSky` gives it a `Sky`: a sun, a sky with clouds, and haze, which light the models and show in their reflections. It takes the place of the directional light and the studio, and of `Op::SetExposure`. `Backdrop::Sky` draws it behind the models. [Light a place outdoors](39-game-engine.md#light-a-place-outdoors) says what each of its settings does to the picture. A native app needs a host built with this version before its interface sends either.

The scene draws only while something changes or animates: a scene whose clips have finished, or that plays nothing, stops asking for frames until the next op.

## Platforms

- **Web:** the view is a `<canvas>`, drawn with WebGPU, or WebGL2 where the browser has no WebGPU. Models load from `/assets/`, where `leptoskit build` copies your `assets/` folder; in the browser only `.glb` files and `.gltf` files with embedded data load. With WebGL2, a scene shown in two views at once draws only in the first.
- **iOS and macOS:** the view draws with Metal on the display's refresh. `leptoskit build` bundles your `assets/` folder into the app.
- **Android:** the view draws with OpenGL ES by default, because some Vulkan drivers have reset the GPU when the camera closes. Apps that have tested their devices can choose Vulkan with `<meta-data android:name="dev.leptoskit.scene3d.backend" android:value="vulkan" />` in the application's manifest. `leptoskit build` packs your `assets/` folder into the APK.
- **Windows and Linux:** not drawn yet. The apps leave an empty space the size of the view.
- **The terminal:** draws a placeholder in the view's cells, as it does for an `Image`.
- **HarmonyOS (experimental):** not supported: like the other components its host doesn't draw, a `Scene3d` stops with an error.
- **Wear OS and watchOS (experimental):** watch surfaces refuse the view.

Native apps draw scenes in their own host, never in the app's Wasm code, so a busy screen does not slow a scene down.

## Limits

A scene may hold 4,096 nodes and refer to 64 models; an app may hold 16 scenes. A model may be 128 MiB, 4 million vertices, and 16,384 nodes, with 64 morph targets per mesh, 256 joints per skin, and textures up to 4,096 pixels a side. Numbers in ops are bounded to finite, sensible ranges, and model paths must stay inside the app's assets.

All scene operations (`set_style`, `set_ink`, `ease_transform`, `play` with `fade_easing` or `phase`, and relief-print styles) share the `VERSION = 1` wire format.

Not supported yet: ink lines along open edges and around alpha-masked or blended parts, more than one light, image-based lighting from the camera, a different `KHR_texture_transform` for each texture of one material, texture coordinates beyond the first two sets, and stereo through multiview.
