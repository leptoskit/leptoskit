# RPC wire

JSON is easy to inspect with `curl` and call from any third-party tool, but sending tables, feeds, telemetry, or binary blobs as JSON repeats every field name on every row and expands bytes into text or number arrays. leptoskit lets every RPC endpoint speak **JSON** (`application/json`) and **LKW v1 binary columnar wire** (`application/vnd.leptoskit.wire.v1`) simultaneously on the same routes, with no changes to your Rust handlers or data types.

## Enabling binary wire

Add `"wire"` to `[rpc].transports` in `leptoskit.toml`:

```toml
[rpc]
transports = ["json", "wire"]
# Optional: make binary wire the default for first-party apps and newly generated SDKs
default_transport = "wire"
```

When both transports are enabled, the server negotiates the format per request on `POST /rpc/<op>` from the `Content-Type` and `Accept` headers:

- `curl`, webhooks, and older JSON clients keep sending `application/json` and receive `application/json`.
- First-party apps and generated SDKs send `application/vnd.leptoskit.wire.v1` and receive compact columnar binary frames.
- If a server is configured with `transports = ["json"]` (the default), requests with another content type are rejected with `415 Unsupported Media Type` and unacceptable `Accept` headers receive `406 Not Acceptable`.
- When you build a server manually in Rust, call `Server::new(db).with_wire()` (or `.transports(TransportSet::BOTH)`) to enable both transports.

## Protocol summary

- **Content-Type:** `application/json` (always enabled by default) and `application/vnd.leptoskit.wire.v1` (when `"wire"` is in `[rpc].transports`).
- **HTTP entrypoint:** `POST /rpc/<op>` — `[rpc].path` moves the prefix (the JSON routes also stay mounted on `/api`); the app's entrypoint applies it, and the app's own client and every generated client follow it.
- **Live socket:** `GET /live` — `[rpc].live_path` moves it, or it follows `{path}/live` once `path` moves; clients follow it too.
- **Arguments** are one object (the generated struct for the function) serialized through serde. Field attributes `#[serde(...)]` and `#[schemars(...)]` on the function parameters land on that struct. `schemars::JsonSchema` is the validation and description library for those arguments.
- **Results** are the `T` in `rpc::Result<T>`, encoded with serde. Annotate that type with `Serialize`, `Deserialize`, and whatever serde attributes it needs. It does not need a second codec.

A query or mutation can take its context as the first argument, or omit it and read the same value from the task:

```rust
#[rpc::query]
pub async fn notes(starting: Option<String>) -> rpc::Result<Vec<String>> {
	let cx = rpc::cx()?;
	let notes = Note::query().all(cx.db()).await?;
	Ok(notes.into_iter().map(|note| note.title).collect())
}
```

`rpc::cx()` is the query. `rpc::mutation_cx()` is the mutation. Hold the returned `Arc` for as long as you use it. Passing `cx: &rpc::QueryCx` still works, and nested `rpc::call` uses that reference.

## How LKW v1 works

LKW v1 is a self-describing, Rust-native binary format that encodes full Rust data types — structs, tuples, fixed arrays, byte buffers, and rich `enum` variants — without a separate `.proto` schema file:

- **Small payloads** (single structs and short lists under 8 rows) write compact row records with bit-packed boolean and `Option` masks and varint integers.
- **Tables and lists** (8 or more rows) automatically transpose into columns and pick the smallest leaf codec per column (delta-bitpacking for timestamps and IDs, dictionary encoding for repeated strings, scaled-integer encoding for decimals, prefix compression for UUIDs and URLs, and bitmaps or RLE for booleans).
- **Smart Auto-LZ4 (the default `"wire"` mode):** frames smaller than 384 bytes skip compression entirely so tiny single-row RPCs pay zero compression overhead. Larger frames try LZ4 and fall back to uncompressed if the data is already incompressible (such as encrypted bytes or JPEG/PNG images).

Use plain `"wire"` by default. Two optional overrides exist for specialized deployments:

| Mode             | `Accept` / `Content-Type` parameter | When to use it                                                               |
| ---------------- | ----------------------------------- | ---------------------------------------------------------------------------- |
| `"wire"`         | *(default, Auto-LZ4)*               | Default for nearly every app: tiny RPCs skip LZ4, tables compress 50x–600x.  |
| `"wire+raw"`     | `; compress=none`                   | Behind an edge proxy that already applies Brotli or zstd on a fast LAN.      |
| `"wire+deflate"` | `; compress=deflate`                | Bandwidth-constrained links where maximum compression outweighs extra CPU.   |

## Selecting binary wire in clients

When `default_transport = "wire"` is set in `leptoskit.toml`, first-party app builds and newly generated SDKs use `"wire"` automatically. You can also opt in or override the transport per client:

**First-party Rust app client:**

```rust
use leptoskit::rpc::client::{self, ClientConfig};

client::configure(ClientConfig::new().origin("https://api.example.com").wire());
```

**Generated SDKs** (zero external runtime dependencies for TypeScript, Python, Go, and Dart; see [Sharing the RPC](../guide/13-sharing-the-rpc.md#binary-wire-in-generated-clients)):

- **TypeScript:** `new Client({ serverUrl: "https://api.example.com", transport: "wire" })`
- **Python (sync and `AsyncClient`):** `Client("https://api.example.com", transport="wire")`
- **Go:** `&api.Client{ServerURL: "https://api.example.com", Transport: api.TransportWire}`
- **Dart / Flutter:** `Client(serverUrl: 'https://api.example.com', transport: WireTransport.wire)`
- **Rust SDK:** `Client::with_server_url("https://api.example.com").with_wire()`
- **Generated CLI (`--target cli`):** `my-cli --transport wire …` (supports `json`, `wire`, `wire+raw`, `wire+lz4`, and `wire+deflate`, or via `<CLI>_TRANSPORT` / `LEPTOSKIT_RPC_TRANSPORT`)

You can also override `[rpc].transports` and `[rpc].default_transport` for a single generation run with `leptoskit rpc generate --transport json,wire --default-transport wire`.

## What each platform does

| Platform                                                          | What happens with binary wire enabled                                                                                                                                   |
| ----------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Web                                                               | First-party Rust web builds and generated TypeScript clients send `POST /rpc/<op>` with `application/vnd.leptoskit.wire.v1` and decode binary responses directly in memory. |
| iOS, Android, macOS, Windows, Linux, and HarmonyOS (experimental) | Native app guests encode and decode LKW v1 binary frames inside the guest and send raw bytes through the HTTP plugin.                                                   |
| The terminal                                                      | Calls run in process when built with the server; remote HTTP calls use the configured client transport.                                                                 |
| Wear OS / watchOS (experimental)                                  | Watch hosts do not make direct HTTP RPC calls yet; data is synced through the companion app.                                                                            |

## Compatibility and migrations

To change a field without breaking older payloads, see [Changing a JSON field](migrations.md). LKW v1 frames carry field names in their header table, so adding optional fields and renaming with `#[serde(rename = "...")]` follow the same compatibility rules as JSON.
