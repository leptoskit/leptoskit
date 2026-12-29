# Water in the forward renderer

## Design notes and sources

The near field needs reflecting boundaries and many little impacts. The far field needs irregular normals right out to the horizon. Floating must work even when no frame is drawn. These are three different sampling problems.

| Reference and licence checked in the repository                                                                                                                                                      | Strength and cost                                                                                                                                                                      | Decision                                                                                                                        |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------- |
| [Evan Wallace, WebGL Water](https://github.com/evanw/webgl-water/blob/master/water.js) (MIT in the source header)                                                                                    | Local height and velocity, four neighbours, a separate normal update and moving sphere displacement. Work scales with texels rather than the number of waves.                          | Use a damped finite difference field for small disturbances. Bound the wave speed and treat solid neighbours as no-flux faces.  |
| [Glavin Wiechert, IsenFlow](https://github.com/Glavin001/IsenFlow/blob/main/packages/isenflow/src/core/shaders/compute_fluxes.wgsl) ([MIT](https://github.com/Glavin001/IsenFlow/blob/main/LICENSE)) | Virtual pipes limit the outflow by available water. Four fluxes per cell and a second integration kernel buy flooding, drainage and moving shorelines.                                 | Use bed heights to distinguish dry cells. Defer volume transport until a scene needs flooding.                                  |
| [Wave Harmonic, Crest](https://github.com/wave-harmonic/crest/tree/master/crest/Assets/Crest/Crest/Shaders/Resources) ([MIT](https://github.com/wave-harmonic/crest/blob/master/LICENSE))            | Gerstner components, dynamic waves, sphere inputs and flow. Each active cascade adds work and memory.                                                                                  | Separate shared long waves and local interactions. For a sheltered creek, low steepness makes vertical displacement sufficient. |
| [Ivan Pensionerov, FFT Ocean](https://github.com/gasgiant/FFT-Ocean/tree/main/Assets/ComputeShaders) ([MIT](https://github.com/gasgiant/FFT-Ocean/blob/main/LICENSE))                                | Wind spectra cover a wide range of wavelengths. Two axes of butterfly stages cost O(N² log N) per cascade. Periodic patches need decorrelation and cannot enforce individual banks.    | Reserve spectral detail for open sea. It can add slopes to the same optical pass without changing rules or wake inputs.         |
| [matsuoka-601, WebGPU Ocean](https://github.com/matsuoka-601/WebGPU-Ocean/tree/main/mls-mpm) ([MIT](https://github.com/matsuoka-601/WebGPU-Ocean/blob/main/LICENSE))                                 | MLS-MPM handles overturning liquid. Particle transfers touch a 3×3×3 neighbourhood with atomic scatter. SPH instead builds a neighbour index. Both need a surface reconstruction pass. | Avoid a volume solver for a centimetre of relief. Use short ballistic trajectories above the sheet for spray.                   |

These are method references. The implementation is original. The cost comparisons above describe operations, not measured times.

[Naughty Dog's river work](https://www.realtimerendering.com/advances/s2016/index.html) separates authored flow from the detail that reveals it. Its [earlier water talk](https://media.gdcvault.com/gdc2012/slides/Programming%20Track/Gonzalez-Ochoa_Carlos_Water_Technology_Uncharted.pdf) uses depth to place foam. [Stefan Hamann's shoreline work](https://shamann.artstation.com/projects/QKObLd) combines a terrain mask with changing wave wetness. Here the tide leaves a drying band, separate from foam. Surf will need breaking and run-up sources at the depth transition. The small-wave solver alone cannot model an overturning breaker.

## Adding water

The default renderer has no water resources or passes. Water reflects the scene’s sky when one is set. A filterable, linear equirectangular texture supplies the fallback for scenes without a sky. In a scene with HDR enabled, the renderer draws into single-sample colour and depth, runs water in linear light and passes that colour to the usual HDR post-processor. A separate camera uses a clipped, reduced-resolution view for the mirror. This path supports one full-size perspective view above the surface. It trades scene MSAA for sampleable depth. [Anti-aliasing over time](3d.md#anti-aliasing-over-time) is what smooths it: the surface pipeline then has `SMOOTHS` set, and its alpha says how much of the past each pixel may use. `Water::hdr_scene` is the mixed picture in that case, and its alpha counts frames.

```rust
use leptoskit_3d::water::{Disturbance, Quality, Water};
use glam::Vec2;

let mut water = Water::new(&sky)
    .quality(Quality::Mobile)
    .motion(Vec2::new(0.2, 0.), Vec2::new(1.1, 0.3), 0.006)
    .interactions(Vec2::ZERO, 12., |xz| bed_height(xz));
water.set_level(tide);
water.disturb(&[Disturbance {
    position: foot,
    radius: 0.09,
    speed: -1.2,
    velocity: stride,
}]);
water.advance(dt);
renderer.render_with_water(&target, &mut water)?;
```

A game does not call the renderer. It inserts the `Water` in its world as a resource, and `leptoskit_game` advances it by `Time::delta` and draws it, in the window and in `GameRenderer3d::render_frame` (`crates/leptoskit_game/src/water.rs`). `Water::default()` mirrors the scene's sky, and `Water::under(&picture)` takes a panorama for a scene without one. Neither needs a GPU, so a game can make its water before there is a window. The panorama is uploaded with its mips in the first frame that reads it, and again if the GPU is lost.

Keep the object between frames. Set the budget before building the region. It samples the bed once, in metres above world zero. Each compute step costs one thread per cell, with a 384² grid for full quality and 192² for mobile. A step consumes at most 64 contacts. Stalls cost at most four catch-up steps. The edge absorbs outward waves. Banks, posts and hulls reflect them. Plain mode omits the grid and mirror. The analytic surface and sky continue beyond the patch. Another size of picture keeps the patch and its waves, and only makes the pictures it is drawn from again. Another GPU starts it still.

To keep a moving hull from leaving a pattern of dots, the solver spreads each impulse over a radius of at least three cells. It fades the force over the last two and a half cells next to the hull. Water returning behind the stern starts at the neighbours' mean height and velocity. A nine-point pressure stencil reduces the difference in wave speed along and across the grid. Fourth differences of velocity damp short waves faster than long ones. In shallow water, bottom drag and variations in wave speed break up the first ring. When the pixel footprint covers several cells, the surface widens its slope sample and transfers unresolved slopes into the width of the sun glint.

A downward impact in shallow water lifts silt. The fourth channel of the wave texture stores negative sediment concentration in water and a positive marker in solid cells. Upwind transport moves the cloud with the local current and a decay term lets it settle. Larger entries also generate a short crown and ballistic drops. Eight representative trajectories put landing impulses back into the field without reading it back. The per-step contact limit applies to those impulses too.

For a paddle, intersect the blade with the water surface each tick. Apply an opposing pair of `disturb` impulses along its direction of travel, one positive just ahead of the intersection and one negative just behind. A force applied at the submerged tip can hide the entire crest behind a tilted blade. On exit call `water.stroke(position, half_width, velocity)` once, in metres and metres per second. The two blade tips shed opposite circulation. A pair lasts three seconds and carries foam and sediment. Four pairs can overlap in one interaction region.

During recovery, use `water.drip(position, velocity, radius)` at a few points on the wet edge. Positions and radii are in metres and velocities in metres per second. Drops share the 32 spray slots with splashes. The CPU advances each trajectory to its crossing of the mean water level and queues a small ring on the GPU. A missed frame can skip the flight without losing the impact. The same per-step contact limit applies. None of this feeds the rules simulation.

The CPU accumulates elapsed seconds in double precision. Only wrapped wave phases, offsets within the noise lattice and the ages of short-lived effects reach single precision. Spray and footprints can cross a wrap without jumping or changing lifetime.

Call `Water::footprint` to leave a small reflective pool on the bank. Pools fade over 90 seconds. The first tide you set establishes the wet line, even below world zero. Use `ProceduralMaterial::tidal(true)` on a stationary bank to pick up the drying band from subsequent tides. The material uses the tide mark before lighting, so it can darken the earth and smooth its surface together. The mark fades over 35 mm. The water pass adds reflections in footprints and leaves the rest of the lit bank alone. Keep one `WetSurface` per moving object and call `update` each frame with its lowest point and radius. Its wet line follows the object and recedes by 2 mm/s. The coating is a screen-space approximation, so other geometry inside that radius can also get wet.

### Lighting and resources

The surface uses group 0 for its own inputs. It uses six sampled textures (scene colour, depth, mirror, sky, wave state and a 256 KiB noise lattice), two samplers and a uniform buffer. Plain mode uses three textures. When the scene draws sun shadows, the surface also binds the scene’s existing lighting group at slot 3. The 8 × 8 compute kernel has its own group with two sampled textures, one writable texture and two uniforms. There are no extra material bindings or vertex attributes. Group 1 holds the same per-view lighting as the meshes. The sky slot in group 0 holds either the cloud map or a panorama. Use a mip chain for soft highlights in the panorama.

The default `Optics::TIDAL_CREEK` groups the extinction coefficients and linear RGB reflectances. Use `Water::optics` to change them together. A clearer pool can let more light through to the bed and reflect the untinted sky.

```rust
use glam::Vec3;
use leptoskit_3d::water::Optics;

let water = water.optics(Optics {
    absorption: Vec3::new(0.32, 0.09, 0.06),
    scatter: Vec3::new(0.012, 0.05, 0.04),
    bed_tint: Vec3::ONE,
    sky_tint: Vec3::ONE,
    grazing_tint: Vec3::ONE,
    ..Optics::TIDAL_CREEK
});
```

Sky and sun inputs use the frame's linear lighting scale. Water applies no extra exposure or sRGB decoding. The scene’s spherical harmonics give the diffuse light divided by π. Water multiplies by π to get the incident flux and uses the scene’s environment strength once. A smooth face reflects the sharp cloud map while rougher faces read softer levels of the environment map. The sun has its own glint and stays out of the mirror background. The surface reads the same cascades as the scene, with the upward geometric normal for the shadow bias. Beyond shadow coverage the shared shader returns full visibility. Disabling the maps keeps the wave state intact. The same haze as on the meshes covers the path from the surface to the eye. Hiding the sky backdrop leaves its light and reflections in place. Without a scene sky, water takes four hemisphere samples from the panorama for diffuse light and uses no atmospheric attenuation.

For suspended sediment, project the direct light onto the horizontal plane and subtract the share reflected at entry. At 5° above the horizon only about 3.6% of normal incidence enters the water. The skylight term assumes an isotropic sky for the 6.6% hemispherical Fresnel loss. A local estimate of wave focusing modulates direct light over the bed. This approximates moving caustics without tracing light paths. The mirror bends each ray in world space. A grazing pixel covers many facets, mostly the ones facing the viewer. The filter samples a wider arc towards the sky and averages coverage with colour. An opaque reflection stays opaque. Only gaps reveal the captured bank or sky. The virtual camera sees the full haze path to each reflected mesh, including the leg from the eye to the water. The surface removes that leg before combining the light and restores it once at the end.

### Reflections beyond the camera

A mirror can run out of scenery when a ripple tilts towards a bank outside the view. Capture the banks after the assets load, then again whenever the light or the scenery changes.

```rust
let banks = Surroundings::new(Vec3::new(0., tide, 0.), 12.);
renderer.capture_surroundings(&banks, |_, name| {
    name.starts_with("bank_") || name.starts_with("trees_")
})?;
let water = water.surroundings(&banks);
```

The predicate receives the world node ID and the name of each visible mesh node in its asset. Include only fixed scenery. Boats and people move, so capturing them would leave their old reflections behind. The predicate runs only during capture. The four views share the usual per-draw visibility masks. Water and the sky background are excluded. The meshes get the scene's ambient and directional light, without shadow maps or local lamps. A sunlit tree can look too bright where another tree should shade it.

The first capture allocates a 256 × 64 RGBA16F strip (128 KiB) in scene light before output exposure. The strip records the sky's exposure scale. Changing `Sky::ev100` alone scales the stored light to match the current view without another capture. Put the centre at the waterline and set the radius to the typical distance to the bank. The shader intersects the reflected ray with that cylinder. A single radius cannot place objects at every depth correctly. The strip fills gaps in the live reflection from the horizon to 30° up. Above the band, outside the cylinder or through any empty pixels, the sky stays live.

Clones share the last capture. Before capture, after a failed capture or on a different device, the water uses the same pipeline as a surface without surroundings. Plain water always skips the lookup.

### Replay and floating

The application owns the fixed-tick tide, bed and current. Use the same authored values to drive the simulation and the renderer. Compute rule depth from the difference of the tide and bed in integer units. Test hull draft against that depth and advance its horizontal position in the deterministic simulation. `Water::sample` and `Floater` are for the visual transform of the prop. They use the analytic waves and flow on the CPU and never wait for a dispatch. Do not feed a floating-point render transform, foam or spray back into collision, steering, saves or replay.

### Reproducing a capture

Use the [Lakes panorama by Sergej Majboroda](https://polyhaven.com/a/lakes) ([CC0](https://polyhaven.com/license)) as a local Radiance HDR file, or pass `grey` for a constant sky. The example has no network dependency.

```sh
mbx run -p leptoskit_3d --release --example creek -- out lakes.hdr creek hdr full 199
mbx run -p leptoskit_3d --release --example creek -- out grey control still plain 199
mbx run -p leptoskit_3d --release --example creek -- out lakes.hdr wake wake full 449
mbx run -p leptoskit_3d --release --example creek -- out lakes.hdr creek video full 600
mbx run -p leptoskit_3d --release --example creek -- out lakes.hdr creek live mobile 710
```

The final optional argument is a local glTF character with a `walk` animation. Without the model, the example scripts the crossing and then stops the footfalls to isolate the canoe wake. With the model, they continue through the tracking shot. Video needs ffmpeg and records 30 frames per second after the display transform. HDR mode saves both the linear Radiance frame and a display PNG. Both `bench` and `live` print frame number, pass name and GPU milliseconds. The first blocks on each readback. The second uses the renderer's deferred timestamp queries, lets two frames run before draining the headless queue and prints only newly completed frames. Discard the first 30 submissions and collect at least 300 distinct results. Use the pass times to locate expensive work.

### What water costs

Compare whole frames with and without water. GPU passes overlap. Adding their times can charge the same work several times. In `live`, use `gpu_frame`, the span including the scene and display transform. Alternate runs with the same scene, camera, light, resolution and contacts. Use `full` and `full-dry` for the example. Discard warm-up frames, count each completed frame number once and check that the times change. Subtract the median dry frame from the median wet frame. Report the sample counts, load and spread alongside the difference.

On an M2 Max with Metal at 2560 × 1440, a 1.48 million triangle scene with four sun shadow cascades took 10.98 ms with water and 10.32 ms without it. Water cost 0.66 ms in that scene. The offscreen benchmark alternated settings and kept frames whose fixed reference workload ran within 5% of its usual time on both sides. It retained 98 wet and 93 dry frames at that resolution. Comparing adjacent visits gave 0.71 ms. One-minute system load rose from 297 to 309. Repeat this measurement on the target device.

The canoe makes five strokes and then coasts. At each exit the blade sheds two swirls. Each lifts one arm and pulls down on the other to keep the mean water level steady. The bow, shoulders and stern push the same field as the footfalls. Use `wake` to track the boat. The video cuts to this view as the canoe picks up speed. The yellow leaf samples the current at its two ends and turns where the flow bends. Both are visual props.

Video, wake, overhead and HDR captures are 1280 × 720. For `still`, `bench` and `live`, use `full` for 2560 × 1440, `scaled` for 1707 × 960, `hd` for 1920 × 1080 and `mobile` for 1280 × 720. These are actual render sizes. No upscaler runs. Append `-ssr` to trace against the visible depth with sky fallback or `-dry` to draw the same scene without water.
