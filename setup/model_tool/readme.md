# Model tool

This private executable is where the [modelling engine](../../docs/design/modelling-engine.md) is tried out. It does two things:

- It evaluates a **recipe**, a JSON file that describes an asset, into checked GLB and KTX2 files, and answers questions about the result as JSON. It draws the result from a **camera** file with the renderer the game uses, and compares two revisions picture by picture. This is slices 3 and 4, and the part an agent uses.
- It keeps the fixed `stone` command of slice 1, which builds the [RPG beach stone](https://github.com/leptoskit/rpg/tree/fbc14bb336dad3167c56b767571f98252244c072/art/blender/props) without a recipe. The stone recipe must give the same five files, byte for byte.

Run from the workspace root. A recipe with textures needs the `ktx` program of KTX-Software on PATH; the files here were checked with version 4.4.2. A recipe without textures needs no encoder. Only pictures need a GPU or a software Vulkan adapter, as [Pictures](#pictures) explains.

```sh
export CARGO_BUILD_JOBS=4
devenv shell -- mbx build --release -p leptoskit_model_tool
tool=target/release/leptoskit_model_tool
devenv shell -- mbx test --release -p leptoskit_model_tool -- --include-ignored
```

Tests marked as ignored need `ktx`, or something to draw with. The others prove as much as they can without either, on the two recipes with their textures taken away, so they run anywhere.

## The loop for an agent

1. `"$tool" describe` prints the recipe's fields, units, limits, commands and two worked recipes. `"$tool" describe revolve` prints one operation, and `"$tool" describe camera` prints the camera file and the questions that use it.
2. `"$tool" check RECIPE` validates the recipe and its inputs. It says what a run would build and how much work that is. It builds nothing.
3. `"$tool" run RECIPE --out FOLDER` evaluates the recipe as one transaction and publishes a revision. Add `--parent REVISION` to publish only if that revision is still the current one.
4. `"$tool" query FOLDER QUESTION` reads a revision. Edit the recipe, run again, and ask what changed, in the numbers or in the picture.

Every command prints one JSON object on standard output, also when the command is mistyped. It holds `"ok": true` and the answer, or `"ok": false` and an `error`. The exit status is 1 on failure. Add `--pretty` to indent a reply.

### The recipe

A recipe is an ordered list of named steps and the files they publish. Lengths are metres, angles are degrees, and +Y is up. Sizes in checks are millimetres. A step may name only earlier steps. Unknown fields, unknown operations and other versions are refused, and so is a step or level that nothing uses. A key that appears twice in one object is refused too, and so are two files whose names differ only by case.

| Operation  | Makes                                                                                                                                  |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| `revolve`  | A welded surface of rings around the up axis, one mesh per level. Smooth normals, corner tangents and open-sky visibility come with it |
| `texture`  | One KTX2 file with its mips, from locked pixels or from the built-in visibility ramp                                                   |
| `material` | Roughness, an optional colour factor and the textures of a surface                                                                     |

`revolve` has two profiles. `superellipse` is a rounded solid between two poles, with exponents for wear, lobes, taper, tilt and twist. `rows` lists each ring as a radius, a height and a texture coordinate. Add `arcDeg` for an open arc. The [beach stone](recipes/beach_stone/recipe.json) uses the first and a [wall of the round house](recipes/house_wall/recipe.json) uses the second. Neither name appears in the Rust modules that evaluate recipes, and a test holds them to that.

**Which side is the front.** Columns run with the angle, from +X towards −Z, and rows run in the order the recipe lists them. Rows listed bottom to top face away from the axis. Rows listed top to bottom face it. Both are surfaces someone may want, so neither is refused. Instead `run` and `measure` report `outwardShare`, the share of the area that faces away from the middle of the part, and `measure` reports `volumeM3` for a closed surface. A negative volume is a solid turned inside out.

An output is one file. Its `nodes` list names what the file holds: the node's name, the step that makes its mesh, a level and a material. The list holds exactly one node today. It is a list so that a file of several parts will not need a new recipe version. Optional `checks` are measured on the file after the game loader has read it back. A failed check publishes nothing.

**Later versions.** A tool that allows more nodes or more operations reads a version 1 recipe as it stands and builds the same files. A recipe that uses anything this tool does not know must state a later `version`, and this tool refuses it with `unsupported-version`.

### Inputs

A recipe reads outside files only through a lock file, named by `inputs` and kept beside the recipe. The lock lists each file with its SHA-256 and size. A run refuses a file that is missing, that leaves the recipe's folder by its path or through a link, or whose bytes no longer match. The error prints the digest it measured, so an intended change is one edit to the lock. The pixels are proved a second time as they are read for the encoder, so a file that changes during a run stops that run, and nothing made from it is kept.

The tool settles what a path names before it reads it. An input must be a regular file of exactly the length its size declares, and a recipe or lock file may hold 4 MiB at most. A pipe or a file of another length is refused without being read.

The only input kind is `rgb8`: rows of red, green and blue bytes from the top left, with no header. The stone's pigment enters this way. Its generator is a port of the game's script and stays outside the recipe modules. `"$tool" stone-inputs DIR` writes the two files that the committed lock names.

### Work

Every point of a mesh casts 32 visibility rays, so work grows with the square of a level's size. `check` counts the ray tests a recipe asks for and estimates the seconds of one core. A recipe that asks for more than 2,000,000,000 tests, about 14 seconds of one core, is refused before a point is placed. The refusal names the heaviest level and the largest `segments` value that fits, or says that no value does.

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
| `encoder.json`        | The encoder's digest, with the size and times of the file it is of  |

**Names.** A step result is named by a hash of what it is built from and of what builds it. What it is built from is the step with its defaults written out and the digests of its inputs. What builds it is the pin of its operation and, for a texture, the digest of the encoder program. A revision is named by a hash of the recipe, its inputs, every step result and the pin of the file writer. The same recipe on the same tool and encoder is always the same revision.

A pin is an operation's version together with the digests of what it writes for the shapes in `src/pins.rs`. When a change to the kernel, the mip filter or the file writer moves one of those bytes, a test fails. The only way to pass it is to renew the digests, and renewed digests name every result afresh. **From the renewal on**, a result built before the change cannot answer to the name of one built after it. Before the renewal it does: see [Changing an operation](#changing-an-operation). The encoder is pinned by the SHA-256 of the program found first on PATH, because its version string does not tell two builds apart. Taking that digest costs about 25 ms here, more than a small edit does. So the store remembers it in `encoder.json` with the file's device, inode, size and times, and takes it again when any of those changes. A rewrite that puts the modification time back still moves the change time, which no program can set.

**Transactions.** A run builds into a private folder inside the store. It reloads every model with the game loader, measures it and applies the checks. Only then does one rename publish the folder, and one more move `head.json`. **A failed edit therefore leaves `head.json` and every revision byte for byte as they were.** The failure is kept in `last-run.json`.

**Reuse.** Each result has its own key. A mesh level depends on the shape and on that level alone. A texture depends on its pixels, its encoding and the encoder. So **a changed material reuses the cached geometry**, and a changed shape reuses the textures. The reply lists both under `rebuilt` and `reused`.

**Damage.** Every cache entry starts with the SHA-256 of its payload, and a read checks it. A record lists the SHA-256 of every published file. Before a run answers `unchanged`, and before `section` or a picture reads a model, the files are compared with the record. Damage fails with `invalid-store` and names what to move out of the store: the damaged file, or the revision that it is in. Move it, do not delete it, if you keep anything of your own there. It is never built into a revision. Paths are made of the names in `head.json` and in a record, and a changed one could lead out of the store. So a revision must be 16 hexadecimal digits and the one that was asked for, and a file must have a plain name that a recipe could give it. Any other name fails the same way, before anything is read or written by it.

**Writers.** A run holds `lock` for its whole transaction, so several writers of one store take turns. Making the store is part of that: writers that all find no store make it once, and a run finishes a store that an earlier one left half made. A revision that another writer has already published counts as published. Each run first clears what an interrupted run left behind: staged folders, half-written files and half-removed revisions, and the pictures of a revision that it had removed.

**Removal.** A revision goes in one rename, to `gone-MARK-…/REVISION`, so a run killed halfway leaves nothing that reads as a revision. Then each file that is still as it was published goes by itself, the record last, and a folder goes only when it is empty. So a file that you put there, or change, while the run is at it goes back to `revisions/REVISION/`. If something else stands there by then, it stays in `gone-MARK-…` and each run tries again. Only a program that has a published file open, or works inside that folder, and writes to the file in the instant before it goes loses that write.

**Leftovers.** The first run puts the store's mark into `lock`: 32 random digits. The name of everything temporary carries the mark, as in `stage-MARK-…`, `write-MARK-…` and `gone-MARK-…`. Only a name with this store's own mark is a leftover, so `write-up.md` and `stage-plans/` are safe beside them. A `lock` that holds anything else, or that is a link, is refused and left as it is.

Two agents that edit the same revision should pass `--parent`. The first to run publishes. The second fails with `parent-moved`, is told the current revision, and publishes nothing over it.

Each run first drops the least recently used cache entries above 256 MiB, and what it then builds comes on top. **A store never holds more than 16 revisions.** A run that has a new one ready drops the oldest just before it publishes. The current and the previous revision always stay. So does one that is not all as a run published it: with a file that its record does not list, a listed file whose bytes changed, or a changed record. When that leaves nothing to drop, the run is refused with `limit-exceeded`. Its `next` names what to move away, and no revision changes. A run that fails or changes nothing drops no revision. In the cache, only an entry whose bytes match the digest it starts with is dropped.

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

### Failures

An `error` holds a stable `code`, the `step` and `field` at fault, a `message`, the `measured` value, what was `allowed`, and `next`: one concrete edit. A fault in a value names that value, as in `steps[0].profile.wear`. When several checks fail, the one that missed by the most leads and the others follow under `related`, largest first.

Advice for a size check is tried on the real builder before it is given. Following it meets the check, or it says that no value does and why: one radius cannot fit two widths at once.

## A worked session

This is real output, cut down with `jq`. `tool` is the built executable.

```console
$ cp -r setup/model_tool/recipes/beach_stone work && tool stone-inputs work > /dev/null
$ tool check work/recipe.json | jq -c '{ok, revision, meshes, work}'
{"ok":true,"revision":"43802465a610719c","meshes":[{"level":0,"step":"pebble","triangles":1496,"visibilityTests":4488000},{"level":1,"step":"pebble","triangles":196,"visibilityTests":80000}],"work":{"allowed":2000000000,"estimatedSeconds":0.03262857142857143,"visibilityTests":4568000}}

$ tool run work/recipe.json --out store | jq -c '{ok, revision, rebuilt, reused}'
{"ok":true,"revision":"43802465a610719c","rebuilt":["colour","normal","visibility","pebble[0]","pebble[1]"],"reused":[]}

$ tool query store measure beach_stone.glb | jq -c '.parts[0] | {sizeMm, triangles, vertices, boundaryEdges, outwardShare, volumeM3}'
{"sizeMm":[82.2,30.9,61.1],"triangles":1496,"vertices":838,"boundaryEdges":0,"outwardShare":1.0,"volumeM3":0.00008733807347610391}

$ tool query store section beach_stone.glb --axis y --at-mm 0 | jq -c '.sections[0] | {segments, openEnds, lengthMm, xMm, zMm}'
{"segments":68,"openEnds":0,"lengthMm":228.37595001328737,"xMm":[-38.41725364327431,43.45637187361717],"zMm":[-29.52278032898903,31.37706220149994]}

$ tool query store budget | jq -c '{withinBudget, totalBytes, parts: [.parts[] | {file, triangles, bytes}]}'
{"withinBudget":true,"totalBytes":506512,"parts":[{"file":"beach_stone.glb","triangles":1496,"bytes":57744},{"file":"beach_stone_lod1.glb","triangles":196,"bytes":10464}]}

$ tool query store summary | jq -c '{tool, codec, inputs: (.inputs | map_values(.sha256[:12]))}'
{"tool":{"name":"leptoskit_model_tool","operations":{"glb":2,"revolve":3,"texture":1},"version":"0.5.2"},"codec":{"encoder":"ktx","identity":"sha256:11b187598b0aae6e991ab8868408f671501fb87430f24be925cc6b77f7897ff8"},"inputs":{"pigmentColour":"1f4f66dadcc3","pigmentNormal":"0862b062928d"}}
```

An edit that fails. The stone becomes 25% wider, which breaks its size check after both models were built:

```console
$ sed -i 's/"halfSizeM": \[0.04,/"halfSizeM": [0.05,/' work/recipe.json
$ sha256sum store/head.json store/revisions/*/* > before.sha256

$ tool run work/recipe.json --out store | jq -c '.error | {code, step, field, measured, next}'
{"code":"check-failed","step":"pebble","field":"outputs[0].checks.sizeMm","measured":[102.7,30.9,61.1],"next":"set `profile.halfSizeM[0]` of step `pebble` to 0.039"}

$ tool query store status | jq -c '{head, lastRunOk: .lastRun.ok}'
{"head":{"previous":null,"revision":"43802465a610719c"},"lastRunOk":false}

$ sha256sum --check --quiet before.sha256 && echo untouched
untouched
```

Undo it and soften the wear instead. Both meshes are rebuilt with their visibility, and the three textures come from the cache:

```console
$ sed -i 's/"halfSizeM": \[0.05,/"halfSizeM": [0.04,/; s/"wear": 0.81/"wear": 0.8/' work/recipe.json
$ tool run work/recipe.json --out store | jq -c '{ok, revision, previous, rebuilt, reused}'
{"ok":true,"revision":"692746cb5476fefa","previous":"43802465a610719c","rebuilt":["pebble[0]","pebble[1]"],"reused":["colour","normal","visibility"]}

$ tool query store changes | jq -c '{edits, results, files: (.files | del(.kept))}'
{"edits":[{"from":0.81,"path":"/steps/pebble/profile/wear","to":0.8}],"results":{"added":[],"changed":["pebble[0]","pebble[1]"],"kept":["colour","normal","skin","visibility"],"removed":[]},"files":{"added":[],"changed":["beach_stone.glb","beach_stone_lod1.glb"],"removed":[]}}
```

A material change. Nothing is rebuilt, and the new models carry the cached geometry:

```console
$ sed -i 's/"roughness": 0.68/"roughness": 0.6/' work/recipe.json
$ tool run work/recipe.json --out store | jq -c '{ok, revision, rebuilt, reused}'
{"ok":true,"revision":"0b73dcf21930e100","rebuilt":[],"reused":["colour","normal","visibility","pebble[0]","pebble[1]"]}

$ tool query store changes | jq -c '{edits, results}'
{"edits":[{"from":0.68,"path":"/steps/skin/roughness","to":0.6}],"results":{"added":[],"changed":["skin"],"kept":["colour","normal","pebble[0]","pebble[1]","visibility"],"removed":[]}}
```

An edit made from a revision that has since been replaced. It is told so, and publishes once it names the current one:

```console
$ sed -i 's/"roughness": 0.6/"roughness": 0.7/' work/recipe.json
$ tool run work/recipe.json --out store --parent 692746cb5476fefa | jq -c '.error | {code, measured, allowed, next}'
{"code":"parent-moved","measured":"0b73dcf21930e100","allowed":"692746cb5476fefa","next":"read `query store changes --from 692746cb5476fefa` for what the other edit did, make your edit to the recipe as it is now, and run it with `--parent 0b73dcf21930e100`"}

$ tool run work/recipe.json --out store --parent 0b73dcf21930e100 | jq -c '{ok, revision, previous, unchanged}'
{"ok":true,"revision":"1da71da2ba484b20","previous":"0b73dcf21930e100","unchanged":false}
```

A published file that changed on disk is not served. The `next` of that failure says to move the revision away, and the same recipe then builds it again from the cache:

```console
$ printf junk > store/revisions/1da71da2ba484b20/beach_stone.glb
$ tool run work/recipe.json --out store | jq -c '.error | {code, measured, allowed}'
{"code":"invalid-store","measured":"ef875a1705a5fdac206be996f4dc1f726ea6b68861eb741c37def7277f179e37","allowed":"fc8fe664a0b35b2bf900d27c050e9005c4045d5aa2cedef7717dd1bba8c10a9d"}

$ mv store/revisions/1da71da2ba484b20 damaged && tool run work/recipe.json --out store | jq -c '{ok, revision, rebuilt, reused}'
{"ok":true,"revision":"1da71da2ba484b20","rebuilt":[],"reused":["colour","normal","visibility","pebble[0]","pebble[1]"]}
```

A mistyped command is answered like any other:

```console
$ tool chekc work/recipe.json | jq -c '.error | {code, message, allowed}'
{"code":"usage","message":"there is no command `chekc`","allowed":["describe","check","run","query","bench","cube","stone","picture","stone-inputs"]}
```

### The same stone, looked at

This starts again from an empty store and ends with the difference between two revisions as a picture. Nothing in it needs an eye until the last file is opened. Lavapipe drew it.

```console
$ tool run work/recipe.json --out store | jq -c '{ok, revision, rebuilt}'
{"ok":true,"revision":"43802465a610719c","rebuilt":["colour","normal","visibility","pebble[0]","pebble[1]"]}

$ tool query store silhouette beach_stone.glb --camera work/review.camera.json | jq -c '{revision, size, silhouette}'
{"revision":"43802465a610719c","size":[512,512],"silhouette":{"boxPx":[48,151,434,213],"centrePx":[268.33,259.01],"coverage":0.274627685546875,"coveredPixels":71992,"cutBy":[]}}

$ tool query store picture beach_stone.glb --camera work/review.camera.json | jq -c '{revision, camera: .camera.name, picture, renderer: .renderer.adapter}'
{"revision":"43802465a610719c","camera":"review","picture":{"bytes":171686,"file":"store/pictures/43802465a610719c/beach_stone@review.png","height":512,"rgbaSha256":"32afd48ea36c9d7887513e825a47a269be6b6a62000fe04234cc3238d7dad22e","width":512},"renderer":"llvmpipe (LLVM 21.1.8, 256 bits)"}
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
{"ok":true,"revision":"a03b8f8714dd3c05","previous":"43802465a610719c","rebuilt":["pebble[0]","pebble[1]"]}

$ tool query store turntable beach_stone.glb --camera work/review.camera.json --views 4 | jq -c '{sheet: .sheet.picture.file, views: [.views[] | {turnDeg, eyeM, boxPx: .silhouette.boxPx}]}'
{"sheet":"store/pictures/a03b8f8714dd3c05/beach_stone@review.turn-04.sheet.png","views":[{"turnDeg":0.0,"eyeM":[0.076,0.11,0.23],"boxPx":[48,142,434,228]},{"turnDeg":90.0,"eyeM":[0.23,0.11,-0.076],"boxPx":[90,139,332,261]},{"turnDeg":180.0,"eyeM":[-0.076,0.11,-0.23],"boxPx":[47,157,420,232]},{"turnDeg":270.0,"eyeM":[-0.23,0.11,0.076],"boxPx":[79,136,338,251]}]}

$ tool query store difference beach_stone.glb --camera work/review.camera.json | jq -c '{from, to, identical, difference, boxes: [.silhouettes.from.boxPx, .silhouettes.to.boxPx], picture: .pictures.difference.file, gain: .pictures.differenceGain}'
{"from":"43802465a610719c","to":"a03b8f8714dd3c05","identical":false,"difference":{"boxPx":[48,142,434,228],"differentPixels":76868,"max":155,"mean":3.5267601013183594,"overThreshold":51040,"threshold":8},"boxes":[[48,151,434,213],[48,142,434,228]],"picture":"store/pictures/a03b8f8714dd3c05/beach_stone@review.difference-43802465a610719c.png","gain":1}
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

The target is 75 ms and 96 MiB. On a quiet Intel Xeon at 2.20 GHz with eight logical cores, pinned to four, the median was 44.6 ms, the 95th percentile 45.8 ms and the peak 7.5 MiB. That was measured before the store checked digests, and before `bench` recorded the load average. The host has not been quiet since, so the figure has not been repeated for the code as it is now:

| What was measured, median of 30           | Load average, 1 minute | Before the digest checks | Now          |
| ----------------------------------------- | ---------------------- | ------------------------ | ------------ |
| Time from start to exit                   | Not recorded, quiet    | 44.6 ms                  | Not measured |
| Time from start to exit                   | 42                     | 92.2 ms                  | 88.9 ms      |
| Time from start to exit                   | 46 to 49               | 111.7 ms                 | 143.7 ms     |
| Processor time of the process, two rounds | 56                     | 76 and 77 ms             | 82 and 83 ms |
| Peak memory                               | 42 to 49               | 7.7 to 7.8 MiB           | 8.0 MiB      |

The two builds ran one after the other in each row. At those loads the time from start to exit is noise: an independent review measured medians of 147 to 284 ms at loads of 30 to 66. Processor time is steadier. It puts the cost of what the review added at about 6 ms, or 8%. About 4 ms of that is the SHA-256 of the three reused textures, 438 KB at the 100 MB a second that this processor manages. So the quiet figure for this code is probably near 48 ms, and that is an estimate, not a measurement. About half of the quiet time is the visibility rays, which test every triangle.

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

The development host has no GPU, so lavapipe drew on four cores of the processor, an Intel Xeon at 2.20 GHz shared with other builds:

| M, median of 30                         | Load average | Median | p95      | Least  | Opening  | First picture | Fresh process | Peak memory |
| --------------------------------------- | ------------ | ------ | -------- | ------ | -------- | ------------- | ------------- | ----------- |
| Beach stone, 1,496 triangles            | 47           | 106 ms | 496 ms   | 56 ms  | 756 ms   | 1,482 ms      | 1,698 ms      | 113 MiB     |
| Beach stone again                       | 49           | 109 ms | 274 ms   | 64 ms  | 770 ms   | 726 ms        | 1,053 ms      | 113 MiB     |
| The same at 104 × 106, 21,840 triangles | 46           | 362 ms | 1,176 ms | 155 ms | 234 ms   | 676 ms        | 2,791 ms      | 124 MiB     |
| The same again                          | 48           | 654 ms | 1,162 ms | 190 ms | 1,281 ms | 1,590 ms      | 2,453 ms      | 130 MiB     |

**M misses its 80 ms here**, and the scene is smaller than the 80,000 triangles that the contract names, because a recipe cannot make that many. Drawing is 73 to 92% of the time. Encoding the PNG takes 1.4 ms, and the digest of the pixels about 20 ms on a processor without SHA instructions.

**N needs a GPU that this host lacks.** A still with history is 65 frames. One trial on lavapipe took 174 seconds, which says nothing about a target of 500 ms, so no number is recorded. Run the N command above on a machine with a GPU.

## The fixed stone command

```sh
"$tool" cube
"$tool" stone out/stone
"$tool" picture out/stone
```

Choose a new directory for each export. Both GLBs share the colour, normal and visibility mip chains. The tool stages the files beside the destination and renames the directory after the game loader accepts both levels. An optional integer after the directory changes the pigment seed for concurrent runs. Omit it to match the script's seeds 13 and 39.

The stone uses the script's triangle diagonals and corner UVs. It stays welded for smooth normals and the 32 visibility rays at each point. The ray pattern uses a local orthonormal frame, so its azimuth can differ from the reference. A ray starts a little off its surface, by 0.55% of the longest side of the object, so a shape is lit the same at any size. The KTX encoder runs with one worker. Compare bytes with the same build, CPU and encoder. Cross-platform reproducibility remains a separate experiment.

The picture reads the level-zero file back from disk. It uses the review camera's eye and vertical field of view with a square crop, a directional light and a plain background. It has no ground plane or contact shadow. The picture sits outside the deterministic asset set. It knows only the stone, and stays as the reference that slice 1 was reviewed with. Use `query FOLDER picture` for anything else.

## Changing an operation

This is for work on the tool itself: on the kernel, the mip filter or the file writer. The pins are held to the sources by a test, and a run does not repeat it. So between a change and the renewal of its pin, an old store misleads. The changed tool takes what the old code left there, answers `unchanged` for a recipe that it would now build differently, and leaves its own results under the old names.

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

- **One shape operation.** A surface is rings around an axis. A straight wall run, a panel, a box, a cut opening and a join of two surfaces all need operations that do not exist.
- **No pigment operation.** Colour and normal pixels come from outside as locked `rgb8` files. Textures must be a power of two a side and at least as wide as tall.
- **One part in a picture.** A picture shows one file on an empty stage. It cannot show a wall beside a wall, a part in the game's own scene, or a reference photograph to compare with. There is no depth picture, no crop and no mask of object names.
- **A picture costs a device.** Every `query` starts a process, finds an adapter and compiles the shaders again. That is about a second here, and more than the drawing itself. A process that stays would save it, and there is none.
- **No random numbers.** The recipe has no `seed`, because no operation draws one.
- **Models under 21,845 triangles a level**, with one node a file, one primitive and a material that is not a metal.
- **Writers wait, and nothing more.** Runs into one store take turns behind a file lock. There is no queue, no timeout and no merge of two edits: the one that lost is told so and starts again from the current recipe.
- **A wrapper hides its encoder.** The encoder is pinned by the bytes of the program on PATH. A script that starts another program is pinned as the script, and a change to what it starts goes unseen.
- **No budget for memory or workers.** The ray tests of a recipe are bounded. Its memory is bounded only through the triangle limit, and an evaluation uses one thread.
