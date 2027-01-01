# Model tool

This private executable is where the [modelling engine](../../docs/design/modelling-engine.md) is tried out. It does two things:

- It evaluates a **recipe**, a JSON file that describes an asset, into checked GLB and KTX2 files, and answers questions about the result as JSON. This is slice 3, and the part an agent uses.
- It keeps the fixed `stone` command of slice 1, which builds the [RPG beach stone](https://github.com/leptoskit/rpg/tree/fbc14bb336dad3167c56b767571f98252244c072/art/blender/props) without a recipe. The stone recipe must give the same five files, byte for byte.

Run from the workspace root with KTX-Software 4.4.2 (`ktx`) on PATH. Only `picture` needs a GPU.

```sh
export CARGO_BUILD_JOBS=4
devenv shell -- mbx build --profile model-tool -p leptoskit_model_tool
tool=target/model-tool/leptoskit_model_tool
devenv shell -- mbx test --release -p leptoskit_model_tool -- --include-ignored
```

For CPU-only workers that do not render pictures, build with `--no-default-features` to strip the GPU preview path under LTO.

Tests marked as ignored need `ktx`. The others prove the same behaviour on the two recipes with their textures taken away, so they run anywhere.

## The loop for an agent

1. `"$tool" describe` prints the recipe's fields, units, limits, commands and two worked recipes. `"$tool" describe revolve` prints one operation.
2. `"$tool" check RECIPE` validates the recipe and its inputs and says what a run would build. It builds nothing.
3. `"$tool" run RECIPE --out FOLDER` evaluates the recipe as one transaction and publishes a revision.
4. `"$tool" query FOLDER QUESTION` reads a revision. Edit the recipe, run again, and ask what changed.

Every command prints one JSON object on standard output. It holds `"ok": true` and the answer, or `"ok": false` and an `error`. The exit status is 1 on failure. Add `--pretty` to indent a reply.

### The recipe

A recipe is an ordered list of named steps and the files they publish. Lengths are metres, angles are degrees, and +Y is up. Sizes in checks are millimetres. A step may name only earlier steps. Unknown fields, unknown operations and other versions are refused, and so is a step or level that nothing uses.

| Operation  | Makes                                                                                                                                  |
| ---------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| `revolve`  | A welded surface of rings around the up axis, one mesh per level. Smooth normals, corner tangents and open-sky visibility come with it |
| `texture`  | One KTX2 file with its mips, from locked pixels or from the built-in visibility ramp                                                   |
| `material` | Roughness, an optional colour factor and the textures of a surface                                                                     |

`revolve` has two profiles. `superellipse` is a rounded solid between two poles, with exponents for wear, lobes, taper, tilt and twist. `rows` lists each ring as a radius, a height and a texture coordinate. Add `arcDeg` for an open arc. The [beach stone](recipes/beach_stone/recipe.json) uses the first and a [wall of the round house](recipes/house_wall/recipe.json) uses the second. Neither name appears in the Rust modules that evaluate recipes, and a test holds them to that.

An output names a step, a level, the node name in the file, a material and optional `checks`. The tool measures checks on the file after the game loader has read it back. A failed check publishes nothing.

### Inputs

A recipe reads outside files only through a lock file, named by `inputs` and kept beside the recipe. The lock lists each file with its SHA-256. A run refuses a file that is missing, that leaves the recipe's folder, or whose bytes no longer match. The error prints the digest it measured, so an intended change is one edit to the lock.

The only input kind is `rgb8`: rows of red, green and blue bytes from the top left, with no header. The stone's pigment enters this way. Its generator is a port of the game's script and stays outside the recipe modules. `"$tool" stone-inputs DIR` writes the two files that the committed lock names.

### The store

`FOLDER` is a store. Nothing in it is precious: every file can be rebuilt from the recipe and its inputs.

| Path                  | Holds                                                               |
| --------------------- | ------------------------------------------------------------------- |
| `head.json`           | The current revision and the one before it                          |
| `revisions/REVISION/` | The published files of one revision and `revision.json`, its record |
| `cache/`              | Step results, by the hash of what produced them                     |
| `last-run.json`       | The reply of the last run, also when it failed                      |

A revision is named by a hash of the recipe with its defaults written out, the digests of its inputs and the version of each operation. The same recipe is always the same revision.

A run builds into a private folder inside the store. It reloads every model with the game loader, measures it and applies the checks. Only then does one rename publish the folder, and one more move `head.json`. **A failed edit therefore leaves `head.json` and every revision byte for byte as they were.** The failure is kept in `last-run.json`.

Each result has its own key. A mesh level depends on the shape and on that level alone. A texture depends on its pixels, encoding, and the active encoder identity (name, version and settings digest). So **a changed material reuses the cached geometry**, and a changed shape reuses the textures. The reply lists both under `rebuilt` and `reused`.

The cache drops its least recently used entries above 256 MiB. The store keeps the 16 newest revisions, and always the current and previous ones. Use one store per agent: two runs into one store at the same time are not coordinated.

### Questions

| Query                                   | Answer                                                                                            |
| --------------------------------------- | ------------------------------------------------------------------------------------------------- |
| `status`                                | The current revision, and the last run's reply with its failure                                   |
| `summary`                               | Named parts, files, textures and results                                                          |
| `measure PART`                          | Size in mm, bounds, area, triangles, vertices, points, and open or tangled edges, for every level |
| `budget`                                | Every check with what was measured and allowed, and bytes by file                                 |
| `changes [--from REVISION]`             | The edited fields, the results that changed or stayed, the changed files and what moved           |
| `section PART --axis x\|y\|z --at-mm N` | The outline on a plane: its extent, length, and ends left open                                    |

`PART` is a node name or a file name. Add `--revision REVISION` to ask about an earlier revision. The start of its name is enough.

### Failures

An `error` holds a stable `code`, the `step` and `field` at fault, a `message`, the `measured` value, what was `allowed`, and `next`: one concrete edit. When several checks fail, the others follow under `related`.

## A worked session

This is real output, cut down with `jq`. `tool` is the built executable.

```console
$ cp -r setup/model_tool/recipes/beach_stone work && tool stone-inputs work > /dev/null
$ tool check work/recipe.json | jq -c '{ok, revision, meshes}'
{"ok":true,"revision":"56dc375293556069","meshes":[{"level":0,"step":"pebble","triangles":1496},{"level":1,"step":"pebble","triangles":196}]}

$ tool run work/recipe.json --out store | jq -c '{ok, revision, rebuilt, reused}'
{"ok":true,"revision":"56dc375293556069","rebuilt":["colour","normal","visibility","pebble[0]","pebble[1]"],"reused":[]}

$ tool query store measure beach_stone.glb | jq -c '.parts[0] | {sizeMm, triangles, vertices, boundaryEdges, areaM2}'
{"sizeMm":[82.2,30.9,61.1],"triangles":1496,"vertices":838,"boundaryEdges":0,"areaM2":0.010949915267109795}

$ tool query store section beach_stone.glb --axis y --at-mm 0 | jq -c '.sections[0] | {segments, openEnds, lengthMm, xMm, zMm}'
{"segments":68,"openEnds":0,"lengthMm":228.37595001328737,"xMm":[-38.41725364327431,43.45637187361717],"zMm":[-29.52278032898903,31.37706220149994]}

$ tool query store budget | jq -c '{withinBudget, totalBytes, parts: [.parts[] | {file, triangles, bytes}]}'
{"withinBudget":true,"totalBytes":506512,"parts":[{"file":"beach_stone.glb","triangles":1496,"bytes":57744},{"file":"beach_stone_lod1.glb","triangles":196,"bytes":10464}]}
```

An edit that fails. The stone becomes 25% wider, which breaks its size check after both models were built:

```console
$ sed -i 's/"halfSizeM": \[0.04,/"halfSizeM": [0.05,/' work/recipe.json
$ sha256sum store/head.json store/revisions/*/* > before.sha256
$ tool run work/recipe.json --out store | jq -c '.error | {code, step, field, measured, next}'
{"code":"check-failed","step":"pebble","field":"outputs[0].checks.sizeMm","measured":[102.7,30.9,61.1],"next":"set `profile.halfSizeM[0]` of step `pebble` to 0.0389"}

$ tool query store status | jq -c '{head, lastRunOk: .lastRun.ok}'
{"head":{"previous":null,"revision":"56dc375293556069"},"lastRunOk":false}

$ sha256sum --check --quiet before.sha256 && echo untouched
untouched
```

Undo it and soften the wear instead. Both meshes are rebuilt with their visibility, and the three textures come from the cache:

```console
$ sed -i 's/"halfSizeM": \[0.05,/"halfSizeM": [0.04,/; s/"wear": 0.81/"wear": 0.8/' work/recipe.json
$ tool run work/recipe.json --out store | jq -c '{ok, revision, previous, rebuilt, reused}'
{"ok":true,"revision":"ee39beb6f6f8dfa7","previous":"56dc375293556069","rebuilt":["pebble[0]","pebble[1]"],"reused":["colour","normal","visibility"]}

$ tool query store changes | jq -c '{edits, changed, kept, changedFiles}'
{"edits":[{"from":0.81,"path":"/steps/0/profile/wear","to":0.8}],"changed":["pebble[0]","pebble[1]"],"kept":["colour","normal","skin","visibility"],"changedFiles":["beach_stone.glb","beach_stone_lod1.glb"]}
```

A material change. Nothing is rebuilt, and the new models carry the cached geometry:

```console
$ sed -i 's/"roughness": 0.68/"roughness": 0.6/' work/recipe.json
$ tool run work/recipe.json --out store | jq -c '{ok, revision, rebuilt, reused}'
{"ok":true,"revision":"b8121f7cd1795fb2","rebuilt":[],"reused":["colour","normal","visibility","pebble[0]","pebble[1]"]}

$ tool query store changes | jq -c '{edits, changed, kept}'
{"edits":[{"from":0.68,"path":"/steps/4/roughness","to":0.6}],"changed":["skin"],"kept":["colour","normal","pebble[0]","pebble[1]","visibility"]}
```

## Timing an edit

`"$tool" bench PARENT EDITED` times the edit from one recipe to another. It evaluates `PARENT` once. Each turn then copies that store and starts a fresh process that evaluates `EDITED` into the copy, so the edited result is never already there. It discards 3 warm-ups, records 30 repetitions, and reports the median, the 95th percentile and the largest resident memory.

The time runs from starting the process to its exit. The memory is the kernel's high-water mark for that process, which the run reports itself. The run also counts the encoder processes it started. When that count is 0, as it is when every texture is cached or encoded in-process through `libktx`, the process is the whole process tree.

Task C of the [performance contract](../../docs/design/modelling-engine.md#performance-contract) is this edit on the stone: wear 0.81 to 0.80, both meshes, their visibility and both GLBs again.

```sh
cp -r setup/model_tool/recipes/beach_stone work && "$tool" stone-inputs work
sed 's/"wear": 0.81/"wear": 0.8/' work/recipe.json > work/edited.json
taskset -c 0-3 "$tool" bench work/recipe.json work/edited.json
```

Visibility rays use a bounding-volume hierarchy over the welded mesh, and reload keeps decoded textures alive across levels.

## The fixed stone command

```sh
"$tool" cube
"$tool" stone out/stone
"$tool" picture out/stone
```

Choose a new directory for each export. Both GLBs share the colour, normal and visibility mip chains. The tool stages the files beside the destination and renames the directory after the game loader accepts both levels. An optional integer after the directory changes the pigment seed for concurrent runs. Omit it to match the script's seeds 13 and 39.

The stone uses the script's triangle diagonals and corner UVs. It stays welded for smooth normals and the 32 visibility rays at each point. The ray pattern uses a local orthonormal frame, so its azimuth can differ from the reference. When KTX-Software 4.4.2's shared `libktx` sits beside `ktx` on PATH, both `stone` and recipes encode in-process with identical UASTC/BC7/BC5 output and fall back to the `ktx` CLI otherwise. A cross-process lock pool bounds concurrent workers to the host core count while giving an idle run all cores. Compare bytes with the same build, CPU and codec version. Cross-platform reproducibility remains a separate experiment.

The picture reads the level-zero file back from disk. It uses the review camera's eye and vertical field of view with a square crop, a directional light and a plain background. It has no ground plane or contact shadow. The picture sits outside the deterministic asset set, and it still knows only the stone.

## What a recipe cannot do yet

- **One shape operation.** A surface is rings around an axis. A straight wall run, a panel, a box, a cut opening and a join of two surfaces all need operations that do not exist.
- **No pigment operation.** Colour and normal pixels come from outside as locked `rgb8` files. Textures must be a power of two a side and at least as wide as tall.
- **No picture of a recipe.** `picture` is the fixed stone view. A wall has no camera.
- **No random numbers.** The recipe has no `seed`, because no operation draws one.
- **Models under 21,845 triangles a level**, with one node, one primitive and a material that is not a metal.
- **One writer per store.** The store has no lock and no expected-parent check.
