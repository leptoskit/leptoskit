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
