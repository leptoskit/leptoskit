# Should LeptosKit build a modelling engine?

**Build part of it.** Give agents a small, headless way to make, measure and export game assets. Start with Meshforge behind a private Rust adapter and draw the exported files with the game's own renderer. Keep Blender for sculpting, hard simulation cases and the independent Cycles picture. The opportunity is to remove a Blender process and repeated scene builds from each edit, especially when several agents work at once. There is no evidence yet that a new kernel would beat existing Rust kernels, or that a new tracer would improve a portrait.

Fund one experiment first. Rebuild the game's beach stone without Blender, including both levels and textures. Compare end-to-end time, memory and the reloaded asset with the existing route and a direct Meshforge implementation. If a recipe on top of Meshforge is enough, stop there.

This design targets `feat/rpg-engine` at `307bf140a`. The interfaces, timings and score thresholds below are proposals. The baseline measurements are still outstanding.

## What the game asks of Blender

At [RPG revision fbc14bb](https://github.com/leptoskit/rpg/tree/fbc14bb336dad3167c56b767571f98252244c072/art), the [art direction](https://github.com/leptoskit/rpg/blob/fbc14bb336dad3167c56b767571f98252244c072/docs/art-direction.md) sets two gates. Start from an approved drawing. Match its forms, surfaces and lighting in Cycles, then compare the same view of the compressed game asset with Cycles. Label the three pictures `target_`, `cycles_` and `engine_` in the frame and filename. List differences at both gates. A pretty turntable cannot establish either match.

The [portrait guide](https://github.com/leptoskit/rpg/blob/fbc14bb336dad3167c56b767571f98252244c072/docs/character-portraits.md) explains why. A clay silhouette can pass while the cheeks cave in under raking light. A laugh can match at full strength while teeth cross lips halfway through. Inspect the ungraded crops, undenoised pores, lid contact, curl breakup, and dark skin in both shade and low sun. Reopen the dressed file at 400, 130 and 65 pixels of head height.

### Inventory

Count static Python syntax sites in every tracked `.py` under the two directories, including old and proof scripts. Parse without importing. Count calls by fully spelled callee for `bpy.ops.*`, `bmesh.new` and `bmesh.ops.*`, otherwise by the method suffix shown. Count literal modifier types, attribute stores under `.cycles.` and literal assignments of `"CYCLES"`. One loop body counts once. Rows overlap. This misses aliases and indirect dispatch, and tells us neither runtime frequency nor cost.

| Capability                                                     | art/blender                                                    | art/motion    | What matters                                                                                                                                                 |
| -------------------------------------------------------------- | -------------------------------------------------------------- | ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Python files / files referring to `bpy`                        | 283 / 141                                                      | 21 / 1        | Only `film.py` refers to `bpy` in motion                                                                                                                     |
| All `bpy.ops` calls                                            | 210                                                            | 10            | Includes 27 + 1 factory resets, 15 + 0 object select-all and 10 + 0 mode changes                                                                             |
| Mesh creation and bulk access                                  | 28 meshes.new, 23 from_pydata, 172 foreach_set, 75 foreach_get | 1, 1, 0, 0    | Bulk calls include pixels and attributes. Accept arrays directly                                                                                             |
| Primitive adds                                                 | 26                                                             | 5             | 16 planes overall, five cubes, five UV spheres, three icospheres, one cylinder and one cone                                                                  |
| BMesh construction / operations                                | 31 / 40                                                        | 0 / 0         | Delete 11, weld 6, smooth 5, recalculate normals 4, bridge 3, bisect 2, nine other single sites                                                              |
| Modifier creation / apply                                      | 24 / 8                                                         | 0 / 0         | Collision 5, cloth 4, armature 3, Boolean 3, subdivision 3, decimate 2, bevel, displace, solidify and weight mix one each                                    |
| Shape keys / action creation / key insertion                   | 22 / 6 / 19                                                    | 0 / 0 / 0     | `shape_key_add`, `actions.new`, `keyframe_insert` include non-face motion                                                                                    |
| Armatures / edit-bone creation / vertex groups / weight writes | 3 / 3 / 11 / 14                                                | 0 / 0 / 0 / 0 | `armatures.new`, `bones.new` suffix including edit_bones, `vertex_groups.new`, group add with REPLACE. Four writes bind bones, ten control cloth or geometry |
| Evaluation                                                     | 61 frame_set, 37 evaluated_get                                 | 1, 0          | Posed surfaces, camera proofs and simulation share these calls                                                                                               |
| Cloth settles                                                  | 4                                                              | 0             | `people/{cloth,wrap,sitting,lap_pose}.py`. Pins, release, contact, self-contact and clearance after resampling                                               |
| Materials / node creation                                      | 22 materials.new, 99 nodes.new                                 | 1, 0          | Node aliases and procedural array textures make these lower bounds for the work                                                                              |
| UV layers / smart projection / object bake                     | 28 / 1 / 5                                                     | 0 / 0 / 0     | Explicit corner UVs dominate. Five sites drive many maps, including emission, normals and AO                                                                 |
| Cycles selection / setting writes / render calls               | 13 / 83 / 25                                                   | 1 / 5 / 1     | Across both, samples 23, transparent bounces 20, denoise 18, device 11, max bounces 9, other 7. Render calls can use other engines                           |
| glTF import / export / save Blender file                       | 34 / 20 / 2                                                    | 1 / 0 / 0     | Counts Blender operators only. Motion writes clips directly                                                                                                  |

The largest repeated need is moving bulk data through meshes, materials and GLB round trips. The hardest work sits at a few sites. [Character export](https://github.com/leptoskit/rpg/blob/fbc14bb336dad3167c56b767571f98252244c072/art/blender/people/game.py) must keep source indices, seams, nonzero deltas and weights aligned after reduction. Four cloth setups require believable contact throughout a pose. Five bake sites hide projection, cage, colour-space and filtering decisions. Hair coverage changes with mip level. None of these are solved by a faster cube operator.

Keep the existing numerical work. `art/motion/glb.py` writes 30 Hz channels, and its siblings already handle retargeting, feet and hands. `people/cloth_normals.py` fits rest-space normal deltas from posed combinations. Treat their outputs as fixtures and inputs. There is little value in translating the entire art directory or emulating Blender's selection, context and mode changes.

The branch already has [Asset::with_surface_normals](../../crates/leptoskit_3d/src/surface.rs). On named skinned parts the shader can follow the folded surface using gradients of weights and shapes. Record that choice and the exact node names in the game manifest. Compare against normals from the deformed triangles and the existing offline fit through the full clip before dropping any correction data.

## What we can reuse

These are source observations at pinned revisions. The speed mechanisms are hypotheses to measure. No study project was built or run.

| Tool and source                                                                                                                  | Representation and control                                                                                                                                                                                 | Rendering and likely savings                                                                                                                                                                | Where it stops                                                                                                                                                                                            |
| -------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Vork 21b9012](https://github.com/voyager-so/vork/tree/21b90120b60bf20b5832d652cdd3612183a06963/crates)                          | Versioned scene fields, nodes, geometry, materials, inputs and time. CLI, Python/TypeScript and a retained session. See `vork-scene/src/v2`, `vork-render/src/{shot,export}.rs` and `docs/help/session.md` | Reuse installed resources and GPU pipelines, overlap frames, return raw pixels or object IDs. Metal/Vulkan rendering, fast ray-traced views, path tracing, simulation and compositing       | Useful for shots, including rigged imports and clip export. Offline export refuses stages needing GPU publication. A supported GPU and its own lighting pipeline make it a poor CPU worker or game oracle |
| [Sculta 36d0cfe](https://github.com/wrong-nebula/sculta/tree/36d0cfe89252ebdfd3bd8918f3783af2e897d275/crates/sculta-core/src)    | Double-precision PolyMesh with faces, lineage, materials and named selectors. Pipe language through CLI, MCP or Wasm. See `mesh.rs`, `selector.rs`, `op_cache.rs`                                          | Local BVH Boolean work, copy-on-write rollback and content caching. `render.rs` rasterises four shaded CPU views. GLB and manufacturing exports including STEP                              | Excellent for measured hard surfaces. A closed-solid invariant would reject a useful open hem or hair card. No equivalent dressed character, weighted facial clip and cloth pipeline found                |
| [Meshforge 8dcc83b](https://github.com/PartiiGames/meshforge/tree/8dcc83b6d5d3b51469c922d7f53b5efbeb04b049/crates/meshforge/src) | Flat paired half-edges, stable slots until compaction, corner layers, skins, shapes, actions and scenes. Rust calls, JSON command sessions, CLI and Wasm                                                   | In-memory buffers, filtered predicates on snapped coordinates, optional parallel loops, CPU UV bakes and CLI raster contact sheets. `ops/cloth` has CPU XPBD and optional wgpu acceleration | Closest fit. Test snapping, morph transfer and moving contact. Its own `PARITY.md` marks garment drape partial. Preview shading cannot certify the game look                                              |
| [rust-blender-mcp 531d468](https://github.com/EL4CTEO/rust-blender-mcp/tree/531d46893ca0fafb81dd072b60ead4795e48c072/crates)     | Typed MCP requests to a local bridge. PyO3 drives live Blender data on its main thread. `bridge/src/px.rs` reads buffers in bulk and `geom` analyses arrays in Rust                                        | Batch edits in one undo step, reuse Blender, ask for measurements and render through Blender's cameras and engines                                                                          | Cuts transport and startup on repeated edits. Still pays for Blender's scene, evaluation, serial main thread and render memory. Include a warm worker as a control                                        |

### Blender ideas worth keeping

Study public documentation and published methods. Keep an independent specification and tests for each port.

| Blender behaviour                                                                                                                                                                                                                                                                                                                                                            | Design consequence                                                                                                                 |
| ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------- |
| [BMesh](https://developer.blender.org/docs/features/objects/mesh/bmesh/) has face loops and radial adjacency around edges                                                                                                                                                                                                                                                    | Keep a UV per corner. Distinguish open sheets from accidental holes. Reject unsupported non-manifold edits with the affected edges |
| [Modifiers](https://docs.blender.org/manual/en/latest/modeling/modifiers/introduction.html) are ordered. The [dependency graph](https://developer.blender.org/docs/features/core/depsgraph/) separates originals from evaluated state. [Geometry Nodes fields](https://docs.blender.org/manual/en/latest/modeling/geometry_nodes/fields.html) evaluate in a geometry context | Keep the original and cache derived results. A mask names its domain. A material edit should leave a cloth solve intact            |
| [Relative shape keys](https://docs.blender.org/manual/en/5.2/animation/shape_keys/introduction.html) share a basis. [Armatures](https://docs.blender.org/manual/en/5.1/modeling/modifiers/deform/armature.html) can use named vertex groups                                                                                                                                  | Preserve correspondence, combine rest deltas before skinning and test blended poses. Bake unsupported controls to samples          |
| [Cloth collisions](https://docs.blender.org/manual/en/4.4/physics/cloth/settings/collisions.html) depend on spacing, motion and self-contact                                                                                                                                                                                                                                 | Save the initial panel, attachment weights, collider poses, timestep and final state. Verify the result again after LOD generation |
| [UV unwrapping](https://docs.blender.org/manual/en/5.0/modeling/meshes/editing/uv.html) cuts and flattens charts. [Cycles baking](https://docs.blender.org/manual/en/latest/render/cycles/baking.html) targets UV images or attributes                                                                                                                                       | Preserve authored seams first. For projection record cage, ray limits, target, tangent convention, padding and missed pixels       |
| [Cycles sampling](https://docs.blender.org/manual/en/5.0/render/cycles/render_settings/sampling.html) follows light paths. Noise, bounce limits and denoising affect fine detail                                                                                                                                                                                             | Pin the integrator, samples, seed, colour transform and exposure. Retain raw crops alongside denoised proofs                       |

### Licence and dependency choices

The [Vork licence](https://github.com/voyager-so/vork/blob/21b90120b60bf20b5832d652cdd3612183a06963/LICENSE) explicitly offers **MIT or Apache-2.0**, at the recipient's choice, despite the unrecognised badge. Its [NOTICE](https://github.com/voyager-so/vork/blob/21b90120b60bf20b5832d652cdd3612183a06963/NOTICE) separates dependencies and bundled tools, including Slang, OIDN and Windows runtime files. Do not redistribute its binary bundle on the strength of the root licence.

[Sculta](https://github.com/wrong-nebula/sculta/blob/36d0cfe89252ebdfd3bd8918f3783af2e897d275/LICENSE) is MIT. Meshforge offers [MIT](https://github.com/PartiiGames/meshforge/blob/8dcc83b6d5d3b51469c922d7f53b5efbeb04b049/LICENSE-MIT) or [Apache-2.0](https://github.com/PartiiGames/meshforge/blob/8dcc83b6d5d3b51469c922d7f53b5efbeb04b049/LICENSE-APACHE) and has a NOTICE. [rust-blender-mcp](https://github.com/EL4CTEO/rust-blender-mcp/blob/531d46893ca0fafb81dd072b60ead4795e48c072/LICENSE) is Apache-2.0. Prefer a pinned library dependency for Meshforge. Borrow interaction ideas from the others. If incorporating code, retain MIT copyright and permission notices or follow [Apache section 4](https://www.apache.org/licenses/LICENSE-2.0.html#redistribution) including the licence, applicable notices, marked changes and relevant NOTICE attribution. Check bundled and transitive terms separately.

[Blender is GPL](https://www.blender.org/about/license/). Keep it separately installed and exchange ordinary files through a process boundary. Copy no source, shaders, add-ons, tables, documentation text or tests into the Rust implementation. Record paper references, write equations and fixtures independently and review provenance before accepting a port. Review any distributed Blender-side integration separately. Asset rights are separate too. Keep archive hashes, credits and derivative notices from `people/sources.toml` with the output and require equivalent manifests for motion, textures and targets.

The following shortlist uses published Cargo manifests and the dates of the latest non-yanked releases observed in the registry on 2026-12-31. Recency is a maintenance signal only. Audit the resolved graph, bundled native code, determinism and target support before adoption.

| Job                                                  | Candidate, declared licence and release activity                                                                                                                                               | Decision                                                                                                                                                  |
| ---------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Mesh, CSG, subdivision, UV, LOD, skin, baking, cloth | [meshforge 0.8.0](https://crates.io/crates/meshforge/0.8.0), MIT or Apache-2.0, Dec 2026                                                                                                       | First trial. Disable defaults and enable only needed modules. Test closed Booleans, Catmull-Clark, chart packing, quadric collapse and XPBD separately    |
| Alternative CAD tessellation and subdivision         | [truck-meshalgo 0.5.0](https://crates.io/crates/truck-meshalgo/0.5.0), Apache-2.0, Dec 2026. [opensubdiv-petite 0.3.1](https://crates.io/crates/opensubdiv-petite/0.3.1), Apache-2.0, May 2026 | Truck for CAD tessellation, OpenSubdiv bindings for a native subdivision comparison only                                                                  |
| Unwrap and simplification                            | [xatlas-rs-v2 0.1.4](https://crates.io/crates/xatlas-rs-v2/0.1.4), MIT, Nov 2025. [meshopt 0.7.0](https://crates.io/crates/meshopt/0.7.0), MIT or Apache-2.0, Oct 2026                         | Older unwrap binding and recent simplifier both bring native code. Keep outside the portable kernel                                                       |
| Ray queries and contact                              | [bvh 0.13.0](https://crates.io/crates/bvh/0.13.0), MIT, Oct 2026. [parry3d 0.31.1](https://crates.io/crates/parry3d/0.31.1), Apache-2.0, Sep 2026                                              | Benchmark only if existing bake rays or closest-point queries fall short                                                                                  |
| GLB and texture output                               | [gltf-json 1.4.1](https://crates.io/crates/gltf-json/1.4.1), MIT or Apache-2.0, May 2024. [ktx2-rw 0.2.4](https://crates.io/crates/ktx2-rw/0.2.4), MIT or Apache-2.0, Nov 2025                 | Older releases. Prefer Meshforge's GLB writer, use typed JSON for extension checks. Isolate the native KTX writer. The similarly named `ktx2` is a parser |

## Three rings of scope

1. **Required to retire routine Blender jobs.** Accept bulk geometry and masks, build rings, sweeps, panels, grids, scatter and instances for props, houses, terrain and trees. Weld, bridge, smooth, subdivide, bevel and cut where the recipes need them. Fit a supplied head, transfer weights, shapes and clips, grow guide-based cards, settle garments, preserve folds and simplify by level. Carry two UV sets, bake material channels and visibility, write GLB and KTX2, reload, measure and render. Each pipeline switches only when its own comparison passes.
2. **Later, on evidence.** Automatic charting for difficult meshes, procedural braids and fibre tools, inverse kinematics, layered moving garments, GPU batch bakes, an editor and shared workers across projects. Add a general operator only after two recipes need the same behaviour.
3. **Keep in Blender.** Original organic sculpture, hand retopology, corrective posing, unusual shader graphs, complex hair and cloth failures, rigid-body staging and approved Cycles references. They need artistic control or a mature solver. Keep the existing scripts runnable for comparison. Do not take on a desktop editor, a general node system, a .blend reader or a second production path tracer.

## One path from recipe to game

Start with an unpublished tool crate and private modules. The boundaries below describe dependencies, not a request to publish six crates.

| Boundary                       | Owns                                                                                                                                                                            | Must stay out                                                                            |
| ------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------- |
| `leptoskit_model_core`         | Checked buffers, IDs, transforms, topology, attribute domains, remaps, spatial queries and the Meshforge adapter. Build and run fixtures on `wasm32-unknown-unknown` and native | Files, clocks, global randomness, threads required for correctness, GPU and host plugins |
| `leptoskit_model`              | Recipe validation, evaluation and the scene. Private `ops`, `rig`, `cloth` and `bake` modules consume buffers and return buffers plus diagnostics                               | Paths, sockets, drawing and game-specific character names                                |
| `leptoskit_model_tool`         | CLI, input manifest, file cache, limits, GLB/KTX2 codecs and atomic output. Optional `mcp` exposes the same requests through the existing MCP framework                         | Default CLI installation and app dependency graphs                                       |
| Optional `preview` in the tool | Loads exports through [leptoskit_3d](../../crates/leptoskit_3d/src/gltf/mod.rs), replays game settings and reads frames back                                                    | A replacement shader or a private copy of the loader                                     |
| RPG repository                 | Recipes, named selections, camera and lighting manifests, references, rights, fixtures and thresholds                                                                           | Game presets in public framework types                                                   |

Keep the dependency arrow from the tool to the renderer. Use a separate binary initially, discoverable as `lk model` only when installed. No new default features or dependencies in `leptoskit`, `leptoskit_game`, `leptoskit_3d` or the normal CLI. Exclude experiments from default builds. Compare default and minimal `cargo tree -e features`, clean build timings and stripped native and Wasm example sizes with the base commit. Reject new reachable packages or binary sections. Explain timing noise with repeated clean builds.

Keep Rust handles, solver types and cache layout private. Stabilise only a versioned recipe, diagnostics, units, coordinate spaces and named outputs after two independent assets round-trip. Additive optional fields have specified defaults. Reject unknown operations and incompatible versions. Supply a migration and replay old fixtures before changing semantics.

### Geometry and evaluation

Store immutable indexed polygon buffers with position IDs, face offsets, corner indices and typed attributes on vertices, corners and faces. Keep UVs, split normals and tangent sign at corners. Keep source IDs, skin weights and shape deltas on vertices. Keep material and region on faces. Scene nodes reference geometry, parent transforms, material slots, skeleton, clips and optional cameras or lights. Instances share buffers.

Most scripts generate complete arrays. Construct half-edge adjacency only for edits requiring neighbours, then discard it or cache by topology hash. Return old-to-new IDs and source triangle plus barycentric coordinates for points created by reduction or projection. Reject edits that would discard required attributes. A closed prop must be consistently wound and manifold. A panel can have named boundary loops. A card can be two-sided. Split seams only when flattening for export.

A recipe is an ordered list of named operations. References to earlier results form a directed acyclic graph. Reuse a result by hashing schema, operator version, parameters, seed and exact input hashes. Separate topology, pose, material and picture dependencies. Cache immutable chunks with a byte limit, evict least recently used entries and publish only after validation. A failed edit keeps the previous revision addressable. Reclaim cancelled job buffers. Bound worker count and per-job memory, triangle, ray and iteration budgets before allocation. Start no GPU until a picture is requested.

**Rig and cloth.** Validate an acyclic rest hierarchy, inverse binds, normalised nonnegative weights and monotonic sample times. Transfer on the same side of a seam and renormalise. Apply named position and normal deltas in rest space, then skin. Test against [pose_model](../../crates/leptoskit_3d/src/skeleton.rs) and [shape_model](../../crates/leptoskit_3d/src/morph.rs). Enforce 256 joints per skin and 64 targets per primitive. Measure deformation after the loader's strongest-four compatibility reduction as well as its eight-influence path.

Try Meshforge's [XPBD](https://matthias-research.github.io/pages/publications/XPBD.pdf) with [small substeps](https://mmacklin.com/smallsteps.pdf) first. Preserve the flat cut as rest lengths. Apply anisotropic stretch, shear, bend, moving attachments, friction, body and self-contact in stable order. Calibrate compliance against a hanging strip and a fold over a cylinder. Blender stiffness numbers do not carry across. Reject tunnelling, unbounded stretch, insufficient convergence or unresolved intersections. Keep a hard step cap and return the worst frame and triangle pair. Bake the accepted pose or sampled corrections. No solver ships in the game.

**UV and baking.** Respect authored charts, then unwrap missing ones. Report overlap, flipped islands, texel density and missing cage rays. Rasterise texel centres, trace against a source BVH, bake linear colour, tangent normals, roughness, masks and AO, dilate edges and filter mips in the correct space. Renormalise normals and preserve alpha coverage. Use the game's tangents, UV choice, scatter, sheen and masked hair conventions. Test the actual [KTX2 reader](../../crates/leptoskit_3d/src/ktx2.rs). It requires supported blocks or RGBA, not arbitrary supercompressed Basis payloads.

**Pictures.** Keep a cheap CPU outline and depth view available everywhere. For a game picture, reload the exact shipped bytes into the same World, pose, clip time, camera, lights, sky, [probes](../../crates/leptoskit_3d/src/probes.rs), renderer revision, tier, environment, exposure, tone curve, viewport and AA history. Probes cache transport for static scenery. They cannot bake skin texture maps.

Use [render_to_rgba](../../crates/leptoskit_3d/src/renderer.rs) for stills with a cut. For moving comparisons replay the same preceding frames through `render` and `read_back`. Compare against a second capture from the game at the same pre-UI boundary. Require identical RGBA on a pinned deterministic backend and frame sequence, otherwise investigate before claiming an exact match. Other devices get separately reported error distributions. Shared code guarantees the rendering path. It cannot guarantee identical floating-point pixels on different GPUs.

**Same recipe, same asset bytes.** Lock all inputs by digest, recipe version, codec and tool revisions. Use metres, right-handed Y up and +Z forward for character facing. Convert Blender coordinates once as `(x,z,-y)`, transform binds, normals and animation consistently, and tag image origins. Specify rounding, sort keys, stable tie breaks and fixed reduction trees. Use counter-based random samples indexed by element and sample. Forbid NaNs, normalise negative zero, disable contraction and fast math, and use pinned portable maths for transcendental functions.

Make the canonical export path CPU-only with fixed iteration counts and a deterministic encoder. Sort accessors, chunks and metadata, zero padding and omit host paths and times. Final rounding alone cannot repair a different edge collapse. Run cold, warm and shuffled jobs on x86-64 and arm64 with one and four workers, and run portable kernels in Wasm. Compare hashes per stage and for every delivered byte. On divergence, isolate the first operator, use a scalar portable implementation or a pinned software arithmetic path, and withhold canonical status until hashes agree. GPU drafts and Cycles pictures are outside the byte contract.

## The agent's working loop

Make a small declarative JSON recipe the source of truth. A short CLI invocation validates, runs or queries it. Rust supplies typed implementation and an escape hatch for bulk generators that emit input buffers. Recompiling Rust or sending a million points through chat is too expensive for normal edits. Avoid a second parser, general expressions and mutable selection state. Offer MCP over local stdio for retained sessions with the same schema, operations and error codes. A file must replay in a clean process without the server.

Take named edges and rollback from Sculta, compact command replies and checkpoints from Meshforge, retained views and object IDs from Vork, and batched calls from the Blender bridge. Avoid solid-only defaults, long chains of positional edits, mandatory GPU setup and a shared mutable Blender scene. Teach one loop to all models, including those with weak spatial intuition.

1. `lk model describe fit` returns required slots, units, limits, one valid example and typical failures. `lk model check head.json` resolves a project-local manifest, checks hashes and types and estimates costs without running a solve.
2. `lk model run head.json --out out/head` evaluates a transaction and returns a revision hash, changed results, budgets and the three largest errors. Inputs are read-only. Reject path escapes, arbitrary code, network references and unbounded requests.
3. `lk model query REV ...` reads that immutable revision. Use named selectors and local frames. Request a crop only when a number leaves more than one plausible fix. Edit one input, rerun and compare against the previous revision. The server accepts a patch only with the expected parent revision.
4. `lk model export REV` stages files, reloads and checks them, then publishes atomically. Refuse failed checks with the operation ID, field, measured value, allowed range and a concrete next edit. Store large arrays and pictures by digest outside Git.

| Query after the revision                              | Answer that guides the next edit                                                                                                                                 |
| ----------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `measure jaw --frame skull`                           | Width, height, depth, symmetry error and landmark distances in mm                                                                                                |
| `section head --plane eyes --step-mm 1`               | Ordered cut loops, gaps, thickness and offsets from the reference section                                                                                        |
| `silhouette head --views traces`                      | Per-view mask intersection over union (IoU), symmetric contour distances, worst visible arc and signed pixel offset. Ignore hidden spans                         |
| `penetration sash body --clip sit`                    | Triangle intersections, minimum clearance, self-crossings and worst frame with both surface coordinates. Use signed distance only for a closed oriented collider |
| `budget dressed --all-levels`                         | Triangles, primitives, visible draws by pass, bytes by texture, influences and nonzero shapes after reload                                                       |
| `picture head --camera side --crop mouth --width 512` | Game PNG, depth and object IDs with the camera and render manifest hashes                                                                                        |

### What slice 2 built

Slice 2 isolated the pure CPU deterministic kernel inside `setup/model_tool` as a library target (`--lib --no-default-features`) that builds cleanly for `wasm32-unknown-unknown` with no `std::fs`, `rayon`, `ring`, or `leptoskit_3d` dependencies, and added `reproducibility` verification across host thread counts and Wasm32.

- **Portable kernel boundary.** `block` (`bc5`/`bc7`), `bvh`, `digest` (`sha2` when `host` is off, `ring` on host, verified equal), `glb`, `kernel`, `ktx2` (portable Vulkan format codes and header/level validator), `package` (`Buffers`, `Surface`, `frame`, `measure_triangles`), `pins`, `recipe`, `repro`, `revolve`, `stone`, `strict`, `texture` (linear-light mipmaps, direct BC5/BC7/KTX2, visibility ramp), and `verify` compile with zero warnings under `wasm32-unknown-unknown --lib --no-default-features`. Transcendentals stay pinned to `libm = "=0.2.16"`; host CLI, store, `rayon` pools, renderer preview, and Wasmtime live behind the default `host` feature.
- **Native vs Wasm32 bit-for-bit parity.** `examples/wasm_repro.rs` compiles to an 879 KiB `wasm32-unknown-unknown` module (`900,103` bytes) and runs inside Wasmtime (Cranelift JIT with NaN canonicalization) against the host CPU (`reproducibility [--wasm FILE]`). Every input, welded position buffer, smooth normal buffer, `MikkTSpace` tangent buffer, QBVH UV1 visibility ramp, packed mesh buffer (`pins::REVOLVE`), GLB (`pins::GLB`), slice-1 fixed stone export, individual mip level, combined mip chain (`pins::TEXTURE`), and direct BC5/BC7 KTX2 file (`pins::DIRECT`) matched bit-for-bit across native 1, 2, and 4 threads and Wasm32.
- **Measured hashes, timing and memory.** On Linux x86-64 (8 logical cores, release build, concurrent load average 38–40): native thread sweep ran in `514.9 ms` (1 thread), `539.3 ms` (2 threads), and `624.8 ms` (4 threads) with `14,556 KiB` (14.2 MiB) native-only peak RSS and zero drift; Wasmtime compiled the Wasm32 probe in `2,163.3 ms` and executed the full four-fixture suite in `1,692.2 ms` using `1,152 KiB` initial and `8,640 KiB` (8.44 MiB) peak linear memory (`46,184 KiB` host process peak RSS including JIT compilation). All four pin tables agreed identically on native and Wasm32:

| Fixture and deliverable     | Stage / pin table                         | Native & Wasm32 SHA-256 (identical)                                                    |
| --------------------------- | ----------------------------------------- | -------------------------------------------------------------------------------------- |
| `pigment_colour.rgb8`       | Locked RGB8 input (512 × 256)             | `1f4f66dadcc3529f09a92d1d5ef9cd45ebf0fd951ab4325429be81be0f200819`                     |
| `pigment_normal.rgb8`       | Locked RGB8 input (512 × 256)             | `0862b062928d58e4aae935864388fd16fac44a16469b26ed077c6baed9982c75`                     |
| `beach_stone.glb`           | `REVOLVE[0]` / `GLB[0]` (57.7 kB)         | `9cf88b2f…70cc09` / `873e06a367c0e52ffd9b6c625c64b553739e03800030f21b6487fb4894d97d1b` |
| `beach_stone_lod1.glb`      | `REVOLVE[1]` / `GLB[1]` (10.5 kB)         | `1848807a…6f6463` / `61ac5b27a78e3e2c83fa2cfa7978f44b4a3daccd902bbaea80fa4fd52888ae51` |
| `house_wall_right.glb`      | `REVOLVE[2]` / `GLB[2]` (10.6 kB)         | `5ee5664f…748ae2` / `9f0919e2fafa6119892b5466f41ae980cea1c99f8a7daaf1b7115643c06f464c` |
| `house_wall_right_lod1.glb` | `REVOLVE[3]` / `GLB[3]` (4.3 kB)          | `7ff991c4…8d2faf` / `07038a4a48fc1b2544a7c89009b32b4885022e9f32a7bb2fe817ef3b072facd8` |
| `beach_stone_colour.ktx2`   | `TEXTURE[0]` / `DIRECT[0]` (10 mips)      | `f8a05f07…41c346` / `4c61aec06261112bbb3ac7bbf070993b835034e45265f8eac3828dbe097add1c` |
| `beach_stone_normal.ktx2`   | `TEXTURE[1]` / `DIRECT[1]` (10 mips)      | `50cc9f22…eb7536` / `3c2bc8ee47a61af89c52534d3d64f699fc40196f12b08ba234038b6c1968283d` |
| `prop_visibility.ktx2`      | `TEXTURE[2..3]` / `DIRECT[2..3]` (9 mips) | `caf2a97f…bcae83` / `98ad049e60f69e69d49f90b272fdf5a4ec19f3b2e2f446de218a3bc6cb94fdbf` |

- **Seam-breaking negative cases.** Portable checks in `src/verify.rs` (kept asset-name-free and covered by `recipe_modules_name_no_asset`) and negative tests in `src/repro/tests.rs` intentionally break geometry and determinism and assert structured `verify::Diagnostic` rejections for every case: unwelded pole vertex (coincident duplicate -> `unwelded-seam`; `1e-5 m` crack -> `open-boundary`), unwelded longitude seam vertex (duplicate -> `unwelded-seam`; `1e-5 m` gap -> `open-boundary` and lost closed volume), flipped tangent handedness (`w *= -1` on stone seam and wall -> `flipped-tangent-handedness`), zero/NaN tangent and broken `u = 1 -> 0` UV wrap (`invalid-tangent`), inverted row winding on wall and inside-out stone (`inverted-winding`) and single flipped seam triangle (`tangled-edge`), 1 ULP vertex perturbation and 1 LSB mip texel perturbation (`digest-mismatch` at exact stage and pin), and injected `-0.0` in packed vertex bytes (`uncanonical-zero`).
- **Second CPU architecture.** Slice 5 replayed `reproducibility` on arm64, a Mac mini with an Apple M4. Every digest above, pinned on x86-64, came out the same on 1, 2 and 4 threads and in Wasm32.

### What slice 3 built

Slice 3 built this loop in the private tool for the beach stone and one wall of the round house. The [tool's README](../../setup/model_tool/readme.md) is the reference for its recipe, commands and replies. Where the plan above was open or the build differs, these are the choices.

- **Commands.** `describe`, `check`, `run` and `query` exist on the tool's own executable. `lk model` does not exist yet. `run` stages, reloads, checks and publishes in one transaction, and there is no separate `export`. A revision an agent can query has therefore always passed its checks, and a failed edit leaves nothing half published. `query` takes the output folder and reads its current revision, or an earlier one with `--revision`.
- **Recipe.** Version 1 holds `inputs`, `steps` and `outputs`, and three operations: `revolve`, `texture` and `material`. Both fixtures are rings around an axis, so one shape operation with two profiles builds both. A wear exponent is a field of the `superellipse` profile. The wall lists its rings with the `rows` profile and an arc. The recipe has no `seed`, because no operation draws a random number, and a field with no effect would be refused like any unknown field. An output is one file with a `nodes` list, and a node names its mesh step, its level and its material. The list holds exactly one node today, so a house of several parts becomes more entries and not version 2. A later tool reads a version 1 recipe as it stands and builds the same files. Each level is its own output with its own file and checks. Rows listed bottom to top face away from the axis. The other order is a valid surface too, so `run` and `measure` report the share of the area that faces outward and refuse neither.
- **Inputs.** A lock file beside the recipe lists each outside file with its SHA-256 and size. The only kind is raw 8-bit RGB. The tool reads an input only after it knows that it is a regular file of the declared length. The stone's pigment enters this way, as the bulk generator this section allows. Its generator is the slice 1 port, which stays outside the recipe modules. A test refuses any asset name in those modules.
- **Cache.** The cache is files in the output folder. A key hashes the schema, the operation's pin, its parameters and the digests of its inputs. A pin is the operation's version with the digests of what it writes for the fixtures. A test fails when one of those bytes moves, and the only way to pass it renames every result. So from the renewal on, a changed kernel cannot serve old geometry under a current name, and nobody has to remember to raise a number. Until then an old store is stale, because the test reads the sources and a run does not. The README lists the steps under "Changing an operation". A texture key also holds the identity of its encoder: the pin of the one in the tool, or the SHA-256 of the `ktx` program. The pin of the file writer is part of every revision's name. One entry holds a mesh level as packed vertices with their visibility, behind the digest of its own bytes. One holds the digest of an encoded texture, which lies beside it as the file that revisions link to. Material and node name stay outside a mesh key, so a changed material reuses geometry. Each run first cuts the cache to 256 MiB by least recent use, and then adds its own.
- **Store.** A run holds a file lock for its whole transaction, so writers take turns. That covers making the store, which first writers do once between them. It first clears what an interrupted run left. A revision is removed by one rename, then file by file as its record lists them, and a folder only when it is empty, so what somebody adds on the way goes back. It knows its own leftovers by a random mark that the lock file holds and every temporary name carries, and removes nothing that a run did not write. It holds at most 16 revisions. A run makes room for a new one just before it publishes, oldest first, and never removes the two that `head.json` names. So a failed edit removes none. A revision that is already there counts as published. Published files are compared with the digests in their record before a run answers `unchanged`, and a cache entry is checked against its digest when read. The names in `head.json` and in a record are checked before a path is made of them, so an edited one leads to nothing outside the store. `run --parent REVISION` refuses an edit whose parent was replaced and publishes nothing.
- **Warm worker.** Slice 3 had no process that stays. `serve` is one now: see "What the speed work built". Task C is still measured as a fresh process that reads a populated store.
- **Queries.** `status`, `summary`, `measure`, `budget`, `changes` and `section` exist. `summary` shows what decided a revision: inputs with their digests, the tool, its operations and the encoder. `changes` names an edit by step id and file name, so a step added in front moves no path. `measure` has no local frame. `section` cuts on one axis plane and has no reference section to compare with. `silhouette` and `picture` came with slice 4. `penetration` waits for a recipe with two surfaces.
- **Advice.** The `next` of a failed size check is solved on the real builder and written with the fewest decimals that pass. When one field cannot meet the check, such as one radius for two widths, it says that no value does. Failed checks are listed with the largest miss first.
- **Limits.** The tool checks step count, levels, segments and the triangles of each level before it allocates. It counts the visibility ray tests of the whole recipe before it places a point and refuses more than 2,000,000,000. That was about 14 seconds of one core when every ray was tested against every box, and is well under a second now. `check` reports the count and an estimate. It has no worker or memory budget for each job.

### What slice 4 built

Slice 4 draws a published revision from a locked camera, proves the picture against the game's own way to draw a still, and answers questions about it in pixels. The [tool's README](../../setup/model_tool/readme.md#pictures) is the reference. Where the plan was open or the build differs, these are the choices.

- **Camera.** A camera is a JSON file with its own version, kept apart from the recipe: eye, target, field of view, size, exposure, light, backdrop, floor and edge smoothing. Unknown fields are refused and a fault names its field. It is no part of a recipe, because a view changes nothing that is published and must not rename a revision. The studio has one directional light and the renderer's own surroundings. It has no sky, probes, clip time or pose yet, because no recipe makes anything that moves.
- **Preview.** The preview is the same `leptoskit_3d` renderer with the same loader, so there is no second shader to drift. It is not optional in the build: this private tool has had the renderer since slice 1, and gains nothing from a feature. It opens a device only when a picture is asked for, and everything else still runs without one.
- **Game proof.** Both paths end in one renderer, so comparing its shaders with themselves would prove nothing. What can drift is what each path does before it. The test therefore builds a game `World` with the part, a camera and a light as components, and draws it with `GameRenderer3d`, as many times as the RPG does for its own still. The query's path sends its own operations and draws once. Five views are compared: the stone plain, on a floor with shadow maps, from straight above, with frames mixed over time, and the wall. The bound is zero, and all five are identical on lavapipe. One difference was found and removed: one divided the view direction by its length where the other multiplied by the reciprocal, which left rotations one bit apart and one pixel 1/255 off. A second test holds the two rotations equal without a GPU. The light is the one thing that the game takes from the tool and not from the file: a direction made one long in double precision, so that its length changes nothing. A game that rounds the numbers of the file to single precision first is one pixel and 1/255 away in one of the five views, and the test holds it to that step.
- **What the proof leaves out.** The world holds one part. The RPG's own lights, sky, probes, fog and water are not in it, and the test does not open the RPG. It shows that a picture is what the engine's game host draws of that file with those settings, and not that the part looks right in a scene of the game. The plan asked for a second capture from the game at the same boundary, and that remains to be done on the RPG's side.
- **Queries.** `picture`, `silhouette`, `difference` and `turntable` take a file name and a camera file. `silhouette` reports coverage, a box, a middle and the sides that cut the part off. It draws with the renderer too, so it needs an adapter: the outline and depth view on the CPU that this design asks for everywhere is not built. It has no reference outline yet, so there is no intersection over union. `difference` replaces the worst visible arc with the box of what changed. There is no `--crop`, because a narrower camera does the same and can be kept. There are no depth or object pictures.
- **Pictures in the store.** A PNG is written beside the revisions and goes when its revision goes. An `@` between the part and the camera keeps file names apart, because neither can hold one and a part may hold dots. A reply holds the digest of the pixels, not of the PNG. The published files are proved against their record before anything is drawn.
- **Failures.** The contract is that of slice 3. The `next` of a view that misses the part is a target and an eye that show all of it, from the side the eye was on.

### What the speed work built

Slices 3 and 4 were correct and slow. This work kept what they publish and took out what they did twice, did in another process, or did the long way round. The [tool's README](../../setup/model_tool/readme.md) is the reference. These are the choices.

- **Encoder.** The tool writes BC5 and BC7 itself, and the KTX2 file around them. Before, `ktx` encoded [UASTC](https://github.com/BinomialLLC/basis_universal) and transcoded it, three processes a texture and 83% of the time of a cold stone. Going straight to the format that the graphics card reads is faster and also better, because nothing is lost on the way through a second format. BC7 uses mode 6 and mode 1 of its [eight](https://learn.microsoft.com/en-us/windows/win32/direct3d11/bc7-format-mode-reference). The files are as large as before. `--encoder libktx` keeps the old way for comparison.
- **Names.** The encoder's output for the fixtures is pinned like that of any operation, and the pin is its name in every texture key. The pins of the mips, the meshes and the models did not move, so what changed in a published stone is its three textures and nothing else.
- **Visibility.** The triangles sit in a tree with four children to a node, split by the surface area heuristic, and one comparison tests four boxes or four triangles. The test of a triangle does the same arithmetic in the same order as before, so every published visibility is the same bit for bit. Points are shared out to threads and their answers stay in the order of the points. Nothing is summed across threads.
- **Edits.** A cached texture is the file that a revision publishes, by a hard link. It is read and proved once for an edit instead of four times. Inputs are remembered by what the filesystem says of them, as encoders were. The price is that published textures are read-only.
- **Outlines.** Every picture first needs to know which pixels the part covers. That draw has no textures now. No material that a recipe can make has a say in it, and a test compares both ways.
- **Worker.** `serve` takes the words of the commands, one JSON object a line, so there is no second interface to learn or to keep in step. What it keeps goes by content and never by name or time, and the files are proved for every request. A memory that is wrong could therefore only be one of a file that is unchanged. It answers one request at a time and holds no lock between two.

### What slice 5 built

Slice 5 adds `fit` and `warp` and holds them to a head whose answer is known. The [tool's README](../../setup/model_tool/readme.md#fitting) is the reference. Where the plan was open or the build differs, these are the choices.

- **Fixture.** No rights-cleared face basis was supplied, so the test head is made up: 20,000 welded points, twelve modes square to each other and to every way of moving, turning or scaling a head, 81 marks and five regions. Its sitter has known amounts of each mode, and a face of its own that no mode reaches. Three cameras see it to fit and a fourth is held out. Each stands up to five degrees from where its trace says, or nine for the fourth, and every traced place is up to a quarter of a pixel off. **This shows that the solver finds an answer that is there. It does not show that a real face on a real basis comes out as a likeness.**
- **Fit.** A pass refines each camera on its marks and outline, and then takes one least-squares step for the shape and every camera together. Alternating alone crept, because a nearer camera and a larger head look almost the same. The first three passes use the marks only. The outline is compared from its traced places to the nearest edge where the surface turns away from the eye. Each mode has its standard deviation as a prior and `maxSigma` as a hard bound.
- **Warp.** What is left over becomes pulls at marks and outline places, smoothed by the kernel of a bending plate that dies away after `spreadMm`, 12 when left out. Every pull is multiplied by a factor that is exactly zero on the pins and rises with the distance along the surface. So pins do not drift by rounding either. `regionMaxMm` takes the place of the proposed `lipMaxMm`, because a field of the operation should not know what a lip is.
- **Swapped cameras.** Before the fit, every trace is tried from every declared camera on the neutral shape. A trace that misses by more than 5% of hairline to chin, and by less than half of that from another view's camera, fails as `swapped-camera` with both views and their misses. One that fits nowhere, or whose camera would have to turn more than 20 degrees, fails as `inconsistent-views`. Nothing is published and `head.json` stays. Two cameras close together cannot be told apart.
- **Held-out view.** Its camera is not known exactly either, so it is found from the view's own marks before the error is measured. It moves nothing in the shape.
- **Names and cache.** A fit is cached as its amounts, cameras and report, and a warp as its report. Either names its surface. So an edited warp keeps the fit, and a changed material keeps both. `FIT` and `WARP` have pins like every operation, made on the small lattice of 2,576 points. They are the same on 1, 2 and 4 threads and in Wasm32. They were made on arm64 and have not been replayed on x86-64 yet.
- **Not built.** The `shapes` and `studio` steps of the recipe below, the mouth interior, lids and lashes, and levels of a fitted surface. There is no query for a silhouette against a trace: the overlap is in the report of the fit.

What it finds, in percent of hairline to chin (188 mm). The gates are a mean below 2% and an overlap of 0.96:

| View                              | Marks seen | Mean error after the fit | After the warp | Root mean square | Largest | Overlap of outlines after the fit | After the warp |
| --------------------------------- | ---------- | ------------------------ | -------------- | ---------------- | ------- | --------------------------------- | -------------- |
| Front                             | 76         | 0.110%                   | 0.038%         | 0.051%           | 0.186%  | 0.9993                            | 0.9995         |
| Three-quarter                     | 65         | 0.114%                   | 0.041%         | 0.050%           | 0.137%  | 0.9976                            | 0.9993         |
| Profile                           | 31         | 0.154%                   | 0.056%         | 0.070%           | 0.184%  | 0.9981                            | 0.9995         |
| **Other three-quarter, held out** | 66         | 0.130%                   | **0.054%**     | 0.061%           | 0.164%  | 0.9921                            | **0.9964**     |

The warp moved no point more than 2.25 mm of the 6 allowed, and its 6,107 pinned points by exactly 0. With the front and profile cameras swapped, the front misses by 23.7% from its own camera and by 1.2% from the other. With the front and three-quarter traces swapped, it is 10.1% against 1.2%.

Raking clay was drawn on the M4 through Metal, 768 × 768, from `recipes/clay_portrait/raking.camera.json`. The head covers 28.6% of the picture before and after the warp, and nothing cuts it off. The surface shows no crease at the edge of a pin. A test draws both on any adapter and requires the lit and the dark side.

### What slice 7 built

Slice 7 adds a deterministic cloth panel generator, XPBD textile solver with body/chair/self contact, 4-level `foldArcLength` LOD resampler with clearance projection, and full contact and fidelity auditor in `setup/model_tool/src/cloth.rs` and `src/cloth/`. The [tool's README](../../setup/model_tool/readme.md#cloth-simulation-and-task-j) is the reference.

- **Portable core.** `cloth` (`collider`, `constraints`, `contact`, `fixtures`, `intersect`, `panel`, `resample`, `self_contact`, `silhouette`, `solver`) compiles under `--lib --no-default-features` on `wasm32-unknown-unknown` with pinned `libm` transcendentals and zero host dependencies. A `wasm32-unknown-unknown` Wasmtime test (`cloth_repro_run`) verifies bit-for-bit identical SHA-256 digests across the settled cloth and all four LODs (`pipelineSha256`: `39831dc9…ebb7`) against native 1-, 2-, 4-, and 10-thread runs.
- **Worked Recipe 2 panel, `tucks` mask, and 20,000-triangle posed colliders.** `fixtures` builds a closed outward-wound `16,000`-triangle seated body proxy and a closed `4,000`-triangle swept-frame L-shaped chair collider (`20,000` collider triangles total, zero body-chair overlap) indexed in a 4-wide SAH BVH (`ColliderTree`) with Ericson §5.1.5 closest-point queries and Baerentzen & Aanaes angle-weighted pseudonormals for exact signed distance across faces, edges, and vertices. `panel` drapes the `53 × 49` (`2,597`-vertex, `4,992`-triangle, `0.465 × 1.21 m`) flat-cut sash with symmetric pleated cross-sections and flat-weave UVs over C1 shoulder guide curves, and applies the `tucks` pin mask (`405` hard pins on zero-based rows `0, 1, 25–27, 51, 52`, side patch, and locked ends at weight `1.0`; interior rows at `0.58`).
- **Deterministic XPBD solver and self-contact.** `solver` runs `13` frames at `30 Hz` with `6` substeps per frame (`78` substeps, `4` constraint sweeps per substep) over calibrated woven cotton (`220 gsm`, anisotropic warp/weft compliance, bias shear, Bridson singularity-free dihedral bending with finite-difference-verified momentum-conserving gradients, soft-pin tethers, and infinite mass on hard pins for exact `0.0 mm` drift). Body and chair contacts enforce `gapMm = 5` with Coulomb friction (`2,843` collider contact resolutions during settling), while `self_contact` maintains `selfGapMm = 5` using a deterministic CSR counting-sorted spatial hash (vertex-vertex + vertex-triangle Jacobi repulsion, verified on a compressed two-layer fold test that resolves self-contacts with `0` crossings).
- **4-level `foldArcLength` resampling and clearance projection.** `resample` reparameterizes the settled sash by curvature-weighted fold arc length onto `[[64, 40], [36, 21], [24, 13], [14, 8]]` (`5,120`, `1,512`, `624`, and `224` triangles), projects every level to `clearanceMm = 8` against the body and `5 mm` against the chair with chord-interior and exact `f64` Möller triangle-triangle intersection lift passes, computes `MikkTSpace` tangents, and scores 4-view (`front`, `rear`, `rightShoulder`, `threeQuarter`) `256 × 256` orthographic silhouette `IoU` and surface distance against the settled cloth:

| Mesh    | Grid / cells | Verts | Triangles | Body pen. | Chair pen. | Self-cross. | Min body clear. | Verify clean | Min `IoU` (gate ≥ 0.95) | Mean `IoU` | Surface RMS / p95 |
| ------- | ------------ | ----- | --------- | --------- | ---------- | ----------- | --------------- | ------------ | ----------------------- | ---------- | ----------------- |
| Settled | 53 × 49 vtx  | 2,597 | 4,992     | 0         | 0          | 0           | 5.00 mm         | true         | —                       | —          | —                 |
| `L0`    | 64 × 40      | 2,665 | 5,120     | 0         | 0          | 0           | 8.02 mm         | true         | 0.9913                  | 0.9972     | 0.54 / 0.29 mm    |
| `L1`    | 36 × 21      | 814   | 1,512     | 0         | 0          | 0           | 8.10 mm         | true         | 0.9848                  | 0.9951     | 0.54 / 0.19 mm    |
| `L2`    | 24 × 13      | 350   | 624       | 0         | 0          | 0           | 8.03 mm         | true         | 0.9782                  | 0.9928     | 0.50 / 0.54 mm    |
| `L3`    | 14 × 8       | 135   | 224       | 0         | 0          | 0           | 8.10 mm         | true         | 0.9569                  | 0.9857     | 0.71 / 1.71 mm    |

On the settled sash: hard-pin drift is **`0.000 mm`** (gate `<= 2.0 mm`), free vertices settle `1.41 mm` mean / `6.48 mm` max, and warp stretch is **`0.24%` median / `4.27%` p95** (gate `<= 5.0%`).

- **Negative `contact-failure` cases.** `contact` checks vertex signed distances, exact triangle-triangle intersections against body and chair, spatial-hash non-adjacent cloth self-crossings, open-manifold seams, tangent frames, canonical floats, hard-pin drift, warp stretch, and per-LOD `IoU`. Unit tests and CLI fixtures (`--fixture penetrating`, `--fixture self-crossing`, plus injected `6 mm` pin drift) explicitly fail with `contact-failure` (`47` body penetrations at `-25.0 mm` on `penetrating`, `73` settled / `905` total self-crossings on `self-crossing`, and `pin-drift-exceeded` at `6.0 mm`).
- **CLI surface.** Exposed via dedicated `cloth` and `bench cloth` subcommands (keeping `recipe.rs` and `repro/host.rs` unchanged for conflict-free integration with Slice 6).

### What slice 8 built

Slice 8 adds a deterministic high-to-low surface baker (cage normal projection, cosine-weighted ambient occlusion, and exact 6-pixel gutter dilatation) and a coverage-preserving alpha cutout mip builder and auditor in `setup/model_tool/src/bake.rs` and `src/bake/`. The [tool's README](../../setup/model_tool/readme.md#surface-baking-and-alpha-coverage) is the reference.

- **Portable core.** `bake` (`accel`, `raster`, `ao`, `dilate`, `alpha`, `fixtures`) compiles under `--lib --no-default-features` on `wasm32-unknown-unknown` with pinned `libm` transcendentals and zero host dependencies. A `wasm32-unknown-unknown` Wasmtime test (`bake_repro_run`) verifies bit-for-bit identical SHA-256 digests for the reference patch normal map, AO map, and preserved alpha-card mip chain against native 1-, 2-, and 4-thread runs.
- **Tiled UV rasteriser and cage projection.** Low-poly UV triangles are binned into cache-resident `32 × 32` tiles in ascending face order and rasterised at exact `f64` texel centres with a `1e-7` shared-edge epsilon so interior UV seams never crack. Each covered texel interpolates `(P, N, T, B)` using `MikkTSpace` tangent frames, offsets along `+N` by `cage_m` (`8 mm`), casts inward (`-N`, length `2 * cage_m`) against a 4-wide SAH BVH (`BakeTree`) with deterministic lowest-triangle-index tie-breaking, and encodes the high-poly interpolated smooth normal into OpenGL tangent-space `RGB8`. Missed cage rays fall back cleanly to flat `(128, 128, 255)` and are counted under `cageMissedTexels` and `unmappedTexels`.
- **Cosine-weighted AO and 6 px edge dilatation.** Each covered texel traces 16 deterministic stratified cosine-weighted hemisphere rays (256 precomputed `4 × 4` stratified patterns selected by a pure integer pixel hash, zero runtime trig) with bounded `t_max = 0.2 m` early-out `any_hit` traversal from the projected high-poly surface offset along its outward geometric normal. Exact 6-pixel 8-connected synchronous frontier dilatation fills uncovered gutter rings around every UV island for both normal and AO maps before PNG (`RGB8` / `L8`) or optional direct `BC5` / `BC7` KTX2 encoding.
- **Reference displaced patch.** A `32,768`-triangle analytically displaced patch (Gaussian cavity `-6.8 mm`, dome `+4.8 mm`, damped ripples) baked onto a `512`-triangle flat UV patch at `256 × 256` with `8 mm` cage, `16` AO rays, `0.2 m` radius, and `6 px` padding yields `0` unmapped texels, `0` cage misses, normal angular **RMS `0.253°`** (`mean 0.203°`, `max 3.81°`, gate `<= 5°`), cavity AO mean **`0.741`** (min `0.561`) vs flat rim **`0.9997`**, and `5,520` padded gutter texels eliminating black seams.
- **Alpha cutout mip coverage preservation.** On a deterministic `512 × 512` fine-strand cutout card (`alpha_cutoff = 0.5`, mip 0 coverage `29.86%`), naive 2×2 box filtering collapses coverage to `15.23%` at `16 × 16` (**`-14.63 pp`** drift) and is explicitly rejected with `check-failed`. Per-mip binary-search alpha scaling with alpha-weighted linear RGB downsampling keeps every mip down to `16 × 16` within **`0.18 percentage points`** (gate `<= 3.0 pp`):

| Mip level | Size    | Naive box coverage | Naive drift          | Preserved coverage | Preserved drift | Alpha scale |
| --------- | ------- | ------------------ | -------------------- | ------------------ | --------------- | ----------- |
| 0         | 512×512 | 29.86%             | 0.00 pp              | 29.86%             | 0.00 pp         | 1.000       |
| 1         | 256×256 | 31.25%             | +1.39 pp             | 29.89%             | +0.03 pp        | 0.966       |
| 2         | 128×128 | 26.69%             | **−3.17 pp (fail)**  | 29.86%             | −0.00 pp        | 1.078       |
| 3         | 64×64   | 23.34%             | **−6.52 pp (fail)**  | 29.88%             | +0.02 pp        | 1.146       |
| 4         | 32×32   | 20.21%             | **−9.65 pp (fail)**  | 29.88%             | +0.02 pp        | 1.193       |
| 5         | 16×16   | 15.23%             | **−14.63 pp (fail)** | 29.69%             | **−0.18 pp**    | 1.257       |

- **CLI surface.** Exposed via dedicated `bake`, `bench bake`, and `query coverage` subcommands (keeping `recipe.rs` unchanged for conflict-free rebasing onto Slice 6).

### Worked recipe 1 — clay portrait

The following is the input as it was proposed. Its first two steps are built, with `regionMaxMm` in the place of `lipMaxMm`: see "What slice 5 built" and the [recipe that runs](../../setup/model_tool/recipes/clay_portrait/recipe.json). The local manifest binds `base` to the licensed neutral mesh and expression basis, `traces` to visible front, three-quarter and profile polylines, 68 landmarks plus 13 surface anchors and three perspective camera guesses. It also defines the jaw, ear, lid and mouth regions and a fixed studio. A silhouette cannot recover the hidden side of a face. The template and landmarks constrain that ambiguity.

```json
{
	"version": 1,
	"inputs": "portrait.lock",
	"steps": [
		{
			"id": "fit",
			"op": "fit",
			"mesh": "base",
			"views": "traces",
			"weights": [1, 1, 0.5],
			"cameraDistanceM": 1.32,
			"maxSigma": 2.5
		},
		{
			"id": "head",
			"op": "warp",
			"mesh": "fit",
			"pins": ["eyes", "jaw", "ears"],
			"field": "biharmonic",
			"maxMm": 6,
			"lipMaxMm": 10
		},
		{
			"id": "face",
			"op": "shapes",
			"mesh": "head",
			"basis": "base",
			"names": ["blink", "laugh"],
			"carry": ["lids", "lashes", "mouth"]
		},
		{
			"id": "proof",
			"op": "studio",
			"mesh": "face",
			"material": "clay",
			"views": "traces",
			"sampleWeights": [0, 0.25, 0.5, 0.75, 1]
		}
	],
	"outputs": [
		{
			"file": "clay.glb",
			"nodes": [{ "name": "face", "mesh": "face", "material": "clay" }]
		}
	]
}
```

Alternate camera and identity fits on visible marks before fitting outlines. Apply the same warp to the mouth interior and to each expression endpoint, then subtract the warped neutral to recover deltas. Keep the ears and eyes pinned through the residual fit. The studio samples each channel independently.

```sh
lk model check head.json
rev=$(lk model run head.json --out out/head --print-revision)
lk model query "$rev" silhouette head --views traces
lk model query "$rev" section head --plane eyes --step-mm 1
lk model query "$rev" picture proof --camera side --crop mouth --width 512
lk model export "$rev"
```

If one ear misses only in profile, revisit visibility and camera yaw before moving the skull. If teeth emerge at half laugh, correct the lip roll against the shared mouth anchors. Re-run through all weights, inspect raking clay and require the landmark and silhouette gates below. Reload `clay.glb`, drive its two named shapes and compare against the same studio in Cycles. This is a fit proof. A dressed export still needs the full expression set, eyes, skin and hair.

### Worked recipe 2 — shoulder cloth on a seated man

Use the [actual shoulder cut](https://github.com/leptoskit/rpg/blob/fbc14bb336dad3167c56b767571f98252244c072/art/blender/people/wrap.py). The manifest supplies the man's rig, seated clip, body collision proxy, chair, shoulder guide curves, calibrated cotton and four dressed bases without the sash. The `tucks` mask uses zero-based rows 0, 1, 25–27, 51 and 52 at full weight, other rows at 0.58, then the side patch and locked ends from the pattern. This prevents a rectangle simply sliding off the shoulder.

```json
{
	"version": 1,
	"inputs": "seated.lock",
	"steps": [
		{ "id": "body", "op": "pose", "rig": "man", "clip": "sit", "timeS": 0 },
		{
			"id": "cut",
			"op": "panel",
			"sizeM": [0.465, 1.21],
			"rows": 53,
			"cols": 49,
			"place": "shoulderGuides",
			"on": "body"
		},
		{
			"id": "sash",
			"op": "settle",
			"mesh": "cut",
			"pins": "tucks",
			"material": "cotton",
			"colliders": ["body", "chair"],
			"gapMm": 5,
			"selfGapMm": 5,
			"frames": 13,
			"hz": 30,
			"substeps": 6
		},
		{
			"id": "levels",
			"op": "resample",
			"mesh": "sash",
			"method": "foldArcLength",
			"cells": [[64, 40], [36, 21], [24, 13], [14, 8]],
			"clearanceMm": 8,
			"against": "body"
		},
		{
			"id": "dressed",
			"op": "bind",
			"meshes": "levels",
			"bases": "seatedBases",
			"weights": "shoulderWeights",
			"normalClips": ["sit_down", "sit", "get_up"],
			"material": "cotton"
		}
	],
	"outputs": [
		{
			"file": "seated_L0.glb",
			"nodes": [
				{
					"name": "dressed",
					"mesh": "dressed",
					"level": 0,
					"material": "cotton"
				}
			]
		},
		{
			"file": "seated_L1.glb",
			"nodes": [
				{
					"name": "dressed",
					"mesh": "dressed",
					"level": 1,
					"material": "cotton"
				}
			]
		},
		{
			"file": "seated_L2.glb",
			"nodes": [
				{
					"name": "dressed",
					"mesh": "dressed",
					"level": 2,
					"material": "cotton"
				}
			]
		},
		{
			"file": "seated_L3.glb",
			"nodes": [
				{
					"name": "dressed",
					"mesh": "dressed",
					"level": 3,
					"material": "cotton"
				}
			]
		}
	]
}
```

```sh
lk model check seated.json
rev=$(lk model run seated.json --out out/seated --print-revision)
lk model query "$rev" penetration sash body --clip sit
lk model query "$rev" budget dressed --all-levels
lk model query "$rev" picture dressed --camera rear --crop shoulder --width 512
lk model export "$rev"
```

The grids yield 5,120, 1,512, 624 and 224 triangles before joining the outfit. Check the weave direction in flat coordinates. Transfer weights, compare the surface-following and fitted normals on the sampled clips and recheck contact on every reloaded level. If only L2 clips, redistribute samples across the offending fold and repeat clearance there. If all levels clip, fix the initial placement or pins and settle again. Check the knot in rear light and the fold under it in shade, then compare both sides of the 2, 6 and 20 m switches.

## Performance contract

These are proposed p95 ceilings. Empty cells await the baseline study. A missing operation gets `unsupported` with a reason after inspection. A different task gets a separate row. There is no speedup to claim for either.

Freeze a fixture pack, adapter scripts, expected outputs and SHA-256 manifest before collecting results. Use one host for each comparison, four CPU cores total, 16 GiB available memory and the same supported GPU for picture rows. Record processor class, RAM, GPU, driver, OS, build profile, exact versions, thread limits and power mode. Repeat GPU comparisons on each supported backend. Do not combine numbers from different hardware.

| ID and timed work                                                                                                                                  | Proposed target                                    | Blender 5.1 | Sculta | Vork | Meshforge |
| -------------------------------------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------- | ----------- | ------ | ---- | --------- |
| A. Fresh process through a centred 1 m cube, bounds JSON and exit                                                                                  | 35 ms, 32 MiB peak                                 |             |        |      |           |
| B. Fresh process to both checked beach stone GLBs and textures on disk                                                                             | 1.5 s, 192 MiB peak                                |             |        |      |           |
| C. One warm worker, change stone wear exponent 0.81 to 0.80 and regenerate both meshes, AO and GLBs                                                | 75 ms, 96 MiB resident after idle                  |             |        |      |           |
| D. Eight independent B jobs released together, one worker thread each, four cores shared                                                           | 6 s makespan, 1.5 GiB combined peak, zero failures |             |        |      |           |
| E. Build indexed 257 × 257 height grid from supplied positions, 131,072 triangles, UVs, normals, bounds and GLB                                    | 120 ms                                             |             |        |      |           |
| F. Weld 5,000 duplicated seam points on E at 1 µm, smooth five uniform passes at 0.5 with fixed border and recompute normals                       | 100 ms                                             |             |        |      |           |
| G. One Catmull-Clark step on 128 × 128 quads, then triangulate and simplify to 25,000 triangles with seams locked                                  | 600 ms                                             |             |        |      |           |
| H. Apply eight active shapes and four weights per vertex on 60,000 vertices, 64 joints, 30 poses, read bounds each pose                            | 180 ms                                             |             |        |      |           |
| I. Three-view head, 20,000 vertices, 81 marks per view before masking, 256 outline samples per view, ten fit iterations and one warp               | 2 s                                                |             |        |      |           |
| J. Seated sash above, 2,597 vertices, 20,000 collider triangles, 13 × 6 substeps, self-contact, four resamples and collision report                | 2 s                                                |             |        |      |           |
| K. Bake normal and AO from 200,000 to 20,000 triangles, 1024², 16 cosine rays per covered texel, 0.2 m radius, 8 mm cage, 6 px padding, write PNGs | 5 s                                                |             |        |      |           |
| L. Load an 80,000-triangle dressed GLB with four 1024² maps, inspect budgets, write and reopen it                                                  | 250 ms, 256 MiB peak                               |             |        |      |           |
| M. Resident scene L, one 512² clay preview including readback and PNG                                                                              | 80 ms                                              |             |        |      |           |
| N. Resident scene L, 1920 × 1080 finished game still including history, readback and PNG                                                           | 500 ms                                             |             |        |      |           |
| O. Independent Cycles reference at 1920 × 1080, 64 samples, eight bounces, fixed seed, denoising off                                               | 60 s queue-service goal, external                  |             |        |      |           |

Use release binaries and the cheapest documented route that produces equivalent outputs. Include startup, imports, evaluation, child processes and writes for A, B and D. Use factory startup for Blender and time a persistent Blender bridge separately for C. A cold process has no running service or populated result cache. Report first shader compilation and first GPU allocation separately. Leave the OS file cache alone. For C alternate between fresh parent snapshots so the result is never cached. D uses distinct seeds and output directories. Also run 1, 2 and 4 jobs to find the memory and throughput limit.

For E–L start with the fixture in memory except L, include conversion, force evaluation and consume the result checksum. Disable output caching. Time M–O from the camera request, with a fixed studio, camera, lighting, output transform and pixel format. Record actual AA, samples and passes. A software preview, a game still and a path-traced reference are different deliverables. Only compare like shading and accepted quality. A Vork path trace can be scored against O, but cannot replace the independent gate.

Randomise tool order, run three discarded warm-ups for warm tasks and 30 recorded repetitions per cell. Report median, p95, failures, output bytes, peak process-tree RSS, shared-page-adjusted total where available and GPU allocations separately. Count timeouts as failures. For D include requests per second, per-job p95 and the last completion. Record wall time for the complete path as well as stage timings. Compare decoded geometry, materials and pictures before admitting a time.

Call the experiment worthwhile only if B and D meet their ceilings, B takes at most one fifth of Blender's time and one quarter of its peak memory, and D delivers at least three times Blender's throughput without swapping. Require C to beat warm Blender too. Against the fastest equivalent standalone Rust route, allow at most 10% overhead for validation and reporting. Claim a general speed lead only for rows at least twice as fast as **every** comparable baseline at equal quality. Otherwise name the winning tool and reuse it.

**Measured C, slice 3.** The tool's `bench` command ran the edit 30 times after 3 warm-ups. Each turn copies a fresh snapshot of the parent store and starts a new release process, so the edited result is never cached. The time runs from starting the process to its exit. Memory is the process's own peak resident size. It started no encoder, so it is the whole process tree. The host was an Intel Xeon at 2.20 GHz with eight logical cores and 32 GiB, Linux x86-64, pinned to four cores. Other agents build on it, so every number stands beside the load average of its minute.

The first three rows were measured before an independent review of slice 3. `bench` did not record the load average then.

| Code                    | Load average, 1 minute           | Median  | p95     | Max     | Peak memory |
| ----------------------- | -------------------------------- | ------- | ------- | ------- | ----------- |
| Before the review       | Not recorded, quiet              | 44.6 ms | 45.8 ms | 46.0 ms | 7.5 MiB     |
| Before the review       | Not recorded, other builds       | 52.7 ms | 74.5 ms | 74.8 ms | 7.5 MiB     |
| Before the review       | Not recorded, worst of ten       | 91.5 ms | 119 ms  | 120 ms  | 7.5 MiB     |
| Before the review       | 42                               | 92.2 ms | 118 ms  | 210 ms  | 7.7 MiB     |
| With the review's fixes | 42, straight after the row above | 88.9 ms | 119 ms  | 155 ms  | 8.0 MiB     |
| Before the review       | 46                               | 112 ms  | 301 ms  | 320 ms  | 7.8 MiB     |
| With the review's fixes | 46 to 49, straight after         | 144 ms  | 486 ms  | 569 ms  | 8.0 MiB     |

C met 75 ms and 96 MiB on a quiet host before the review, with memory to spare and 39% of the time to spare. The reviewer could not repeat that figure: at load averages of 30 to 66 the medians were 147 to 284 ms. The margin does not survive a host that other builds share, and the host has not been quiet since, so C is not measured on a quiet host for the code as it is now.

What the review's fixes cost was measured another way. The processor time of the same edit is steadier than its time from start to exit. At a load average of 56 the median of 30 was 76 and 77 ms before the fixes and 82 and 83 ms with them, in two rounds each. That is about 6 ms, or 8%. About 4 ms of it is the SHA-256 of the three reused textures, which are now proved against their digests before they are copied. The quiet median for this code is therefore probably near 48 ms. That is an estimate and not a measurement.

The digest of the encoder program would have cost far more: about 25 ms for the 2.5 MB of `ktx`, on a processor without SHA instructions. The store remembers that digest with the file's device, inode, size and times, and takes it again only when one of them changes.

About 23 ms of the quiet 45 ms is the 32 visibility rays at each point, tested against every triangle. A tree over the triangles would remove most of it. The Blender, Sculta, Vork and Meshforge cells are still empty, so "beat warm Blender" is not shown.

**Measured M, slice 4.** `bench FOLDER PART --camera FILE --clay` keeps the part loaded and times 30 requests after 3 warm-ups, from reading the camera file to the PNG on disk. Each is one 512 × 512 frame with four samples in each pixel. The host is the one of task C. It has no GPU, so Mesa's lavapipe 26.3.2 drew on four of its cores. The picture is smaller work than the row names: scene L has 80,000 triangles, and a recipe can publish 21,845 a level at most.

| Scene                                   | Load average, 1 minute | Median | p95      | Least  | First picture | Peak memory |
| --------------------------------------- | ---------------------- | ------ | -------- | ------ | ------------- | ----------- |
| Beach stone, 1,496 triangles            | 47                     | 106 ms | 496 ms   | 56 ms  | 1,482 ms      | 113 MiB     |
| Beach stone again                       | 49                     | 109 ms | 274 ms   | 64 ms  | 726 ms        | 113 MiB     |
| The same at 104 × 106, 21,840 triangles | 46                     | 362 ms | 1,176 ms | 155 ms | 676 ms        | 124 MiB     |
| The same again                          | 48                     | 654 ms | 1,162 ms | 190 ms | 1,590 ms      | 130 MiB     |

M misses 80 ms on this host. The least of the 30 is under it for the stone and not for the larger part. Drawing is 73 to 92% of the time, so a GPU decides this row. Encoding the PNG takes 1.4 ms, and the digest of the pixels about 20 ms on a processor without SHA instructions.

**Measured N, slice 4: needs a GPU that this host lacks.** It was measured on one later: see "Measured N, on a GPU" below. A still with history is 65 frames of 1920 × 1080. One trial on lavapipe took 174 seconds, which says nothing about a target of 500 ms. The command to run on a machine with a GPU, after the two that make the store:

```sh
cp -r setup/model_tool/recipes/beach_stone work && "$tool" stone-inputs work
"$tool" run work/recipe.json --out store
sed 's/"name": "review"/"name": "still"/; s/"size": \[512, 512\]/"size": [1920, 1080], "edges": "overTime", "ground": true/' \
	work/review.camera.json > work/still.camera.json
"$tool" bench store beach_stone.glb --camera work/still.camera.json
```

A fresh process costs far more than either row: 1.1 to 2.8 seconds for the clay picture, most of it opening the device and compiling shaders. An agent that looks often would gain more from a process that stays than from a faster frame. `serve` is that process now.

**Measured again, after the speed work.** The host is an Intel Xeon at 2.30 GHz with four cores and 16 GiB, which has SHA instructions and no GPU. Nothing else ran on it. Before is the tool as slices 1 to 4 left it, built and measured on the same host, so these numbers do not compare with the tables above. Release builds, and medians where a number of times is given. The 128 stones and the 16 pictures ran once.

| Work                                                                                 | Before                        | Now               | Target           |
| ------------------------------------------------------------------------------------ | ----------------------------- | ----------------- | ---------------- |
| B, one stone from an empty store, 14 times                                           | 706 ms                        | 24.8 ms           | 1.5 s            |
| B, peak memory of the tool                                                           | 9.6 MiB and 9 other processes | 9.5 MiB and none  | 192 MiB          |
| D, eight stones at once with one thread each, until the last is done, 5 and 20 times | 1,613 ms                      | 108 ms            | 6 s              |
| D, peak memory of the eight tools together                                           | 77 MiB and the encoders       | 74 MiB            | 1.5 GiB          |
| 128 stones, each with a pigment of its own, four at a time                           | 22.98 s                       | 1.69 s            |                  |
| C, fresh process, 30 times: median, p95, peak memory                                 | 21.0 ms, 21.6 ms, 7.7 MiB     | 9.8, 10.3, 8.9    | 75 ms, 96 MiB    |
| C through `serve`, 36 edits                                                          | No such process               | 8.2 ms            | 75 ms            |
| The 16,777,216 rays of K past 200,000 triangles, four threads and one                | About 50 minutes, by estimate | 0.96 s and 3.2 s  | 5 s for all of K |
| M on the stone, 30 times: median, p95                                                | 6.9 ms, 7.9 ms                | 5.5 ms, 6.5 ms    | 80 ms            |
| One 512 × 512 picture with textures, fresh process                                   | 341 ms                        | 258 ms            |                  |
| The same through `serve`: another camera, and the same camera again                  | No such process               | 85 ms and 1.0 ms  |                  |
| 16 such pictures at once, 16 processes against one worker: time, peak memory         | 3,175 ms, 1,981 MiB           | 1,955 ms, 139 MiB |                  |

**Measured I, slice 5.** `bench fit` holds the made-up head in memory and times 30 turns after 3 warm-ups: the fit, the warp, normals, tangents, 32 rays of open sky at each point, packing and the digest. Every turn must give the same digest. The host is a Mac mini with an Apple M4, ten cores and 16 GiB, macOS 27, release build. Its load average was 3 to 4 from other work.

| Threads | Median | p95    | Fit   | Warp  | Shade and pack | Peak memory, with making the head |
| ------- | ------ | ------ | ----- | ----- | -------------- | --------------------------------- |
| 10      | 136 ms | 138 ms | 39 ms | 42 ms | 55 ms          | 268 MiB                           |
| 4       | 144 ms | 145 ms | 39 ms | 45 ms | 60 ms          | 268 MiB                           |
| 1       | 281 ms | 284 ms | 92 ms | 98 ms | 90 ms          | 266 MiB                           |

I meets its 2 seconds. No other tool was given the same task, so nothing here compares them.

**Measured N, on a GPU.** The command above for N, on the same Mac through Metal: 1920 × 1080, edges mixed over time, with the floor and its shadow.

| Beach stone, 1,496 triangles, 30 times after 3 | Median | p95    | Draw and read back | PNG and digest | Opening | First picture | Fresh process | Peak memory |
| ---------------------------------------------- | ------ | ------ | ------------------ | -------------- | ------- | ------------- | ------------- | ----------- |
| N                                              | 122 ms | 122 ms | 118 ms             | 2.6 ms         | 21 ms   | 2,327 ms      | 187 ms        | 141 MiB     |

N meets its 500 ms, on far fewer than the 80,000 triangles that the row names, because a recipe cannot make that many. The first picture compiled the shaders on a machine that had not seen them. The five fresh processes after it took 187 ms at the median and 2,922 ms at most.

**Measured J, slice 7.** `bench cloth` holds the `20,000`-triangle posed seated body (`16,000`) and chair (`4,000`) collider meshes in memory and times the full Task J pipeline: building both 4-wide SAH collider BVHs, generating the `53 × 49` (`2,597`-vertex) draped shoulder sash panel, running `13 × 6 = 78` XPBD substeps with woven cotton constraints, `5 mm` body/chair collision + Coulomb friction and `5 mm` spatial-hash self-contact, resampling all four `foldArcLength` LODs (`64×40`, `36×21`, `24×13`, `14×8`) with `8 mm` clearance projection and `MikkTSpace` tangents, and running the full contact + 4-view silhouette `IoU` report. Measured on the same Mac mini (Apple M4, 10 cores, 16 GiB, macOS 27.0.1, release build, load average `3.3–4.8`). Every thread count and `wasm32-unknown-unknown` produces the exact same `pipelineSha256` (`39831dc9…ebb7`, `0` penetrations, `0` self-crossings, `0.0 mm` hard-pin drift, `4.27%` p95 warp stretch):

| Run (threads, repetitions after warm-ups) | Median   | p95        | Collider BVH | Panel   | Settle (78 substeps) | 4-LOD resample | Contact & `IoU` report | Peak RSS (incl. colliders) |
| ----------------------------------------- | -------- | ---------- | ------------ | ------- | -------------------- | -------------- | ---------------------- | -------------------------- |
| 10 threads, 30 reps after 3               | 240.0 ms | 254.4 ms   | 4.3 ms       | 8.3 ms  | 177.2 ms             | 22.8 ms        | 27.1 ms                | 28.6 MiB                   |
| 4 threads, 10 reps after 3                | 407.5 ms | 477.3 ms   | 5.6 ms       | 15.4 ms | 304.0 ms             | 39.7 ms        | 35.0 ms                | 34.3 MiB                   |
| 1 thread, 5 reps after 1                  | 885.2 ms | 1,062.1 ms | 8.7 ms       | 34.3 ms | 685.2 ms             | 100.5 ms       | 49.5 ms                | 35.5 MiB                   |

J meets its 2 s ceiling with **7.9× headroom** on 10 cores (`254.4 ms` p95), **4.2× headroom** on 4 cores (`477.3 ms` p95), and **1.9× headroom** even on a single core (`1.06 s` p95), using under `36 MiB` peak RSS.

**Measured K, slice 8.** `bench bake` runs the full Task K pipeline on a `200,000`-triangle sculpted high-poly surface baked onto a `20,000`-triangle UV-mapped low-poly surface at `1024 × 1024` (`948,320` covered texels, `16,121,440` rays = `8 mm` cage + `16` cosine-weighted `0.2 m` AO rays per covered texel, `6 px` gutter padding across `39,548` texels, encoding and writing `normal.png` RGB8 and `ao.png` L8 to disk). Measured on the same Mac mini (Apple M4, 10 cores, 16 GiB, macOS 27.0.1, release build, load average ~4). Every thread count produces bit-for-bit identical digests (`normal`: `f182fe7a…8efc`, `ao`: `f873a320…f068`, `0` unmapped texels, `0` cage misses):

| Run (threads, repetitions after warm-ups) | Median   | p95      | BVH build | Raster + cage + 16 AO rays | 6 px dilate | PNG encode & write     | Throughput   | Peak RSS (incl. mesh build) |
| ----------------------------------------- | -------- | -------- | --------- | -------------------------- | ----------- | ---------------------- | ------------ | --------------------------- |
| 10 threads, 30 reps after 3               | 370.7 ms | 376.8 ms | 23.2 ms   | 340.1 ms                   | 3.2 ms      | 3.1 ms                 | 43.5M rays/s | 203.6 MiB                   |
| 4 threads, 10 reps after 3                | 687.5 ms | 724.4 ms | 30.4 ms   | 650.9 ms                   | 3.2 ms      | 3.1 ms                 | 23.5M rays/s | 196.9 MiB                   |
| 1 thread, 3 reps after 1                  | 2,436 ms | 2,436 ms | 76.3 ms   | 2,351 ms                   | 2.9 ms      | 4.6 ms                 | 6.6M rays/s  | 176.3 MiB                   |
| 10 threads + BC5/BC7 KTX2, 5 reps after 1 | 388.1 ms | 395.1 ms | 23.6 ms   | 338.6 ms                   | 3.2 ms      | 3.2 ms (+18.4 ms KTX2) | 41.5M rays/s | 210.4 MiB                   |

K meets its 5 s ceiling with >13× headroom on 10 cores (`376.8 ms` p95), ~7× headroom on 4 cores (`724.4 ms` p95), and >2× headroom even on a single core (`2.44 s`).

What these rows do not show:

- **J has no external baseline or animated clip yet.** Slice 7 runs the full Task J workload on the posed synthetic 20,000-triangle seated body and chair fixture and clears 2 s by nearly 8× on 10 cores, but Blender was not timed on the same fixture yet and rigged clip binding (`bind`) awaits Slice 6 integration.
- **K has no external baseline yet.** Slice 8 runs the complete Task K pipeline on the synthetic 200k-to-20k surface and clears 5 s by an order of magnitude, but Blender and Meshforge were not timed on the same fixture yet.
- **M is on 1,496 triangles**, not the 80,000 of the row, as before.
- **A picture with textures from a new camera is four times faster, not more.** 82 of its 85 ms are lavapipe drawing it. Only a GPU changes that.
- **No other tool was measured**, so nothing here says that C beats a warm Blender.

## Can an agent make a better asset?

Freeze the following tasks with rights-cleared source inputs, approved target pictures, fixed lights and camera matrices. Hide reference geometry, held-out poses and a fourth camera from the agents. Score the reopened files. Use the same external scorer, Blender reference harness and game build for both authoring routes.

| Task                                                                | Automatic acceptance on top of a successful reload                                                                                                     | Blind inspection                                           |
| ------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------ | ---------------------------------------------------------- |
| Beach stone and a timber wall with a cut opening                    | Symmetric surface p95 ≤ 0.5 mm on stone and 3 mm on wall, no unintended boundary, IoU ≥ 0.98, correct grip and opening                                 | Worn silhouette, scale and edge highlights                 |
| Clay head, neutral, blink and laugh                                 | Per-view mean visible landmark error < 2% of hairline-to-chin height, IoU ≥ 0.96 on visible clay, no lip or lid crossings at quarter steps             | Same person, skull depth, lid seal, cheeks and teeth       |
| Weight a shoulder and retarget a two-second walk into a seated hold | At 30 Hz, joint endpoint RMS ≤ 5 mm, planted foot drift ≤ 10 mm, no missing channels, weight sums within 0.0001                                        | Shoulder volume, foot contact, smooth hand and hip arcs    |
| Seated sash and four dressed levels                                 | No body or self-crossings on sampled poses, pin drift ≤ 2 mm for hard pins, 95th percentile warp stretch ≤ 5%, IoU ≥ 0.95 for each LOD at its switch   | Fold weight, knot, grain, sliding and popping in motion    |
| Bake skin, cotton and alpha hair cards, then light the portrait     | No unmapped required texels, normal angular RMS ≤ 5°, hair coverage within 3 percentage points per mip, lip/skin luma ratios within 5 points of target | Highlight breakup, pores, curls and cloth in sun and shade |

Use 100,000 area-weighted samples per surface in both directions, in fixed world coordinates. Rasterise masks at 1024² with identical crops. For every task require a valid manifest, no missing textures or non-finite values and the fixture's triangle, draw and byte caps. The ordinary character defaults are 80,000 / 25,000 / 8,000 / 2,500 triangles and 57 / 25 / 0 / 0 distinct moving face and pupil channels. Honour explicit profile exceptions. The walking cap is 12 / 6 / 6 / 6 primitives. Count seated props separately. Report measured renderer draws as well as primitive count.

Give each threshold one point and report the percentage passed. A broken export, missed hard limit or failed geometry condition fails the run regardless of averages. Compare each aligned render with the target using mask IoU and mean absolute display RGB error on the fixed subject crop, scaled to [0,1]. Require error no worse than the approved Cycles-to-drawing error plus 0.02 and game-to-Cycles error ≤ 0.05. Report separate eye, lip, cloth and hair crops so background cannot hide a failure. Freeze these proposed tolerances on a pilot before comparison.

Run DeepSeek V4.1 Flash, Claude Sonnet 5.6 and Gemini Helium on each task in both tools, five fresh sessions each, 150 runs in total. Give every model identical briefs, assets, tool documentation for both routes, worked-example allowance, 24,000 generated tokens, 40 tool calls, 12 pictures and 30 minutes. Restrict execution to the assigned route. Counterbalance order, record exact model revisions and settings, and log time to first valid export, retries, tokens, memory and failures. No fixes by a human.

Three independent reviewers see the target and randomised A/B stills and clips stripped of author and tool identity. Keep provenance in a separate key. Ask which is closer, allow ties and record unacceptable defects. Show target versus Cycles and Cycles versus game separately. A run passes with all automatic gates and at least two acceptable votes at both stages. Require four of five passes **per model per task**, no lower pass count than Blender and at least half of paired preferences counting ties as half. Publish raw counts and paired uncertainty intervals. Five repeats are a screening test. Repeat close results before claiming superiority.

## Order of work and stop conditions

Each row is one bounded assignment. Start the next only when its input exists. Keep test data and pictures outside Git.

| Slice                 | Deliverable and exit test                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      |
| --------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1. Beach stone        | One private executable, no language or daemon. Reproduce [props/shape.py and skin.py](https://github.com/leptoskit/rpg/tree/fbc14bb336dad3167c56b767571f98252244c072/art/blender/props) with a Rust ring builder and the pigment maths isolated from the modules that import `bpy`. Include generation time. Use 34 × 23 and 14 × 8 segments with shared poles, 1,496 and 196 triangles, 512 × 256 maps, 32 visibility rays per vertex and the UV1 visibility ramp. Write both GLBs, tangents and external KTX2 maps. Reload and reproduce `props/build.py` checks for identity grip, one primitive, 80 × 30 × 60 mm within 6 mm and ≤ 1,550 / 220 triangles. Run B and D against Blender and direct Meshforge, and inspect the game picture. Blender participates only on the comparison side |
| 2. Reproducibility    | Replay that fixture on both CPU architectures and the geometry subset on Wasm. Compare hashes, memory and a seam-breaking negative case. Built for x86-64 (1/2/4 threads) and `wasm32-unknown-unknown` in Wasmtime and, since slice 5, for arm64, with seam-breaking negative tests: see "What slice 2 built"                                                                                                                                                                                                                                                                                                                                                                                                                                                                                  |
| 3. Recipe and queries | Encode the stone and one wall without hard-coded object names. Prove a failed edit rolls back, a changed material reuses geometry and C meets its target. Built: see "What slice 3 built" and "Measured C"                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                     |
| 4. Game proof         | Replay a locked camera on the same GLB through the game and the optional preview. Diff the RGBA buffers and record M and N. Built: see "What slice 4 built", "Measured M" and "Measured N, on a GPU"                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                           |
| 5. Face fit           | Fit the three outlines on the supplied basis. Report held-out error, raking clay and I. Reject a swapped camera. Built on a made-up head, and not yet on a real basis: see "What slice 5 built" and "Measured I"                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| 6. Rig and shapes     | Round-trip blink, laugh, arm and walk fixtures, compare 30 poses including compatibility weights and reject lost targets                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                       |
| 7. Cloth              | Run J on the actual cut, test all four levels through the seated hold and record contact failures. Keep the Blender solve if any level fails. Built on the posed `53 × 49` (`2,597`-vertex) seated shoulder sash and `20,000`-triangle body + chair collider (`0` body/chair penetrations and `0` self-crossings across settled cloth and `L0..L3`, `0.0 mm` hard-pin drift, `4.27%` p95 warp stretch, `0.9569–0.9913` min LOD `IoU`, negative `contact-failure` cases, Wasm32 parity, and Task J `254.4 ms` p95 on M4 vs 2 s target): see "What slice 7 built" and "Measured J, slice 7"                                                                                                                                                                                                      |
| 8. Surface            | Bake one reference patch and card through K and inspect mip coverage. Run the full material task only after the patch passes. Built on a reference displaced patch (`0.253°` normal RMS, `0` unmapped texels), a fine-strand alpha card (`0.18 pp` max preserved drift vs `-14.63 pp` naive collapse), and Task K (`376.8 ms` p95 on M4 vs 5 s target) with Wasm32 parity: see "What slice 8 built" and "Measured K, slice 8"                                                                                                                                                                                                                                                                                                                                                                  |
| 9. Agent trial        | Run the paired suite. Add a retained MCP transport only if session setup or repeated transfers dominate the trace                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                              |

Cut the custom tracer, editor, general scripting, automatic rigging and GPU solver first. If direct Meshforge meets the bar, keep only recipes, checks and game previews. If a warm Blender queue removes the bottleneck, keep that queue for the expensive stages. If identity, contact, rights or reproducibility fails, hold back that pipeline regardless of speed. The achievement worth shipping is a shorter path to an approved game asset.
