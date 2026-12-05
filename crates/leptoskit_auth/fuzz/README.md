# Fuzzing the SAML checks

Two [`cargo fuzz`](https://github.com/rust-fuzz/cargo-fuzz) targets for the checks in `src/saml.rs` and `src/xmldsig.rs`:

- `saml_response` checks its input as the response to one of the sign-ins in `../tests/data/saml/corpus`, the one its first byte picks among the accepted responses. It must never panic, and a response it accepts must say exactly what that sign-in's real response says: the same name, attributes, session, and how and when the person signed in. The keys signed nothing else, so anything more would be a signature that didn't cover what was read.
- `saml_metadata` reads its input as an identity provider's metadata. It must never panic.

They call the checks through `leptoskit_auth::saml_fuzzing`, which only a build with `--cfg fuzzing` has. `cargo fuzz` sets it.

This folder is its own workspace, so the repository's builds don't see it. It keeps no `Cargo.lock`: copy the repository's in first, to build with the same versions.

## Running them

`cargo fuzz` needs a nightly toolchain:

```sh
rustup toolchain install nightly --profile minimal
cargo install cargo-fuzz --locked
cd crates/leptoskit_auth/fuzz
cp ../../../Cargo.lock .
python3 -I seeds.py
cargo +nightly fuzz run -O saml_response corpus/saml_response -- \
  -dict=saml.dict -max_len=65536 -max_total_time=1800 -fork=2
cargo +nightly fuzz run -O saml_metadata corpus/saml_metadata -- \
  -dict=saml.dict -max_len=65536 -max_total_time=600
```

`seeds.py` writes the starting corpora: each accepted response with its case's index in front, and the metadata files. `saml.dict` holds pieces of XML, SAML and XML signatures for libFuzzer to put in. A failure is saved under `artifacts/`; run it again with `cargo +nightly fuzz run -O saml_response artifacts/saml_response/<file>`.

The library's own tests do the same without a nightly toolchain: `saml::corpus::mutations` mutates each accepted response with a fixed seed and checks the same two things. `SAML_MUTATIONS` and `SAML_MUTATION_SEED` make it search further.
