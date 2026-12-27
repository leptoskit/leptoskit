---
"leptoskit_cli": minor
---

# Install the released CLI in generated Dockerfiles

`leptoskit generate deploy` writes a Dockerfile that downloads the released `leptoskit` binary and checks its checksum, instead of compiling the CLI with `cargo install`. The first image build of an app is several minutes shorter. The binaryen download is now pinned by checksum too, as esbuild's is.

An existing Dockerfile keeps its `cargo install` line until you run `leptoskit generate deploy --force`.
