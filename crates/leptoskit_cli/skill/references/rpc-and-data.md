# RPC, Binary Wire (`LKW v1`), Data Fetching, Forms & Tables

## Typed RPC (`leptoskit_rpc`)

Define server endpoints once in `<name>_backend` using `#[rpc::query]` (read-only, cacheable) or `#[rpc::mutation]` (state-changing), or `#[server]` for web-focused handlers. `#[rpc::query]` and `#[rpc::mutation]` work seamlessly across browser CSR/SSR AND native Wasm guests over the same `/rpc/<name>` endpoints.

```rust
use leptoskit_rpc as rpc;

#[rpc::query]
pub async fn list_notes(cx: &rpc::QueryCx, folder: String) -> rpc::Result<Vec<PublicNote>> {
	// runs on server only; clients call by generated operation struct
}

#[rpc::mutation]
pub async fn create_note(cx: &rpc::MutationCx, title: String, body: String) -> rpc::Result<PublicNote> {
	// ...
}
```

- Annotate internal-only operations with `#[api(internal)]` (excluded from public spec/SDKs unless `--include-internal` is passed).
- Call `leptoskit_rpc::spec::export_if_requested()` at the top of `src/main.rs` so `lk rpc spec`, `lk rpc list`, `lk rpc check`, and `lk rpc generate` can extract the exact compiled contract.

## LKW v1 binary columnar wire (`leptoskit_wire`)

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

### Decision rule for agents

1. Keep JSON-only for small CRUD APIs or third-party webhook integrations where payload size is negligible.
2. Enable `transports = ["json", "wire"]` (with optional `default_transport = "wire"`) whenever returning lists, tables, feeds, telemetry, or binary `Vec<u8>` blobs—public curl/JSON callers keep working on the exact same routes.
3. Always pick plain `"wire"` (Smart Auto-LZ4). Only override to `"wire+raw"` behind a Brotli/zstd edge proxy or `"wire+deflate"` on ultra-slow links.
4. Keep stateless HTTP self-describing; reserve `leptoskit_wire::SchemaCache` (schema-ID mode) for stateful persistent connections (WebSockets/IPC).
5. Prefer zero-dep generated SDK codecs (`TypeScript`, `Python`, `Go`, `Dart`, `Rust`) over the universal WASM codec.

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

## Exporting specs & generating multi-language SDKs

```bash
lk rpc list                                         # list all published RPC operations
lk rpc spec --out api.json                          # export contract JSON (--format openapi|openapi-yaml)
lk rpc check --against api.json                     # fail CI on breaking wire/schema changes
lk rpc generate --target typescript,python,go,rust,dart,cli,openapi
```

## Cached async queries (`leptoskit_query`)

TanStack Query-style client caching, request deduplication, background refetch, optimistic updates, and retry backoff (with real cancellable guest timers via `leptoskit.timer` on native hosts). Provide `QueryClient::new().provide()` once near the root, define a typed `QueryScope`, and read it with `use_query`:

```rust
use std::time::Duration;
use leptoskit::prelude::*;
use leptoskit::query::{QueryScope, tag, use_query};

fn notes_scope() -> QueryScope<String, Vec<PublicNote>, ApiError> {
	QueryScope::new(|folder| async move { fetch_notes(folder).await })
		.with_stale_time(Duration::from_secs(30))
		.with_tags_for(|folder| vec![tag!["notes", folder]])
}

#[component]
pub fn NotesList(folder: RwSignal<String>) -> Element {
	let notes = use_query(notes_scope(), move || folder.get());
	View().child(Text(move || match notes.data() {
		Some(list) => format!("{} notes", list.len()),
		None => "Loading…".into(),
	}))
}
```

- Invalidate cached entries after mutations via `client.invalidate_tag(tag!["notes", folder])` or `client.set_query_data(&notes_scope(), key, data)`.
- Inspect live query cache state and staleness from DevTools or `lk mcp` (`query_cache`).

## Typed forms, tables & virtualized lists

- **`leptoskit_form`:** Define form state with sync validation, blur/submit lifecycle tracking, and ARIA `Field` wiring bound directly to `TextInput`, `Select`, `Checkbox`, and `Form`.
- **`leptoskit_table`:** Headless typed columns, multi-column sorting, text/facet filtering, row selection, pagination, and accessible `DataTable`.
- **`leptoskit_virtual`:** Virtualize lists with thousands of items (`Virtualizer`, `VirtualList`, `MemoVirtualList`) inside a `ScrollView` so only visible rows + overscan mount into DOM or native widgets. Supports fixed and measured heights plus programmatic `scroll_offset`.
