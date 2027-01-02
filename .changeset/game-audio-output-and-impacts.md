---
"leptoskit_game": major
---

# Live game audio, codecs, and material impact sounds

`leptoskit_game` now ships live audio output behind the opt-in `audio` feature alongside a pure-Rust physical material impact sound API that works both headless and live:

- **Opt-in `audio` feature (`default = []` unchanged)**: with `audio` off, zero extra crates enter the dependency graph and offscreen `AudioMixer::mix_stereo` stays bit-for-bit deterministic. With `audio` on, `AudioOutput` and `AudioOutputPlugin` stream stereo `f32` PCM via `cpal` on desktop (falling back silently with one warning on headless machines) and via Web Audio (`AudioContext` waiting for the first user gesture) when paired with `web` on `wasm32-unknown-unknown`.
- **MP3 and Ogg Vorbis decoding**: `AudioClip::from_mp3`, `AudioClip::from_ogg`, and `AudioClip::decode` decode compressed audio into normalized mono `f32` clips via `symphonia`, rejecting corrupt or truncated streams with `AudioError`.
- **Heard-position tracking and click-free pause/resume**: `SpatialAudioSource` and `AudioOutput` expose `heard_secs()` and `heard_cursor_samples()` adjusted for device/buffer latency so lip-sync follows audible output. `pause()` silences output within `< 100 ms` while freezing the playback cursor, and `resume()` continues cleanly from the exact paused position.
- **Physical material impact synthesis**: `ImpactMaterial` (`Wood`, `Clay`, `Stone`, `Metal`, `Cloth`, `Earth`, `Water`), `MaterialAcousticProfile`, `ImpactStrength`, `AudioMixer::play_impact`, and `play_impact(world, ...)` synthesize, cache, and spatialize distinct material-pair and strength impacts with zero steady-state heap allocations.
