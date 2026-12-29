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

The default renderer has no water resources or passes. A scene with water supplies a filterable, linear equirectangular texture. In a scene with HDR enabled, the renderer draws into single-sample colour and depth, runs water in linear light and passes that colour to the usual HDR post-processor. A separate camera uses a clipped, reduced-resolution view for the mirror. This path supports one full-size perspective view above the surface. It trades scene MSAA for sampleable depth.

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

Keep the object between frames. Set the budget before building the region. It samples the bed once, in metres above world zero. Each compute step costs one thread per cell, with a 384² grid for full quality and 192² for mobile. A step consumes at most 64 contacts. Stalls cost at most four catch-up steps. The edge absorbs outward waves. Banks, posts and hulls reflect them. Plain mode omits the grid and mirror. The analytic surface and sky continue beyond the patch. Resizing recreates that patch.

### Replay and floating

The application owns the fixed-tick tide, bed and current. Use the same authored values to drive the simulation and the renderer. Compute rule depth from the difference of the tide and bed in integer units. Test hull draft against that depth and advance its horizontal position in the deterministic simulation. `Water::sample` and `Floater` are for the visual transform of the prop. They use the analytic waves and flow on the CPU and never wait for a dispatch. Do not feed a floating-point render transform, foam or spray back into collision, steering, saves or replay.

### Reproducing a capture

Use the [Lakes panorama by Sergej Majboroda](https://polyhaven.com/a/lakes) ([CC0](https://polyhaven.com/license)) as a local Radiance HDR file, or pass `grey` for a constant sky. The example has no network dependency.

```sh
mbx run -p leptoskit_3d --release --example creek -- out lakes.hdr creek hdr full 199
mbx run -p leptoskit_3d --release --example creek -- out grey control still plain 199
mbx run -p leptoskit_3d --release --example creek -- out lakes.hdr creek video full 600
mbx run -p leptoskit_3d --release --example creek -- out lakes.hdr creek bench mobile 330
```

The final optional argument is a local glTF character with a `walk` animation. The example scripts the same contacts without the model. Video needs ffmpeg and records 30 frames per second after the display transform. HDR mode saves both the linear Radiance frame and a display PNG. Bench prints frame number, pass name and GPU milliseconds. Use `full` for 2560 × 1440 or `mobile` for 1280 × 720. Append `-ssr` to trace against the visible depth with sky fallback or `-dry` to draw the same scene without water.
