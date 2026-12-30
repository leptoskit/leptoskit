//! <!-- {=wireSummary|trim|linePrefix:"//! ":true} -->
//!
//! Schema-aware, adaptive columnar binary wire format (`LKW v1`, media type
//! `application/vnd.leptoskit.wire.v1`) for Rust and multi-language RPCs. Works with plain
//! `serde::Serialize` / `Deserialize` types, transposes arrays of 4+ structs into compact
//! per-field columns with automatic codec selection, supports both self-describing and
//! fingerprint-cached schema modes, and decodes cleanly with zero-dependency TypeScript,
//! Python, Go, Dart, and Wasm decoders.
//!
//! <!-- {/wireSummary} -->
//!
//! **LKW v1 (`leptoskit_wire`)**: a schema-aware, adaptive columnar binary wire
//! format for Rust and multi-language RPCs.
//!
//! # Why LKW?
//!
//! - **Zero extra derives**: works directly with any `#[derive(Serialize, Deserialize)]`
//!   Rust type — full algebraic data types (`enum` unit/newtype/tuple/struct variants),
//!   `Option`, `Result`, tuples, fixed arrays, `Vec<u8>` (raw bytes, no base64),
//!   `u8..u128`/`i8..i128`, `f32`/`f64`, maps with arbitrary keys, and `serde_json::Value`.
//! - **Adaptive columnar Struct-of-Arrays (`SoA`)**: sequences of 4+ items automatically
//!   transpose into length-delimited per-field columns where each column independently
//!   selects its smallest encoding (`CONST`, `RLE`, `BITPACK` + Frame-of-Reference,
//!   `DELTA`, `DELTA_BITPACK`, `DICT`, `PREFIX` front-coding, `XOR_BYTE`, or bit-exact
//!   `SCALED_INT`), while single structs pack `bool` and `Option` flags into a leading
//!   bitmask.
//! - **Two-mode schema evolution**:
//!   - *Self-describing mode* embeds a compact `SchemaTable` once per frame (not per row!)
//!     so any language or `DevTools` inspector can decode frames without pre-shared schemas.
//!   - *Compiled / cached mode* (`SchemaCache` / `to_bytes_compiled`) omits the schema table
//!     entirely and validates compatibility via a 64-bit `xxh3` fingerprint — shrinking tiny
//!     RPCs down to 3+ bytes.
//!   - Length-delimited struct columns allow $O(1)$ skipping of unknown trailing fields.
//! - **100% safe Rust (`unsafe_code = "deny"`)** with `#![no_std]` + `alloc` support,
//!   strict pre-allocation [`Limits`], and a built-in pure-Rust LZ4 block codec + optional Raw Deflate.

#![no_std]

extern crate alloc;
#[cfg(feature = "std")]
extern crate std;

pub mod codec;
pub mod column;
pub mod de;
mod direct_de;
mod direct_ser;
pub mod error;
pub mod limits;
pub mod lz4;

pub mod schema;
pub mod ser;
pub mod value;
pub mod varint;

pub use codec::CONTENT_TYPE;
pub use codec::Compression;
pub use codec::DEFAULT_SCHEMA_CACHE_ENTRIES;
pub use codec::DecodedFrame;
pub use codec::LIVE_SUBPROTOCOL;
pub use codec::MAGIC;
pub use codec::Options;
pub use codec::SchemaCache;
pub use codec::VERSION;
pub use codec::decode_frame;
pub use codec::extract_schema;
pub use codec::from_bytes;
pub use codec::from_bytes_with;
#[cfg(feature = "json")]
pub use codec::from_json_value;
pub use codec::to_bytes;
pub use codec::to_bytes_compiled;
pub use codec::to_bytes_with;
pub use codec::to_bytes_with_schema;
#[cfg(feature = "json")]
pub use codec::to_json_value;
#[cfg(feature = "json")]
pub use codec::to_json_value_with;
pub use error::Error;
pub use error::Result;
pub use limits::Limits;
pub use schema::FieldDef;
pub use schema::Schema;
pub use schema::SchemaTable;
pub use schema::TypeDef;
pub use schema::TypeId;
pub use schema::VariantDef;
pub use schema::VariantKind;
pub use value::DynValue;
