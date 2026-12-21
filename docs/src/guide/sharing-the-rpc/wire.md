# How the wire protocol is spoken

The generated clients reproduce the server's codecs per function:

- `#[server]` (default) sends `POST` with a form-urlencoded body, nested values in brackets and arrays by index, exactly as `serde_qs` writes them;
- `#[server(input = GetUrl)]` sends `GET` with the same encoding in the query string, and `DeleteUrl` sends `DELETE` the same way;
- `PatchUrl` and `PutUrl` send `PATCH` and `PUT` with the form-urlencoded body, and `PatchJson` and `PutJson` with a JSON body;
- `#[server(input = Json)]` sends `POST` with a JSON body, absent optional arguments omitted so the server's `#[server(default)]` applies;
- queries and mutations send `POST /rpc/<name>` (also mounted on `/api/<name>` for JSON) with either a JSON body or, when binary wire is enabled, an LKW v1 columnar binary body (`application/vnd.leptoskit.wire.v1`), and a mutation may carry an `Idempotency-Key` header. The spec marks them with `kind`, and the OpenAPI document with `x-leptoskit-kind`;
- responses match the negotiated transport (`application/json` or `application/vnd.leptoskit.wire.v1`); errors are the `text/plain` `Kind|message` body above;
- the live side speaks the app's own socket protocol, `leptoskit.live.v1.json`, at the spec's live path (`/live` unless the server nests it elsewhere), and the AsyncAPI document describes its subscriptions, mutations, and channels.

Because the schemas come from `schemars`, `serde` attributes — `rename_all`, `tag`, `default`, `skip` — are already reflected in the generated types; the clients do not guess.

## Keep older apps working during an HTTP upgrade

When a server adds a second request generation, installed apps may still send v1. On the Rust server, keep both generations available and warn v1 callers while they update.

```rust
use leptoskit_rpc::ProtocolSupport;
use leptoskit_rpc::server::Server;

let support = ProtocolSupport::new(1, 2)?.deprecate_through(1)?;
let rpc = Server::new(db).protocol_support(support);
let routes = rpc.router::<()>();
```

The default window is 1 through 1. A missing `Leptoskit-Protocol` request header always means v1. Both the default Rust client and older clients omit it, so existing browser requests add no CORS preflight requirement. An older server can still answer the default client without sending any protocol headers.

1. Deploy support for both generations on every server first. A window declares which contracts your handlers implement. It doesn't translate arguments. Responses on the operation routes include `Leptoskit-Protocol-Minimum` and `Leptoskit-Protocol-Current`, even on errors. During the grace period above, a v1 call also gets `Leptoskit-Protocol-Deprecated: true` and its usual result.
2. Once every server understands v2, pass your existing config to `leptoskit_rpc::client::configure_http_protocol(config, 2)?`. This selects v2 for new HTTP calls to the app and its services. Calling `client::configure(config)` again selects headerless v1. Existing service callers keep the generation they were created with. Older servers may ignore the header. For cross-origin browser requests, allow `Leptoskit-Protocol` and expose the response headers if browser code reads them.
3. Keep update and recovery endpoints reachable. For custom Axum routes, use `support.apply(operation_routes).merge(recovery_routes)`. Handlers on the protected routes can extract `axum::Extension<leptoskit_rpc::protocol::RequestProtocol>` to read the accepted generation.
4. Only after callers have had time to migrate, explicitly set `ProtocolSupport::new(2, 2)?` to retire v1. This also retires headerless calls. App releases, native host and Wasm guest versions, LKW framing and live connections never advance the minimum.

Send one positive decimal generation without signs or leading zeros. Malformed or repeated headers get HTTP 400. Unsupported generations get HTTP 409 with the refusal code `unsupported_protocol`. Both failures happen before dispatch. A protocol error never triggers a downgrade or replay. Later generations make one HTTP attempt even on a lost response or a 401. Headerless v1 retains its existing credential renewal and keyed network retries.

## Binary wire in generated clients

Every generated client — TypeScript, Python (`Client` and `AsyncClient`), Go, Dart, and Rust — includes a built-in LKW v1 binary codec with zero extra runtime dependencies for the non-Rust targets. Once `[rpc] transports = ["json", "wire"]` is enabled on the server, callers can opt into binary wire per client while JSON callers keep working on the same routes:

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

Setting `default_transport = "wire"` in `leptoskit.toml` — or passing `--transport json,wire --default-transport wire` to `leptoskit rpc generate` — makes `"wire"` the default transport for newly generated clients, so callers do not need to pass the option explicitly. See [RPC wire](../../rpc/wire.md) for compression modes and platform behavior.
