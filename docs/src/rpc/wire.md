# RPC wire

JSON is easy to inspect with `curl` and call from any third-party tool, but sending tables, feeds, telemetry, or binary blobs as JSON repeats every field name on every row and expands bytes into text or number arrays.

leptoskit lets every RPC endpoint speak **JSON** (`application/json`) and **LKW v1 binary columnar wire** (`application/vnd.leptoskit.wire.v1`) simultaneously on the same routes, with no changes to your Rust handlers or data types.

## Enabling binary wire

<!-- {=rpcWireQuickConfig} -->

```toml
[rpc]
transports = ["json", "wire"]
default_transport = "wire"
```

- `transports = ["json", "wire"]` enables both JSON (`application/json`) and **LKW v1 binary columnar wire** (`application/vnd.leptoskit.wire.v1`) on the same `POST /rpc/<op>` routes, negotiated per request via `Content-Type` and `Accept`.
- `default_transport = "wire"` makes first-party Rust apps and newly generated SDKs prefer LKW v1 automatically (default is `"json"`).
- **Smart Auto-LZ4:** frames smaller than **384 bytes** skip compression so small single-row RPCs pay zero framing overhead; larger frames compress with LZ4 when it wins, shrinking typical structured tables **50x–600x** compared to JSON.
- Optional overrides: `"wire+raw"` (`; compress=none`, e.g. behind a Brotli/zstd proxy) and `"wire+deflate"` (`; compress=deflate`, maximum compression over slow links).

<!-- {/rpcWireQuickConfig} -->

When both transports are enabled, the server negotiates the format per request on `POST /rpc/<op>` from the `Content-Type` and `Accept` headers:

- `curl`, webhooks, and JSON clients send `application/json` and receive `application/json`.
- First-party apps and generated SDKs send `application/vnd.leptoskit.wire.v1` and receive compact columnar binary frames.
- When `transports = ["json"]` (the default), requests with another content type receive `415 Unsupported Media Type` and unacceptable `Accept` headers receive `406 Not Acceptable`.
- When building a server manually in Rust, call `Server::new(db).with_wire()` (or `.transports(TransportSet::BOTH)`) to enable both transports.

## Protocol summary

- **Content-Type:** `application/json` (enabled by default) and `application/vnd.leptoskit.wire.v1` (when `"wire"` is in `[rpc].transports`).
- **HTTP entrypoint:** `POST /rpc/<op>` — `[rpc].path` moves the prefix; the app's entrypoint, first-party client, and every generated SDK follow it.
- **Live socket:** `GET /live` — `[rpc].live_path` moves it, or it follows `{path}/live` once `path` moves.
- **Arguments:** one object (the generated struct for the function) serialized through serde. Field attributes `#[serde(...)]` and `#[schemars(...)]` on function parameters land on that struct.
- **Results:** the `T` in `rpc::Result<T>`, encoded with serde. Annotate that type with `Serialize` and `Deserialize`; it does not need a second codec.

A query or mutation can take its context as the first argument, or omit it and read the same value from the task:

```rust
#[rpc::query]
pub async fn notes(starting: Option<String>) -> rpc::Result<Vec<String>> {
	let cx = rpc::cx()?;
	let notes = Note::query().all(cx.db()).await?;
	Ok(notes.into_iter().map(|note| note.title).collect())
}
```

`rpc::cx()` returns the query context; `rpc::mutation_cx()` returns the mutation context. Passing `cx: &rpc::QueryCx` explicitly also works, and nested `rpc::call` uses that reference.

## How LKW v1 works

LKW v1 is a self-describing, Rust-native binary format that encodes full Rust data types — structs, tuples, fixed arrays, byte buffers, and rich `enum` variants — without a separate `.proto` schema file:

- **Small payloads** (single structs and short lists) write compact row records with bit-packed boolean and `Option` masks and varint integers.
- **Tables and lists** (4 or more structs) automatically transpose into columns and pick the smallest leaf codec per column (`CONST`, `RLE`, `BITPACK` + Frame-of-Reference, `DELTA`, `DELTA_BITPACK`, `DICT`, `PREFIX`, `XOR_BYTE`, or bit-exact `SCALED_INT`).
- **Smart Auto-LZ4 (`"wire"`):** frames smaller than 384 bytes skip compression entirely; larger frames try LZ4 and fall back to uncompressed if the data is already incompressible (such as encrypted bytes or JPEG/PNG images).

| Mode             | `Accept` / `Content-Type` parameter | When to use it                                                              |
| ---------------- | ----------------------------------- | --------------------------------------------------------------------------- |
| `"wire"`         | _(default, Auto-LZ4)_               | Default for nearly every app: tiny RPCs skip LZ4, tables compress 50x–600x. |
| `"wire+raw"`     | `; compress=none`                   | Behind an edge proxy that already applies Brotli or zstd on a fast LAN.     |
| `"wire+deflate"` | `; compress=deflate`                | Bandwidth-constrained links where maximum compression outweighs extra CPU.  |

## Selecting binary wire in clients

<!-- {=rpcWireClientOptions} -->

Generated multi-language SDKs (`lk rpc generate`) decode `LKW v1` with zero external runtime dependencies:

| Client                   | Binary wire option                                                                |
| ------------------------ | --------------------------------------------------------------------------------- |
| **First-party Rust app** | `client::configure(ClientConfig::new().origin("https://api.example.com").wire())` |
| **TypeScript**           | `new Client({ serverUrl: "https://api.example.com", transport: "wire" })`         |
| **Python**               | `Client("https://api.example.com", transport="wire")`                             |
| **Go**                   | `&api.Client{ServerURL: "https://api.example.com", Transport: api.TransportWire}` |
| **Dart / Flutter**       | `Client(serverUrl: 'https://api.example.com', transport: WireTransport.wire)`     |
| **Rust SDK**             | `Client::with_server_url("https://api.example.com").with_wire()`                  |
| **Generated CLI**        | `my-cli --transport wire …` (or `LEPTOSKIT_RPC_TRANSPORT=wire`)                   |

<!-- {/rpcWireClientOptions} -->

See [Sharing the RPC](../guide/sharing-the-rpc/wire.md#binary-wire-in-generated-clients) for full SDK examples. Override `[rpc].transports` and `[rpc].default_transport` for a single generation run with `lk rpc generate --transport json,wire --default-transport wire`.

## What each platform does

| Platform                                                          | What happens with binary wire enabled                                                                                                                                       |
| ----------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Web                                                               | First-party Rust web builds and generated TypeScript clients send `POST /rpc/<op>` with `application/vnd.leptoskit.wire.v1` and decode binary responses directly in memory. |
| iOS, Android, macOS, Windows, Linux, and HarmonyOS (experimental) | Native app guests encode and decode LKW v1 binary frames inside the guest and send raw bytes through the HTTP plugin.                                                       |
| The terminal                                                      | Calls run in process when built with the server; remote HTTP calls use the configured client transport.                                                                     |
| Wear OS / watchOS (experimental)                                  | Watch hosts sync data through the companion app rather than direct HTTP RPC calls.                                                                                          |

## Evolving payload fields safely

Because both JSON and LKW v1 frames carry field names (LKW v1 stores them once in its header `SchemaTable`), evolving an existing app's payload types follows standard serde rules:

- **Adding an optional field:** annotate with `#[serde(default)]` so existing clients omitting the field still deserialize cleanly.
- **Renaming a field without breaking clients:** keep the wire key with `#[serde(rename = "old_name")]` or accept both names during rollout with `#[serde(alias = "old_name")]`.
- **Adding enum variants:** keep wire names explicit with `#[serde(rename_all = "...")]` and avoid reordering positional tuple variants.
