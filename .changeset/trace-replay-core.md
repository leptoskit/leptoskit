---
"leptoskit_native": minor
"leptoskit_trace": minor
"leptoskit_wasm": minor
---

# Deterministic trace recording and replay for Wasm guests

Add the core record-and-replay foundation for native Wasm guests:

- **`leptoskit_trace`**: new platform-free crate defining the portable `.lktrace` trace format (header, sequence-numbered input tape with millisecond offsets, commit and plugin-request observations, and session outcome), compressed JSON codec (`LKTRACE1` magic + format version + gzip via `flate2`), replay outcome and tree snapshot types (`Reproduced`, `Diverged`, `NotReproduced`), and shape-preserving / fixed-length secure text redaction (`Redaction` policy defaulting to recording everything).
- **`leptoskit_native` (`guest` feature)**: installs a panic hook that writes the panic message and source location into a fixed static buffer without heap allocation and exports it through the optional `leptoskit_panic_info() -> i64` ABI function. No new host import is required, so older hosts continue to load newer guests.
- **`leptoskit_wasm`**: adds opt-in recording (`WasmHost::start_recording` / `take_trace`, off by default at one branch and zero allocations) capturing every host-to-guest boundary input and observation up to an 8 MiB default cap, reads `leptoskit_panic_info` after traps, and adds `leptoskit_wasm::replay` for exact headless replay with guest SHA-256 verification, observation divergence detection, and `--until <step>` element tree inspection.
