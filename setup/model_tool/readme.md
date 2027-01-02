# Model tool

This private executable is where the [modelling engine](../../docs/design/modelling-engine.md) is tried out. It does two things:

- It evaluates a **recipe**, a JSON file that describes an asset, into checked GLB and KTX2 files, and answers questions about the result as JSON. It draws the result from a **camera** file with the renderer the game uses, and compares two revisions picture by picture. This is slices 3, 4 and 5, and the part an agent uses.
- It settles deterministic woven cloth over posed collision meshes (`cloth`, `bench cloth`) with body/chair/self contact, 4-level fold-arc-length LOD resampling, clearance projection, silhouette `IoU` scoring, and `contact-failure` auditing. This is slice 7.
- It bakes deterministic high-to-low tangent-space normal and cosine-weighted AO maps (`bake`, `bench bake`) and generates/audits coverage-preserving alpha cutout mip chains (`query coverage`). This is slice 8.
- It keeps the fixed `stone` command of slice 1, which builds the [RPG beach stone](https://github.com/leptoskit/rpg/tree/fbc14bb336dad3167c56b767571f98252244c072/art/blender/props) without a recipe. The stone recipe must give the same five files, byte for byte.

Run from the workspace root. The tool encodes textures itself and needs no other program. `ktx` of [KTX-Software](https://github.com/KhronosGroup/KTX-Software) is only for comparing with it, as [Encoders](#encoders) explains; the files here were checked with version 4.4.2. Only pictures need a GPU or a software Vulkan adapter, as [Pictures](#pictures) explains.

```sh
export CARGO_BUILD_JOBS=4
devenv shell -- mbx build --release -p leptoskit_model_tool
tool=target/release/leptoskit_model_tool
devenv shell -- mbx test --release -p leptoskit_model_tool -- --include-ignored
```

Tests marked as ignored need `ktx`, or something to draw with. The others run anywhere.

The tool also provides `"$tool" reproducibility [--wasm FILE]` to verify all pinned digests across 1, 2, and 4 host threads and against the portable `wasm32-unknown-unknown` kernel running in Wasmtime, reporting per-stage SHA-256 hashes, timings, and peak memory.

## The loop for an agent

1. `"$tool" describe` prints the recipe's fields, units, limits, commands and three worked recipes. `"$tool" describe revolve` prints one operation, and `"$tool" describe camera` prints the camera file and the questions that use it.
2. `"$tool" check RECIPE` validates the recipe and its inputs. It says what a run would build and how much work that is. It builds nothing.
3. `"$tool" run RECIPE --out FOLDER` evaluates the recipe as one transaction and publishes a revision. Add `--parent REVISION` to publish only if that revision is still the current one.
4. `"$tool" query FOLDER QUESTION` reads a revision. Edit the recipe, run again, and ask what changed, in the numbers or in the picture.

An agent that goes round this loop more than once should keep one process for all of it: see [One process for many requests](#one-process-for-many-requests).

Every command prints one JSON object on standard output, also when the command is mistyped. It holds `"ok": true` and the answer, or `"ok": false` and an `error`. The exit status is 1 on failure. Add `--pretty` to indent a reply.

### The recipe

A recipe is an ordered list of named steps and the files they publish. Lengths are metres, angles are degrees, and +Y is up. Sizes in checks are millimetres. A step may name only earlier steps. Unknown fields, unknown operations and other versions are refused, and so is a step or level that nothing uses. A key that appears twice in one object is refused too, and so are two files whose names differ only by case.

| Operation  | Makes                                                                                                                                  |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| `revolve`  | A welded surface of rings around the up axis, one mesh per level. Smooth normals, corner tangents and open-sky visibility come with it |
| `fit`      | The shape of a locked basis, and the cameras, that explain marks and outlines traced in several views: see [Fitting](#fitting)         |
| `warp`     | A smooth move of a fitted surface towards what the fit left over, with regions that do not move at all                                 |
| `texture`  | One KTX2 file with its mips, from locked pixels or from the built-in visibility ramp                                                   |
| `material` | Roughness, an optional colour factor and the textures of a surface                                                                     |

`revolve` has two profiles. `superellipse` is a rounded solid between two poles, with exponents for wear, lobes, taper, tilt and twist. `rows` lists each ring as a radius, a height and a texture coordinate. Add `arcDeg` for an open arc. The [beach stone](recipes/beach_stone/recipe.json) uses the first and a [wall of the round house](recipes/house_wall/recipe.json) uses the second. Neither name appears in the Rust modules that evaluate recipes, and a test holds them to that.

**Which side is the front.** Columns run with the angle, from +X towards −Z, and rows run in the order the recipe lists them. Rows listed bottom to top face away from the axis. Rows listed top to bottom face it. Both are surfaces someone may want, so neither is refused. Instead `run` and `measure` report `outwardShare`, the share of the area that faces away from the middle of the part, and `measure` reports `volumeM3` for a closed surface. A negative volume is a solid turned inside out.

An output is one file. Its `nodes` list names what the file holds: the node's name, the step that makes its mesh, a level and a material. The list holds exactly one node today. It is a list so that a file of several parts will not need a new recipe version. Optional `checks` are measured on the file after the game loader has read it back. A failed check publishes nothing.

**Later versions.** A tool that allows more nodes or more operations reads a version 1 recipe as it stands and builds the same files. A recipe that uses anything this tool does not know must state a later `version`, and this tool refuses it with `unsupported-version`.

### Fitting

`fit` finds a shape that somebody drew or photographed from several sides. It needs two locked files:

- A **basis**: a neutral surface, the ways it varies with one standard deviation of each, the points that the marks sit on, and named regions.
- **Traces**: for each view, where those marks are in the picture, `null` for the ones that are hidden, the outline of the whole thing, and about where the camera stood.

It moves the cameras and the shape in turns until both explain the marks and the outlines, and holds every mode within `maxSigma` standard deviations. `warp` then takes up what no mode can reach. It bends the surface as a thin plate bends. The regions in `pins` do not move at all, no point moves farther than `maxMm`, and `regionMaxMm` gives a region a limit of its own. Triangles that would turn over stop the run. `"$tool" describe fit` has both file formats to the byte, and `"$tool" describe warp` the fields.

**Judge a fit by a view it was not given.** Traces can hold views under `heldOut`. They move nothing in the shape. Their camera is found from their own marks, and the report says how far the marks and the outline are off. Errors are in percent of a distance that the basis names, which for a head is hairline to chin. A run replies with the means under `solves`, and `query FOLDER summary` holds all of it, with every camera and the amount of every mode.

**A swapped camera is refused.** If two views carry each other's camera or each other's traces, a fit would still answer, with a face that belongs to nobody. Before it fits anything, the tool looks at every trace from every declared camera. When another view's camera explains it far better than its own, the run fails with `swapped-camera`, names both views and what each misses by, and publishes nothing. A view that fits no camera near its own, such as a mirrored picture, fails with `inconsistent-views`. Two cameras that stand close together cannot be told apart this way.

The [clay portrait](recipes/clay_portrait/recipe.json) fits a made-up head. Nobody's face is in it, so it needs no rights, and the right answer is known:

```sh
cp -r setup/model_tool/recipes/clay_portrait work && "$tool" head-inputs work
"$tool" run work/recipe.json --out store
"$tool" query store picture portrait.glb --camera work/raking.camera.json --clay
```

The camera lights the clay from the side, where light grazes the surface and shows every dent. An edit of the warp keeps the fit: `reused` lists it.

### Inputs

A recipe reads outside files only through a lock file, named by `inputs` and kept beside the recipe. The lock lists each file with its SHA-256 and size. A run refuses a file that is missing, that leaves the recipe's folder by its path or through a link, or whose bytes no longer match. The error prints the digest it measured, so an intended change is one edit to the lock. The pixels are proved a second time as they are read for the encoder, so a file that changes during a run stops that run, and nothing made from it is kept.

An input whose digest was taken once is not read again until something about the file changes. The store remembers the digest in `inputs.json` with the file's device, inode, size and times. It remembers only a file that had been left alone for two seconds, because a file that changes twice within one tick of the clock looks the same both times.

The tool settles what a path names before it reads it. An input must be a regular file of exactly the length its size declares, and a recipe or lock file may hold 4 MiB at most. A pipe or a file of another length is refused without being read.

There are three kinds of input. `rgb8` is rows of red, green and blue bytes from the top left, with no header, and the lock gives its `width` and `height`. `basis` and `traces` are for a fit, and the lock gives their length in `bytes`. They are read and proved on every run. The stone's pigment enters this way. Its generator is a port of the game's script and stays outside the recipe modules. `"$tool" stone-inputs DIR` writes the two files that the committed lock names, and `"$tool" head-inputs DIR` those of the portrait.

### Work

A fitted surface is not counted in the limit below, because its points are limited by its basis to 32,768. `check` adds its time to the estimate.

Every point of a mesh casts 32 visibility rays. They run through a tree of boxes over the triangles, on every core, and the result is the same bit for bit on any number of them. `check` estimates the seconds of one core from the number of rays.

There is a limit too. A recipe is refused before a point is placed when its rays against its boxes of eight triangles, every one against every other, come to more than 2,000,000,000. The refusal names the heaviest level and the largest `segments` value that fits, or says that no value does. That count is what the tool did before it had the tree, and was about 14 seconds of one core. It is well under a second now. The limit and the way it is counted stayed, so that no recipe is accepted or refused that was not before.

### Encoders

A colour is stored as BC7 in sRGB, a normal map as BC5 and plain numbers as BC7. The encoder in the tool writes them straight from the pixels: BC7 in mode 6, and in mode 1 for a block that one line of colours does not fit. Its arithmetic has one written order and never asks which processor it runs on, so the same pixels should give the same bytes everywhere. That has been checked on x86-64 only. The result is a KTX2 file without supercompression, with every mip, that `ktx validate --warnings-as-errors` accepts.

`--encoder libktx` on `check`, `run` and `bench` takes the first `ktx` on PATH instead. It encodes to UASTC and transcodes that to the same formats, as this tool did before. Use it to compare the two. It finds the `libktx` in the `lib` folder beside the program, where an unpacked release and a Nix profile keep it, and a folder that you put on `LD_LIBRARY_PATH` comes first. The encoder is part of every texture's name, so the two never answer for each other.

The stone's textures against their source pixels, all mips together. Higher decibels are closer, and so is a smaller angle:

| Texture                  | UASTC, then BC5 or BC7 | Direct   |
| ------------------------ | ---------------------- | -------- |
| Colour                   | 46.47 dB               | 47.64 dB |
| Normal                   | 38.41 dB               | 46.57 dB |
| Normal, root mean square | 2.10°                  | 0.82°    |
| Visibility               | 56.90 dB               | 67.27 dB |

### The store

`FOLDER` is a store. Every file that a run writes there can be rebuilt from the recipe and its inputs. An evaluation makes an empty or missing folder a store, and refuses a folder that holds anything else. **A run removes only what a run wrote.** Files that you add to a store later stay, whatever they are called. The one exception is a `stage-MARK-…` folder, which a run builds in: it goes with all that is in it.

| Path                  | Holds                                                               |
| --------------------- | ------------------------------------------------------------------- |
| `store.json`          | The mark that makes the folder a store, with its format             |
| `lock`                | The file that a run holds from start to end, with the store's mark  |
| `head.json`           | The current revision and the one before it                          |
| `revisions/REVISION/` | The published files of one revision and `revision.json`, its record |
| `cache/`              | Step results, each behind the digest of its own bytes               |
| `pictures/REVISION/`  | The pictures drawn of a revision. They go when it goes              |
| `last-run.json`       | The reply of the last run, also when it failed                      |
| `inputs.json`         | The digest of each input, with the size and times of its file       |
| `encoder.json`        | The same for the program of `--encoder libktx`                      |

**Names.** A step result is named by a hash of what it is built from and of what builds it. What it is built from is the step with its defaults written out and the digests of its inputs. What builds it is the pin of its operation and, for a texture, the name of the encoder. A revision is named by a hash of the recipe, its inputs, every step result and the pin of the file writer. The same recipe on the same tool and encoder is always the same revision.

A pin is an operation's version together with the digests of what it writes for the shapes in `src/pins.rs`. When a change to the kernel, the mip filter or the file writer moves one of those bytes, a test fails. The only way to pass it is to renew the digests, and renewed digests name every result afresh. **From the renewal on**, a result built before the change cannot answer to the name of one built after it. Before the renewal it does: see [Changing an operation](#changing-an-operation). The encoder in the tool is named by its own pin, the digests of the textures it writes for the fixtures. The `ktx` program is named by the SHA-256 of its file, because its version string does not tell two builds apart. The store remembers that digest in `encoder.json` as it does those of the inputs. A rewrite that puts the modification time back still moves the change time, which no program can set.

**Transactions.** A run builds into a private folder inside the store. It reloads every model with the game loader, measures it and applies the checks. Only then does one rename publish the folder, and one more move `head.json`. **A failed edit therefore leaves `head.json` and every revision byte for byte as they were.** The failure is kept in `last-run.json`.

**Reuse.** Each result has its own key. A mesh level depends on the shape and on that level alone. A texture depends on its pixels, its encoding and the encoder. So **a changed material reuses the cached geometry**, and a changed shape reuses the textures. The reply lists both under `rebuilt` and `reused`.

**Shared textures.** A cached texture is the very file that a revision publishes. Every revision that uses it holds a hard link to it, or a copy where the filesystem has no links. So the textures of 16 revisions take the space of one, and no edit copies them. **Published textures are therefore read-only.** Written in place, one would change in every revision at once. To edit one, make a copy that you can write: `install -m 644 store/revisions/REVISION/beach_stone_colour.ktx2 mine.ktx2`. The tool proves a texture against its digest each time it publishes it, and refuses one that changed.

**Damage.** Every cache entry holds the SHA-256 of its payload, or of the texture beside it, and a read checks it. A record lists the SHA-256 of every published file. Before a run answers `unchanged`, and before `section` or a picture reads a model, the files are compared with the record. Damage fails with `invalid-store` and names what to move out of the store: the damaged file, or the revision that it is in. Move it, do not delete it, if you keep anything of your own there. It is never built into a revision. Paths are made of the names in `head.json` and in a record, and a changed one could lead out of the store. So a revision must be 16 hexadecimal digits and the one that was asked for, and a file must have a plain name that a recipe could give it. Any other name fails the same way, before anything is read or written by it.

**Writers.** A run holds `lock` for its whole transaction, so several writers of one store take turns. Making the store is part of that: writers that all find no store make it once, and a run finishes a store that an earlier one left half made. A revision that another writer has already published counts as published. Each run first clears what an interrupted run left behind: staged folders, half-written files and half-removed revisions, and the pictures of a revision that it had removed.

**Removal.** A revision goes in one rename, to `gone-MARK-…/REVISION`, so a run killed halfway leaves nothing that reads as a revision. Then each file that is still as it was published goes by itself, the record last, and a folder goes only when it is empty. So a file that you put there, or change, while the run is at it goes back to `revisions/REVISION/`. If something else stands there by then, it stays in `gone-MARK-…` and each run tries again. Only a program that has a published file open, or works inside that folder, and writes to the file in the instant before it goes loses that write.

**Leftovers.** The first run puts the store's mark into `lock`: 32 random digits. The name of everything temporary carries the mark, as in `stage-MARK-…`, `write-MARK-…` and `gone-MARK-…`. Only a name with this store's own mark is a leftover, so `write-up.md` and `stage-plans/` are safe beside them. A `lock` that holds anything else, or that is a link, is refused and left as it is.

Two agents that edit the same revision should pass `--parent`. The first to run publishes. The second fails with `parent-moved`, is told the current revision, and publishes nothing over it.

Each run first drops the least recently used cache entries above 256 MiB, and what it then builds comes on top. **A store never holds more than 16 revisions.** A run that has a new one ready drops the oldest just before it publishes. The current and the previous revision always stay. So does one that is not all as a run published it: with a file that its record does not list, a listed file whose bytes changed, or a changed record. When that leaves nothing to drop, the run is refused with `limit-exceeded`. Its `next` names what to move away, and no revision changes. A run that fails or changes nothing drops no revision. In the cache, only an entry whose bytes match its digest is dropped.

### Questions

| Query                                    | Answer                                                                                                                       |
| ---------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------- |
| `status`                                 | The current revision, and the last run's reply with its failure                                                              |
| `summary`                                | Named parts, files, textures and results, and what decided them: the inputs, the tool, its operations and the encoder        |
| `measure PART`                           | Size in mm, bounds, area, the share facing outward, volume if closed, triangles, vertices, points, and open or tangled edges |
| `budget`                                 | Every check with what was measured and allowed, and bytes by file                                                            |
| `changes [--from REVISION]`              | The edits, the results and files that were added, changed, kept or removed, and what moved                                   |
| `section PART --axis x\|y\|z --at-mm N`  | The outline on a plane: its extent, length, and ends left open                                                               |
| `picture PART --camera FILE`             | A PNG of one file, the digest of its pixels, and its silhouette                                                              |
| `silhouette PART --camera FILE`          | What the part covers in pixels, without writing a picture                                                                    |
| `difference PART --camera FILE`          | How the same view of the same file differs between two revisions, with a picture of where                                    |
| `turntable PART --camera FILE --views N` | Pictures from N eyes in a circle, and one sheet of them all                                                                  |

`PART` is a node name or a file name. Add `--revision REVISION` to ask about an earlier revision. The start of its name is enough. `status` describes the folder and takes no revision.

`changes` names an edit by step id and file name, such as `/steps/pebble/profile/wear`, so a step added in front of another moves no path. Without `--from` it compares the current revision with the one before it. No other revision records what it replaced, so name both to compare them.

`section` answers on every plane from the lowest to the highest that touches the part. A plane through a pole cuts a point: no segment, and an extent of zero. A plane that misses is refused with the range that would not.

### Pictures

A camera is a file. It holds the eye, the target, the field of view and the size, and may hold the exposure, the light, the backdrop, a floor and the way edges are smoothed. Everything left out has a default, and the defaults are written out in what names the camera. So a camera and a revision together decide every pixel. Write one camera for a part and use it for every revision of it. The [stone](recipes/beach_stone/review.camera.json) and the [wall](recipes/house_wall/outside.camera.json) each have one.

```json
{
	"version": 1,
	"name": "review",
	"eyeM": [0.076, 0.11, 0.23],
	"targetM": [0, 0, 0],
	"fovYDeg": 21,
	"size": [512, 512],
	"light": { "direction": [0.15, -0.21, -0.12] }
}
```

`direction` is the way the light travels. Only the way counts: any length but zero draws the same picture.

**What draws it.** The renderer of `leptoskit_3d`, which is the one the game draws with. It loads the published files as the game does, off screen, after proving them against the record. It takes any GPU, or a software Vulkan adapter such as Mesa's lavapipe. Without either the query fails with `no-adapter`. To use lavapipe on Linux, put the Vulkan loader on `LD_LIBRARY_PATH` and point `VK_DRIVER_FILES` at Mesa's `lvp_icd` file. Every reply names the adapter, because pixels are comparable only on the same one.

**The game draws the same picture.** A test builds a game world with the same file, camera and light, lets the game's scene sync and renderer draw it, and requires the same bytes as the query, with no tolerance. It covers the stone plain, on a floor with shadow maps, from straight above, and with frames mixed over time, and the wall. Both paths end in one renderer, so what the test guards is what each does before that: the rotation of the camera, the clip planes, the light, the shadow settings, the post-processing and the device. The game gets the light as the query draws it, with its direction made one long in double precision. A game that holds the numbers of the file in single precision instead rounds them first. In one of the five views that moves one pixel by 1/255, and the test allows no more than that step. It has caught one difference: the two turned the same eye and target into rotations that differed in the last bit, which moved one pixel by 1/255.

**Numbers first.** `silhouette` answers without a picture to look at: `coveredPixels`, `coverage`, the box of every pixel the part touches, the middle of what it covers, and `cutBy`, the sides of the picture that cut it off. `difference` answers with `identical`, and in steps of 1/255 with the mean, the maximum, the pixels that differ at all, the pixels that differ by more than `--threshold` (8 when left out) and the box around them. It also draws the difference, multiplied by `differenceGain` so that a faint one shows. Without `--from` it compares with the revision this one replaced.

**A turntable** turns the eye and the light together about the vertical line through the target, so every view is lit from the same side. Each view reports its `eyeM` and `lightDirection`. Copy them into a camera file to keep that view.

**Clay.** `--clay` draws the same triangles with one plain material and no texture, to judge the form alone.

A view that shows nothing of the part fails with `out-of-view`, and its `next` holds a target and an eye that show all of it from the side the eye was on. A fault in a camera file names its field, as a fault in a recipe does.

Pictures are written beside the revisions, never inside one, so asking for one changes nothing that was published. Each is named `PART@CAMERA.png`, from the file name of the part without `.glb` and the `name` of the camera. `.clay` follows the camera for clay, and after that comes what a view, a sheet or a difference adds. Neither a part nor a camera can have an `@` in its name, so two of them never share a file. Two cameras of one name do: the later picture takes the place of the earlier. If a run drops the revision while a query draws it, the query fails with `unknown-revision` and writes no picture. Each carries a stamp: a text chunk, which viewers skip, with the SHA-256 of its place and of the rest of the file. By that a run knows it when its revision goes. **A picture that you edit, rename or copy is yours**, and so is anything else you keep there. No run removes it, and no query draws over it. A run removes drawn pictures one by one, and their folder only when nothing else is in it, so what you add meanwhile stays too. If `pictures/` or a folder in it is a link, a query refuses to draw there and says what to move, and no run removes anything behind it. Pictures are no part of the byte contract: another GPU or driver gives other pixels.

### One process for many requests

Most of the time of a picture goes into finding the GPU, compiling shaders and loading the model. `"$tool" serve` does that once. It reads requests from standard input, one JSON object a line, and writes one reply a line in the same order, until the input ends.

```json
{
	"id": 1,
	"args": [
		"query",
		"store",
		"picture",
		"beach_stone.glb",
		"--camera",
		"work/review.camera.json"
	]
}
```

`args` holds the words of a `describe`, `check`, `run` or `query` command. The reply is what that command prints, with the `id` of the request added. `id` may be any JSON and may be left out. The pictures it writes are the same files, byte for byte. A mistake is a reply like any other, and the next line is read. So is a line that is not JSON, and one above 1 MiB. Paths are taken from the folder that `serve` was started in.

**What stays in memory** is the GPU with its shaders, the models of up to 128 MiB of published files, and up to 64 MiB of the pictures drawn last with their PNG files. All of it goes by the digests of the files and by the whole camera. The files of a revision are proved against its record for every request, so a file that changed on disk is refused here as it is anywhere else. The process holds no lock between requests: other runs can use the store meanwhile.

Requests are answered one at a time. Start a second process for a second line of work.

512 × 512 pixels, medians on a host without a GPU, where lavapipe draws on four cores of an Intel Xeon at 2.30 GHz. The first column is a process for each request, by the tool as it was before it had `serve` and the changes that came with it:

| Request                                | A process each, before | One process |
| -------------------------------------- | ---------------------- | ----------- |
| Textured picture, asked for again      | 372 ms                 | 1.0 ms      |
| Textured picture, another camera       | 372 ms                 | 85 ms       |
| Clay picture, asked for again          | 130 ms                 | 0.8 ms      |
| Clay picture, another camera           | 130 ms                 | 11 ms       |
| Edit that makes two new meshes         | 21.8 ms                | 8.2 ms      |
| 16 textured pictures at once, all done | 3,175 ms               | 1,955 ms    |
| The same, memory at its peak           | 1,981 MiB              | 139 MiB     |

Of the 85 ms, 82 are lavapipe drawing the textures. A GPU would take most of that away.

### Failures

An `error` holds a stable `code`, the `step` and `field` at fault, a `message`, the `measured` value, what was `allowed`, and `next`: one concrete edit. A fault in a value names that value, as in `steps[0].profile.wear`. When several checks fail, the one that missed by the most leads and the others follow under `related`, largest first.

Advice for a size check is tried on the real builder before it is given. Following it meets the check, or it says that no value does and why: one radius cannot fit two widths at once.

## A worked session

This is real output, cut down with `jq`. `tool` is the built executable.

```console
$ cp -r setup/model_tool/recipes/beach_stone work && tool stone-inputs work > /dev/null
$ tool check work/recipe.json | jq -c '{ok, revision, meshes, work}'
{"ok":true,"revision":"19143129fa1e9b09","meshes":[{"level":0,"step":"pebble","triangles":1496,"visibilityTests":4488000},{"level":1,"step":"pebble","triangles":196,"visibilityTests":80000}],"work":{"allowed":2000000000,"estimatedSeconds":0.009066666666666667,"visibilityTests":4568000}}

$ tool run work/recipe.json --out store | jq -c '{ok, revision, rebuilt, reused}'
{"ok":true,"revision":"19143129fa1e9b09","rebuilt":["colour","normal","visibility","pebble[0]","pebble[1]"],"reused":[]}

$ tool query store measure beach_stone.glb | jq -c '.parts[0] | {sizeMm, triangles, vertices, boundaryEdges, outwardShare, volumeM3}'
{"sizeMm":[82.2,30.9,61.1],"triangles":1496,"vertices":838,"boundaryEdges":0,"outwardShare":1.0,"volumeM3":0.00008733807347610391}

$ tool query store section beach_stone.glb --axis y --at-mm 0 | jq -c '.sections[0] | {segments, openEnds, lengthMm, xMm, zMm}'
{"segments":68,"openEnds":0,"lengthMm":228.37595001328737,"xMm":[-38.41725364327431,43.45637187361717],"zMm":[-29.52278032898903,31.37706220149994]}

$ tool query store budget | jq -c '{withinBudget, totalBytes, parts: [.parts[] | {file, triangles, bytes}]}'
{"withinBudget":true,"totalBytes":506448,"parts":[{"file":"beach_stone.glb","triangles":1496,"bytes":57744},{"file":"beach_stone_lod1.glb","triangles":196,"bytes":10464}]}

$ tool query store summary | jq -c '{tool, codec, inputs: (.inputs | map_values(.sha256[:12]))}'
{"tool":{"name":"leptoskit_model_tool","operations":{"fit":1,"glb":2,"revolve":3,"texture":1,"warp":1},"version":"0.5.2"},"codec":{"encoder":"direct","identity":"sha256:34a8fe04df8540d2da2652111342d1e262d3467652b68c14b56f841e403335a3"},"inputs":{"pigmentColour":"1f4f66dadcc3","pigmentNormal":"0862b062928d"}}
```

An edit that fails. The stone becomes 25% wider, which breaks its size check after both models were built:

```console
$ sed -i 's/"halfSizeM": \[0.04,/"halfSizeM": [0.05,/' work/recipe.json
$ sha256sum store/head.json store/revisions/*/* > before.sha256
$ tool run work/recipe.json --out store | jq -c '.error | {code, step, field, measured, next}'
{"code":"check-failed","step":"pebble","field":"outputs[0].checks.sizeMm","measured":[102.7,30.9,61.1],"next":"set `profile.halfSizeM[0]` of step `pebble` to 0.039"}

$ tool query store status | jq -c '{head, lastRunOk: .lastRun.ok}'
{"head":{"previous":null,"revision":"19143129fa1e9b09"},"lastRunOk":false}

$ sha256sum --check --quiet before.sha256 && echo untouched
untouched
```

Undo it and soften the wear instead. Both meshes are rebuilt with their visibility, and the three textures come from the cache:

```console
$ sed -i 's/"halfSizeM": \[0.05,/"halfSizeM": [0.04,/; s/"wear": 0.81/"wear": 0.8/' work/recipe.json
$ tool run work/recipe.json --out store | jq -c '{ok, revision, previous, rebuilt, reused}'
{"ok":true,"revision":"a00f4d2e35b90ab3","previous":"19143129fa1e9b09","rebuilt":["pebble[0]","pebble[1]"],"reused":["colour","normal","visibility"]}

$ tool query store changes | jq -c '{edits, results, files: (.files | del(.kept))}'
{"edits":[{"from":0.81,"path":"/steps/pebble/profile/wear","to":0.8}],"results":{"added":[],"changed":["pebble[0]","pebble[1]"],"kept":["colour","normal","skin","visibility"],"removed":[]},"files":{"added":[],"changed":["beach_stone.glb","beach_stone_lod1.glb"],"removed":[]}}
```

A material change. Nothing is rebuilt, and the new models carry the cached geometry:

```console
$ sed -i 's/"roughness": 0.68/"roughness": 0.6/' work/recipe.json
$ tool run work/recipe.json --out store | jq -c '{ok, revision, rebuilt, reused}'
{"ok":true,"revision":"b0479188dc1d13e5","rebuilt":[],"reused":["colour","normal","visibility","pebble[0]","pebble[1]"]}

$ tool query store changes | jq -c '{edits, results}'
{"edits":[{"from":0.68,"path":"/steps/skin/roughness","to":0.6}],"results":{"added":[],"changed":["skin"],"kept":["colour","normal","pebble[0]","pebble[1]","visibility"],"removed":[]}}
```

An edit made from a revision that has since been replaced. It is told so, and publishes once it names the current one:

```console
$ sed -i 's/"roughness": 0.6/"roughness": 0.7/' work/recipe.json
$ tool run work/recipe.json --out store --parent a00f4d2e35b90ab3 | jq -c '.error | {code, measured, allowed, next}'
{"code":"parent-moved","measured":"b0479188dc1d13e5","allowed":"a00f4d2e35b90ab3","next":"read `query store changes --from a00f4d2e35b90ab3` for what the other edit did, make your edit to the recipe as it is now, and run it with `--parent b0479188dc1d13e5`"}

$ tool run work/recipe.json --out store --parent b0479188dc1d13e5 | jq -c '{ok, revision, previous, unchanged}'
{"ok":true,"revision":"ea2b846888eaab93","previous":"b0479188dc1d13e5","unchanged":false}
```

A published file that changed on disk is not served. The `next` of that failure says to move the revision away, and the same recipe then builds it again from the cache:

```console
$ printf junk > store/revisions/ea2b846888eaab93/beach_stone.glb
$ tool run work/recipe.json --out store | jq -c '.error | {code, measured, allowed}'
{"code":"invalid-store","measured":"ef875a1705a5fdac206be996f4dc1f726ea6b68861eb741c37def7277f179e37","allowed":"fc8fe664a0b35b2bf900d27c050e9005c4045d5aa2cedef7717dd1bba8c10a9d"}

$ mv store/revisions/ea2b846888eaab93 damaged && tool run work/recipe.json --out store | jq -c '{ok, revision, rebuilt, reused}'
{"ok":true,"revision":"ea2b846888eaab93","rebuilt":[],"reused":["colour","normal","visibility","pebble[0]","pebble[1]"]}
```

A mistyped command is answered like any other:

```console
$ tool chekc work/recipe.json | jq -c '.error | {code, message, allowed}'
{"code":"usage","message":"there is no command `chekc`","allowed":["describe","check","run","query","bench","reproducibility","serve","cube","stone","picture","stone-inputs","head-inputs"]}
```

### The same stone, looked at

This starts again from an empty store and ends with the difference between two revisions as a picture. Nothing in it needs an eye until the last file is opened. Lavapipe drew it.

```console
$ tool run work/recipe.json --out store | jq -c '{ok, revision, rebuilt}'
{"ok":true,"revision":"19143129fa1e9b09","rebuilt":["colour","normal","visibility","pebble[0]","pebble[1]"]}

$ tool query store silhouette beach_stone.glb --camera work/review.camera.json | jq -c '{revision, size, silhouette}'
{"revision":"19143129fa1e9b09","size":[512,512],"silhouette":{"boxPx":[48,151,434,213],"centrePx":[268.33,259.01],"coverage":0.274627685546875,"coveredPixels":71992,"cutBy":[]}}

$ tool query store picture beach_stone.glb --camera work/review.camera.json | jq -c '{revision, camera: .camera.name, picture, renderer: .renderer.adapter}'
{"revision":"19143129fa1e9b09","camera":"review","picture":{"bytes":171367,"file":"store/pictures/19143129fa1e9b09/beach_stone@review.png","height":512,"rgbaSha256":"6ef14ee58b06e7dcdb0a70b3293c65fbe859d17216cde2351bf159e1b6a65c5b","width":512},"renderer":"llvmpipe (LLVM 20.1.2, 256 bits)"}
```

The stone covers 27% of the picture and nothing cuts it off, so the camera is a good one to keep. A camera that misses is told where to look:

```console
$ sed 's/"targetM": \[0, 0, 0\]/"targetM": [0.3, 0.5, 0.9]/' work/review.camera.json > work/away.camera.json
$ tool query store picture beach_stone.glb --camera work/away.camera.json | jq -c '.error | {code, step, field, measured, next}'
{"code":"out-of-view","step":null,"field":"eyeM","measured":{"coveredPixels":0},"next":"aim at it: set `targetM` to [0.002376, 1.4e-5, 0.000992] and `eyeM` to [0.092227, 0.134241, 0.280472]. If it is in front of the eye already, its surface faces away: put the eye on the other side"}
```

Make the stone 2 mm taller each way, look at it from four sides, and ask how the view changed:

```console
$ sed -i 's/"halfSizeM": \[0.04, 0.015,/"halfSizeM": [0.04, 0.017,/' work/recipe.json
$ tool run work/recipe.json --out store | jq -c '{ok, revision, previous, rebuilt}'
{"ok":true,"revision":"d5f11e1a2114b887","previous":"19143129fa1e9b09","rebuilt":["pebble[0]","pebble[1]"]}

$ tool query store turntable beach_stone.glb --camera work/review.camera.json --views 4 | jq -c '{sheet: .sheet.picture.file, views: [.views[] | {turnDeg, eyeM, boxPx: .silhouette.boxPx}]}'
{"sheet":"store/pictures/d5f11e1a2114b887/beach_stone@review.turn-04.sheet.png","views":[{"turnDeg":0.0,"eyeM":[0.076,0.11,0.23],"boxPx":[48,142,434,228]},{"turnDeg":90.0,"eyeM":[0.23,0.11,-0.076],"boxPx":[90,139,332,261]},{"turnDeg":180.0,"eyeM":[-0.076,0.11,-0.23],"boxPx":[47,157,420,232]},{"turnDeg":270.0,"eyeM":[-0.23,0.11,0.076],"boxPx":[79,136,338,251]}]}

$ tool query store difference beach_stone.glb --camera work/review.camera.json | jq -c '{from, to, identical, difference, boxes: [.silhouettes.from.boxPx, .silhouettes.to.boxPx], picture: .pictures.difference.file, gain: .pictures.differenceGain}'
{"from":"19143129fa1e9b09","to":"d5f11e1a2114b887","identical":false,"difference":{"boxPx":[48,142,434,228],"differentPixels":76898,"max":158,"mean":3.5284900665283203,"overThreshold":51045,"threshold":8},"boxes":[[48,151,434,213],[48,142,434,228]],"picture":"store/pictures/d5f11e1a2114b887/beach_stone@review.difference-19143129fa1e9b09.png","gain":1}
```

The box grew by 9 rows at the top and 6 at the bottom and kept its width, which is what the edit meant to do. The difference picture shows the same: a bright edge above and below, and the vein moved with the surface.

## Timing an edit

`"$tool" bench PARENT EDITED` times the edit from one recipe to another. It evaluates `PARENT` once. Each turn then copies that store and starts a fresh process that evaluates `EDITED` into the copy, so the edited result is never already there. It discards 3 warm-ups, records 30 repetitions, and reports the median, the 95th percentile and the largest resident memory. It also reports the host's load average before and after, because a time means little without it.

The time runs from starting the process to its exit. The memory is the kernel's high-water mark for that process, which the run reports itself. Where the system does not say, it is `null`, not 0. The run also counts the encoder processes it started. When that count is 0, as it is when every texture is cached, the process is the whole process tree.

Task C of the [performance contract](../../docs/design/modelling-engine.md#performance-contract) is this edit on the stone: wear 0.81 to 0.80, both meshes, their visibility and both GLBs again.

```sh
cp -r setup/model_tool/recipes/beach_stone work && "$tool" stone-inputs work
sed 's/"wear": 0.81/"wear": 0.8/' work/recipe.json > work/edited.json
taskset -c 0-3 "$tool" bench work/recipe.json work/edited.json
```

The target is 75 ms and 96 MiB. On a quiet Intel Xeon at 2.30 GHz with four cores, 30 repetitions, before and after the [speed work](../../docs/design/modelling-engine.md#what-the-speed-work-built):

| The edit, in a fresh process | Before  | Now     |
| ---------------------------- | ------- | ------- |
| Median                       | 21.0 ms | 9.8 ms  |
| 95th percentile              | 21.6 ms | 10.3 ms |
| Peak memory                  | 7.7 MiB | 8.9 MiB |

Older measurements on a slower and busier host are in the [performance contract](../../docs/design/modelling-engine.md#performance-contract).

Two more measurements of the same recipe and host. Both start from an empty store, so every texture is encoded:

| From an empty store                                     | Before  | Now     |
| ------------------------------------------------------- | ------- | ------- |
| The stone, median of 14                                 | 706 ms  | 24.8 ms |
| 128 stones, each with a pigment of its own, 4 at a time | 22.98 s | 1.69 s  |
| Other programs started for a stone                      | 9       | 0       |

`"$tool" bench visibility` times the rays of task K alone: 16,777,216 of them from the points of a surface of 200,000 triangles, with the tree built anew each time. It took 0.96 seconds on four cores and 3.2 on one (`RAYON_NUM_THREADS=1`), in 94 MiB, where the target for the whole task is 5 seconds. The reply holds a digest of every answer, which is the same for any number of threads.

`"$tool" bench fit` is task I of the contract: a made-up head of 20,000 points and twelve modes, three views with up to 81 marks and 256 places on each outline, ten passes and one pinned warp, then normals, tangents, open sky and the digest of the packed surface. Nothing touches a disk while it runs. On a Mac mini with an Apple M4, 30 repetitions after 3 warm-ups took 136 ms at the median and 138 ms at the 95th percentile on ten threads, and 281 and 284 ms on one. The process held 268 MiB at most, with the making of the head. The target is 2 seconds. The reply also says how near the held-out view came, and its digest is the same for any number of threads.

## Cloth simulation and Task J

Slice 7 adds a deterministic XPBD cloth pipeline for Worked Recipe 2 (seated shoulder sash), 4-level `foldArcLength` LOD resampling with body/chair clearance projection, and full contact and fidelity auditing:

```sh
# Run the Worked Recipe 2 shoulder sash (53x49 panel, 20k collider tris, 13x6 XPBD substeps, 4 LODs)
"$tool" cloth --out out/sash --pretty

# Exercise explicit contact-failure detection on injected defects
"$tool" cloth --fixture penetrating
"$tool" cloth --fixture self-crossing

# Task J benchmark: 2,597 verts, 20,000 collider tris, 13x6 substeps, self-contact, 4 LODs, contact report
"$tool" bench cloth --warmups 3 --repetitions 30
```

`"$tool" describe cloth` lists all options, defaults, and gates (`0` body/chair penetrations across settled cloth and `L0..L3`, `0` self-crossings, hard-pin drift `<= 2 mm`, p95 warp stretch `<= 5%`, and multi-view silhouette `IoU >= 0.95` on every LOD). On an Apple M4 (10 cores, release build, 30 repetitions after 3 warm-ups), `bench cloth` runs in **240.0 ms median / 254.4 ms p95** (`4.3 ms` collider BVH build, `8.3 ms` draped panel, `177.2 ms` 78-substep XPBD settle + self-contact, `22.8 ms` 4-LOD fold-arc-length resample & clearance, `27.1 ms` contact + IoU report; `407.5 ms` median on 4 threads and `885.2 ms` on 1 thread; `28.6 MiB` peak RSS) against the 2 s target, with identical SHA-256 digests (`39831dc9…ebb7`) across 1/2/4/10 threads and `wasm32-unknown-unknown`.

`cloth --fixture penetrating` and `cloth --fixture self-crossing` intentionally inject collider penetration (`-25 mm` inside the body proxy) and non-adjacent self-crossing into the settled sash and fail with `check-failed` / `contact-failure` plus exact coordinates and face indices.

## Surface baking and alpha coverage

Slice 8 adds deterministic high-to-low normal and cosine-weighted AO cage baking, 6-pixel gutter dilatation, and coverage-preserving alpha cutout mipmaps:

```sh
# Reference displaced patch (32,768 -> 512 tris, 256x256, PNG + BC5/BC7 KTX2)
"$tool" bake --out out/patch --fixture patch --size 256 --ktx2

# Bake arbitrary high/low GLB pair
"$tool" bake --out out/asset --high high.glb --low low.glb --size 1024 --cage-m 0.008 --ao-rays 16 --ao-radius-m 0.2 --padding-px 6 --ktx2

# Inspect and audit fine-strand alpha cutout mip coverage down to 16x16 (<= 3 pp gate)
"$tool" query coverage --size 512 --mode compare
"$tool" query coverage --file card.png --mode preserved --cutoff 0.5

# Task K benchmark: 200k -> 20k tris, 1024x1024, 16 AO rays, 0.2 m radius, 8 mm cage, 6 px pad, PNG write
"$tool" bench bake --warmups 3 --repetitions 30
```

`"$tool" describe bake` and `"$tool" describe coverage` list all options, defaults, and gates. On an Apple M4 (10 cores, release build, 30 repetitions after 3 warm-ups), `bench bake` runs in **370.7 ms median / 376.8 ms p95** (`23.2 ms` BVH build, `340.1 ms` tiled UV raster + cage normal + 16-ray cosine AO, `3.2 ms` 6 px dilatation, `3.1 ms` PNG encode & write; `687.5 ms` median on 4 threads and `2.44 s` on 1 thread; `203.6 MiB` peak RSS) against the 5 s target, with identical SHA-256 digests across thread counts and `wasm32-unknown-unknown`. Adding `--ktx2` writes full 11-level BC5/BC7 KTX2 maps in an extra `18.4 ms`.

`query coverage --mode naive` explicitly fails with `check-failed` when naive 2×2 box filtering causes cutout coverage to collapse beyond 3 percentage points down to `16 × 16` (`-14.63 pp` on the 512×512 reference card), whereas `--mode preserved` solves a per-mip binary-search alpha scale that holds every mip within `0.18 pp`.

## Timing a picture

`"$tool" bench FOLDER PART --camera FILE` keeps one part loaded and times a request for a picture of it: read the camera file, draw, read the pixels back, encode the PNG, take the digest of the pixels and write the file. It discards 3 warm-ups, records 30 repetitions and reports each step's median. Apart from those it reports opening the device with the part, the first picture with its shader compilation, and the same picture from 5 fresh processes, which is what one `query` costs.

Tasks M and N of the [performance contract](../../docs/design/modelling-engine.md#performance-contract) are a 512 × 512 clay preview in 80 ms and a 1920 × 1080 game still with its history in 500 ms:

```sh
cp -r setup/model_tool/recipes/beach_stone work && "$tool" stone-inputs work
"$tool" run work/recipe.json --out store
# M
"$tool" bench store beach_stone.glb --camera work/review.camera.json --clay
# N
sed 's/"name": "review"/"name": "still"/; s/"size": \[512, 512\]/"size": [1920, 1080], "edges": "overTime", "ground": true/' \
	work/review.camera.json > work/still.camera.json
"$tool" bench store beach_stone.glb --camera work/still.camera.json
```

The host that the tool was first measured on has no GPU, so lavapipe drew on four cores of an Intel Xeon at 2.30 GHz, which was quiet:

| Beach stone, 1,496 triangles, 30 times | Median  | p95     | Least   | Opening | First picture | Fresh process | Peak memory |
| -------------------------------------- | ------- | ------- | ------- | ------- | ------------- | ------------- | ----------- |
| M, clay                                | 5.5 ms  | 6.5 ms  | 5.0 ms  | 49 ms   | 59 ms         | 121 ms        | 118 MiB     |
| The same view with its textures        | 83.0 ms | 84.0 ms | 82.2 ms | 49 ms   | 193 ms        | 258 ms        | 124 MiB     |

**M meets its 80 ms here**, on a smaller scene than the 80,000 triangles that the contract names, because a recipe cannot make that many. A picture with textures is nearly all drawing, which a GPU would do.

**N needs a GPU.** A still with history is 65 frames, and one trial on lavapipe took 174 seconds. On a Mac mini with an Apple M4, through Metal, the N command above takes 122 ms at the median and at the 95th percentile. It opens in 21 ms and holds 141 MiB. Its first picture took 2.3 seconds on a machine that had never compiled these shaders. A fresh process after that took 187 ms. That meets the target of 500 ms on the same small scene as M.

## The fixed stone command

```sh
"$tool" cube
"$tool" stone out/stone
"$tool" picture out/stone
```

Choose a new directory for each export. Both GLBs share the colour, normal and visibility mip chains. The tool stages the files beside the destination and renames the directory after the game loader accepts both levels. An optional integer after the directory changes the pigment seed for concurrent runs. Omit it to match the script's seeds 13 and 39.

The stone uses the script's triangle diagonals and corner UVs. It stays welded for smooth normals and the 32 visibility rays at each point. The ray pattern uses a local orthonormal frame, so its azimuth can differ from the reference. A ray starts a little off its surface, by 0.55% of the longest side of the object, so a shape is lit the same at any size. Its textures come from the encoder in the tool. Compare bytes with the same build and CPU. Cross-platform reproducibility remains a separate experiment.

The picture reads the level-zero file back from disk. It uses the review camera's eye and vertical field of view with a square crop, a directional light and a plain background. It has no ground plane or contact shadow. The picture sits outside the deterministic asset set. It knows only the stone, and stays as the reference that slice 1 was reviewed with. Use `query FOLDER picture` for anything else.

## Changing an operation

This is for work on the tool itself: on the kernel, the mip filter, the encoder or the file writer. The pins are held to the sources by a test, and a run does not repeat it. So between a change and the renewal of its pin, an old store misleads. The changed tool takes what the old code left there, answers `unchanged` for a recipe that it would now build differently, and leaves its own results under the old names.

1. **Until the pin is renewed, run into a fresh store.** It holds only what this build of the tool makes. Throw it away afterwards.

   ```sh
   "$tool" run work/recipe.json --out "$(mktemp -d)"
   ```

2. **Ask for the new digests.** The test stops at the first pin whose bytes moved, and prints the old list and the new one.

   ```sh
   mbx test --locked -p leptoskit_model_tool operations_write_what_their_pins_say
   ```

3. **Renew the pin** in `src/pins.rs` with the new list, and run the test again until it passes. Raise `version` too when the change moves bytes that no pinned shape shows. No test can notice that case.
4. **Old stores are right again as they are.** Every result of the changed operation has a new name and is built afresh. Remove only a store that was used between the change and the renewal: if the change is ever taken back, its old names come back with it.

## What a recipe cannot do yet

- **Two ways to a shape.** A surface is rings around an axis, or a basis that came from outside and was fitted. A straight wall run, a panel, a box, a cut opening and a join of two surfaces all need operations that do not exist.
- **No pigment operation.** Colour and normal pixels come from outside as locked `rgb8` files. Textures must be a power of two a side and at least as wide as tall.
- **One part in a picture.** A picture shows one file on an empty stage. It cannot show a wall beside a wall, a part in the game's own scene, or a reference photograph to compare with. There is no depth picture, no crop and no mask of object names.
- **No random numbers.** The recipe has no `seed`, because no operation draws one.
- **No expressions and no levels of a fitted surface.** The modes of a basis shape one still surface. It is exported with all its triangles and without shape keys.
- **Revolved models under 21,845 triangles a level, fitted ones under 65,536 vertices**, with one node a file, one primitive and a material that is not a metal.
- **Writers wait, and nothing more.** Runs into one store take turns behind a file lock. There is no queue, no timeout and no merge of two edits: the one that lost is told so and starts again from the current recipe.
- **A wrapper hides its encoder.** `--encoder libktx` is pinned by the bytes of the program on PATH. A script that starts another program is pinned as the script, and a change to what it starts goes unseen. So does a change to the `libktx` that the program loads.
- **No budget for memory or workers.** The ray tests of a recipe are bounded. Its memory is bounded only through the triangle limit. Rays and textures use every core, and `RAYON_NUM_THREADS` is the only way to give them fewer.
