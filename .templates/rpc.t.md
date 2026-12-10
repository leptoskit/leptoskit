# Shared LKW v1 binary RPC wire blocks

Edit these blocks, then run `mdt update` (`devenv shell docs:update`).

<!-- {@rpcWireQuickConfig} -->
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

<!-- {@rpcWireClientOptions} -->
Generated multi-language SDKs (`lk rpc generate`) decode `LKW v1` with zero external runtime dependencies:

| Client | Binary wire option |
| --- | --- |
| **First-party Rust app** | `client::configure(ClientConfig::new().origin("https://api.example.com").wire())` |
| **TypeScript** | `new Client({ serverUrl: "https://api.example.com", transport: "wire" })` |
| **Python** | `Client("https://api.example.com", transport="wire")` |
| **Go** | `&api.Client{ServerURL: "https://api.example.com", Transport: api.TransportWire}` |
| **Dart / Flutter** | `Client(serverUrl: 'https://api.example.com', transport: WireTransport.wire)` |
| **Rust SDK** | `Client::with_server_url("https://api.example.com").with_wire()` |
| **Generated CLI** | `my-cli --transport wire …` (or `LEPTOSKIT_RPC_TRANSPORT=wire`) |
<!-- {/rpcWireClientOptions} -->
