# Beach stone experiment

This private executable exercises [slice 1](../../docs/design/modelling-engine.md) on the [RPG prop](https://github.com/leptoskit/rpg/tree/fbc14bb336dad3167c56b767571f98252244c072/art/blender/props). Run from the workspace root with KTX-Software 4.4.2 (`ktx`) on PATH. Only the picture needs a GPU.

```sh
export CARGO_BUILD_JOBS=4
devenv shell -- mbx build --profile model-tool -p leptoskit_model_tool
tool=target/model-tool/leptoskit_model_tool
"$tool" cube
"$tool" stone out/stone
"$tool" picture out/stone
devenv shell -- mbx test --release -p leptoskit_model_tool -- --include-ignored
```

For CPU-only workers that do not render pictures, build with `--no-default-features` to strip the GPU preview path under LTO.

Choose a new directory for each export. Both GLBs share the colour, normal and visibility mip chains. The tool stages the files beside the destination and renames the directory after the game loader accepts both levels. An optional integer after the directory changes the pigment seed for concurrent runs. Omit it to match the script's seeds 13 and 39.

The stone uses the script's triangle diagonals and corner UVs. It stays welded for smooth normals and the 32 visibility rays at each point. The ray pattern uses a local orthonormal frame, so its azimuth can differ from the reference. When KTX-Software 4.4.2's shared `libktx` sits beside `ktx` on PATH, the tool encodes in-process with identical UASTC/BC7/BC5 output and falls back to the `ktx` CLI otherwise. A cross-process lock pool bounds concurrent workers to the host core count while giving an idle run all cores. Compare bytes with the same build, CPU and codec version. Cross-platform reproducibility remains a separate experiment.

The picture reads the level-zero file back from disk. It uses the review camera's eye and vertical field of view with a square crop, a directional light and a plain background. It has no ground plane or contact shadow. The picture sits outside the deterministic asset set.
