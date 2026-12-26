# Generating clients

`leptoskit rpc generate` writes a typed client for the published functions: TypeScript, Python, Go, Rust, Dart, a command line, or OpenAPI.

```bash
leptoskit rpc generate                     # configured targets, or all
leptoskit rpc generate --target rust --build   # ...and cargo-check the crates
leptoskit rpc generate --target typescript --out web/api --package @acme/todos
leptoskit rpc generate --from spec.json --target cli
```

| Target       | Writes                                                                                                                                                                                                              |
| ------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `typescript` | A dependency-free `index.ts` over `fetch` and `live.ts` over the global `WebSocket`, plus `package.json` and `tsconfig.json`. Errors classify into `FnError`.                                                       |
| `python`     | A package with `TypedDict` models, a standard-library `Client`, an `httpx`-backed `AsyncClient` (the `async` extra), and `live.py` over `websockets` (the `live` extra).                                            |
| `go`         | A package over `net/http` with struct models, `json` tags, and string-enum types, and `live.go` over `github.com/gorilla/websocket`.                                                                                |
| `rust`       | A `reqwest` crate with serde models reproducing the wire shapes — string enums, tagged enums, `Option` — depending on neither `leptoskit` nor `leptoskit_rpc`; its default `live` feature adds `tokio-tungstenite`. |
| `dart`       | A package over `package:http` with model classes and `fromJson`/`toJson`, and `lib/src/live.dart` over `package:web_socket_channel`.                                                                                |
| `cli`        | A clap command line, one kebab-case command per function, typed flags or a JSON object from a file or stdin; `--watch` on queries, and a `join` command per channel.                                                |
| `openapi`    | `openapi.json` and `openapi.yaml`.                                                                                                                                                                                  |

Functions whose encodings a client cannot speak (CBOR and friends) are skipped with the reason recorded in that client's README rather than failing the run.

## Ship your own command line

Give people one program they can use to search notes from Linux, macOS or Windows. The program gets its commands, help and permissions from your app's RPCs. For example, add this query to the server of a [notes app with RPC enabled](../13-sharing-the-rpc.md).

```rust
use leptoskit_rpc as rpc;

/// Find notes by title.
#[rpc::api(agent, group = "notes", verb = "find", scope = "notes:read")]
#[rpc::query]
pub async fn find_notes(title: String) -> rpc::Result<Vec<String>> {
    let notes = ["Release notes", "Meeting notes"];
    Ok(notes.into_iter().filter(|n| n.contains(&title)).map(String::from).collect())
}
```

The example searches two sample titles. When querying your database, keep your usual checks on which notes the caller can read. Configure the server to [verify the caller's scopes](../43-mcp.md#share-an-rpc-operation-with-app-commands-and-mcp). Enable the `ssr` feature of `leptoskit_rpc` in the server build and call `leptoskit_rpc::spec::export_if_requested();` at the start of `main`, before binding a port.

Run `lk cli enable` from the app directory. For an app named `notes` at version `1.2.3`, edit the new section in `leptoskit.toml`, replacing the example origin with your server's.

```toml
[cli]
enabled = true
name = "notebook"
server_url = "https://notes.example"
```

Omit `name` to use `app.name`. The name is also the Cargo package and executable name, including any underscores. Omit `operations` or set it to `[]` to include every eligible annotated command. To ship a subset, add `operations = ["find_notes"]` under `[cli]`. Use exact RPC names, even for grouped commands.

A list can only narrow the selection. Unknown names, unannotated functions, `cli = false`, internal functions and matches for `[rpc].exclude` are rejected when listed. Even `rpc.include_internal = true` cannot expose an internal function. Channels and unused schemas stay out. Ambiguous commands, missing scopes, unsupported routes and lossy mappings of selected schemas stop the build. The general-purpose `lk rpc generate --target cli` still generates flat RPC commands.

### Build and explore offline

Run these commands in Bash with Rust installed. On Windows use Git Bash or run the printed `.exe` path directly.

```bash
lk cli generate
triple=$(rustc -vV | sed -n 's/^host: //p' | tr -d '\r')
export PATH="$PWD/.leptoskit/cli/bin/$triple:$PATH"
notebook notes --help
notebook notes find --help
notebook discover
notebook describe notes find
notebook snapshot --view index
notebook notes find --snapshot
```

Generation builds the server, reads its exported spec and compiles an optimized native program. The project and builds under `.leptoskit/cli` are ignored by Git. Help, discovery and snapshots work without credentials or a running server. Check `describe` for the `title` argument and the `notes:read` scope.

To share just the selected RPCs and schemas with another builder, run `lk cli spec --out cli-spec.json` with a fresh output path. Both `generate` and `publish` accept `--from cli-spec.json` or a trusted spec URL to skip server export. The build uses the first available origin in this order — `--server-url`, `cli.server_url`, the first configured RPC server, then the first server in the spec. Use HTTPS or loopback HTTP. Without a default, pass `--server-url` to the generated program when signing in and calling the server.

### Sign in and search

Set up [device sign-in](../25-sign-in-with-your-app.md#sign-in-from-a-cli-or-a-tv) on your server and allow the `notes:read` scope. With open dynamic registration, run `notebook login`. Otherwise, register a public client once with `lk auth idp client add notebook --public --grant device --scopes notes:read` and run `notebook login --client-id "$CLIENT_ID"` with the returned ID. Open the printed URL, enter the code and approve access.

```bash
notebook status
notebook permissions
notebook notes find --title Release
echo '{"title":"Meeting"}' | notebook --non-interactive --json notes find --input-json -
```

The first query returns `Release notes`. The second writes a JSON result containing `Meeting notes`. For automation, supply a scoped access token through `NOTEBOOK_TOKEN`. The token is bound to the generated origin by default. Run `notebook logout` to revoke and remove a saved sign-in.

### Add commands of your own

Some commands have nothing to ask your server. Counting the words in a draft should work on a plane, without an account. Write commands like that yourself, and `lk cli generate` builds them into the same program as the generated ones.

Create a library crate beside your app, such as `commands`, with `clap` as a dependency.

```toml
[package]
name = "notes-commands"
version = "0.1.0"
edition = "2024"

[dependencies]
clap = { version = "4", features = ["derive"] }
```

Export an enum called `Commands` from its `src/lib.rs`, with a `run` method.

```rust
use std::path::PathBuf;

/// Commands that work on files on this computer.
#[derive(Debug, clap::Subcommand)]
pub enum Commands {
    /// Count the words in a file.
    Words {
        /// The file to read.
        file: PathBuf,
    },
}

impl Commands {
    pub fn run(self) -> Result<String, std::io::Error> {
        match self {
            Self::Words { file } => {
                let text = std::fs::read_to_string(file)?;
                Ok(text.split_whitespace().count().to_string())
            }
        }
    }
}
```

Then name the crate's directory in `leptoskit.toml`, relative to that file, and build again.

```toml
[cli]
enabled = true
commands = "commands"
```

```bash
lk cli generate
notebook words draft.md
notebook --help
```

`run` returns the text to print, and `--json` wraps it like any other result. A command that prints as it goes can return an empty string. An error can be any type that implements `Display`. It goes to standard error, and the program exits with code 1.

Your commands run before sign-in and never contact the server, so they don't receive the signed-in client. They appear in `--help`, shell completions and `snapshot`. `discover` and `describe` still list only the operations on your server.

A command can't share a name with a generated group or command, or with a built-in one such as `login`. The same goes for flags every command accepts, such as `--json` and `--server-url`. `lk cli generate` stops and names the clash when it builds for the computer it runs on. When you build a release on several machines, use the same commit on each, because the check for stale builds covers the generated code and not your crate.

### Track command changes with MonoChange

With the freshly built binary on your path, add the `cli` entry to your app package in `monochange.toml`. This example assumes the `notes` Cargo package is at the repository root.

```toml
[package.notes]
path = "."
type = "cargo"
cli = { name = "notebook", snapshot = "notebook snapshot" }
```

```bash
monochange snapshot --list
monochange snapshot --package notes --save
```

Commit the full snapshot in `.monochange/cli-snapshots/notebook.json` as the baseline. The index view lists paths only. After changing the RPCs, rebuild `notebook` and run `monochange change classify --base origin/main --head HEAD` to review command and flag changes before refreshing the baseline. Replace `origin/main` with the branch your pull request targets.

For pull request reports, run MonoChange's [change-classification action](https://github.com/monochange/actions/tree/main/change-classification) with full Git history, the pull request's base branch and the rebuilt `notebook` on your path. Read-only workflows show the report in the job summary. Grant permission to post comments only to trusted workflows.

### Choose targets and publish a version

By default `lk cli publish` regenerates the client and builds for the host. Set `cli.target` to change the build default, or `cli.publish.targets` to release several triples together. Pass `--target` to override these settings. Repeat it on `publish` to select multiple targets. Each build needs a matching Rust toolchain and linker.

`lk cli publish --dry-run` packages every selected build and checks a signature with a temporary key. It leaves the builds on disk and skips distribution. For a real release, keep a dedicated random 32-byte Ed25519 seed in your secret store and supply it as 64 hex characters in `LEPTOSKIT_CLI_SIGNING_KEY`. Keep the same key for later versions. Supply it only to the publishing step. Run builds and sign releases only from trusted projects.

```bash
lk cli publish
```

The default local destination for this example is `.leptoskit/cli/releases/notebook-v1.2.3/`. Each target gets a tar.gz archive containing one program and a separate SHA-256 checksum. The signed `manifest.json` identifies the app, version, and each archive's target, filename, size, and hash. Distribute the printed public key through a trusted channel. Verify the signature against that key and check the archive hash before installation. Use a new app version for a new release.

To [host downloads with your app](cli-downloads.md), pin the public key and set `provider = "cloud"` in `[cli.publish]`. Run `lk deploy` to serve the verified release. Each destination includes an `index.html` download page with links relative to the release files.

To publish to GitHub Releases, authenticate `gh` and set the repository that contains the current commit.

```toml
[cli.publish]
provider = "github"
repository = "example/notes"
```

The release stays a draft until every file is attached. If uploading fails, inspect the draft before retrying. For S3-compatible storage use the following settings instead.

```toml
[cli.publish]
provider = "s3"

[cli.publish.s3]
endpoint = "https://s3.us-west-2.amazonaws.com"
bucket = "notes-downloads"
region = "us-west-2"
prefix = "cli"
```

Provide `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, and optionally `AWS_SESSION_TOKEN`. Use a bucket that supports conditional writes. The manifest goes up last, so readers can ignore partial uploads. A retry can reuse identical files.

Run `lk cli enable --workflow` to install a manually triggered GitHub Actions workflow. It exports the selected app CLI spec once and builds on x64 and ARM64 runners for Linux, macOS, and Windows. Each runner verifies its host triple and runs help, snapshots and discovery. The final job uses `--artifacts builds` to package those six trusted builds together, checking the generated source digest, executable digest, architecture and file format. Only use this option with artifacts from trusted builders. The workflow defaults to a dry run. Configure the `cli-release` environment with your signing key and any provider credentials before selecting publish.

### Download and verify a release

To install `notebook` on x64 Linux, get the publisher's Ed25519 public key through a trusted channel and set `APP_CLI_PUBLIC_KEY` to its 64 lowercase hex digits. Never take the key from the download itself. Replace `example/notes` with your repository and run this block in Bash with `gh`, `jq`, `xxd`, OpenSSL 3, `sha256sum` and GNU tar installed.

```bash
(
  set -euo pipefail
  [[ $APP_CLI_PUBLIC_KEY =~ ^[0-9a-f]{64}$ ]]
  target=x86_64-unknown-linux-gnu
  archive="notebook-v1.2.3-$target.tar.gz"
  mkdir -m 700 notebook-v1.2.3
  cd ./notebook-v1.2.3
  gh release download notebook-v1.2.3 --repo example/notes \
    --pattern manifest.json --pattern "$archive"

  printf '302a300506032b6570032100%s' "$APP_CLI_PUBLIC_KEY" | xxd -r -p > key.der
  printf 'leptoskit-cli-release-v1\0' > message
  jq -cj -es --arg key "$APP_CLI_PUBLIC_KEY" '
    select(length == 1) | .[0] | select(.public_key == $key) | .manifest
    | select(.schema_version == 1 and .app == "notes" and
             .name == "notebook" and .version == "1.2.3")' manifest.json >> message
  jq -er '.signature | select(test("^[0-9a-f]{128}$"))' manifest.json | xxd -r -p > signature
  openssl pkeyutl -verify -rawin -pubin -keyform DER -inkey key.der -in message -sigfile signature

  digest=$(sha256sum "$archive")
  jq -e --arg target "$target" --arg file "$archive" \
    --argjson size "$(stat -c %s "$archive")" --arg hash "${digest%% *}" '
    .manifest.artifacts | map(select(.target == $target)) ==
      [{target: $target, file: $file, executable: "notebook", size: $size, sha256: $hash}]
  ' manifest.json > /dev/null
  tar -xOzf "$archive" -- notebook > notebook
  test -s notebook
  chmod 755 notebook
)
```

The block stops if the destination already exists or any check fails. After it succeeds, run `./notebook-v1.2.3/notebook --help`. For ARM64 Linux, change `target` to `aarch64-unknown-linux-gnu`. To verify a local release, replace the `gh` command with a copy of `manifest.json` and the matching archive into the new directory.

The signature covers `leptoskit-cli-release-v1`, a zero byte and the compact manifest. Keep the publisher's field order and use `jq -cj` to avoid adding a trailing newline.

## Schema fidelity and `--strict`

Every schema becomes a type in each client, but some JSON Schemas describe more than a target's type system can carry. By default the generators still produce a client and use the target's broad type where they must:

| Schema                                | TypeScript | Python    | Go                 | Rust / CLI          | Dart            |
| ------------------------------------- | ---------- | --------- | ------------------ | ------------------- | --------------- |
| `true`, `{}`, an untyped map or array | `unknown`  | `Any`     | `any`              | `serde_json::Value` | `dynamic`       |
| A union that is not a serde enum      | a union    | a `Union` | `any`              | `serde_json::Value` | `dynamic`       |
| A tagged serde enum                   | a union    | a `Union` | `any`              | a Rust enum         | `dynamic`       |
| A fixed-length tuple (`prefixItems`)  | a tuple    | a `tuple` | `[]any`            | a Rust tuple        | `List<dynamic>` |
| A `$ref` to a schema the spec lacks   | `unknown`  | `Any`     | `any`              | `serde_json::Value` | `dynamic`       |
| `type: ["string", "integer"]`         | `unknown`  | `Any`     | `any`              | `serde_json::Value` | `dynamic`       |
| `allOf` with more than one member     | `unknown`  | `Any`     | `any`              | `serde_json::Value` | `dynamic`       |
| `int64` / `uint64`                    | `number`   | `int`     | `int64` / `uint64` | `i64` / `u64`       | `int`           |

Free-form JSON is intentional, so it does not produce a warning. Other mappings can lose structure for particular targets. TypeScript's `number` cannot represent every 64-bit integer exactly. Dart's `int` uses signed 64-bit values on the VM and has JavaScript number limits when compiled for the web; see [Dart's integer representation](https://api.dart.dev/dart-core/int-class.html). Strict generation diagnoses both targets unless the schema declares a range within JavaScript's safe integers.

An `Option` argument may be omitted, because the server reads a missing key as `None`, so the spec marks it optional. Generated clients follow the spec’s `required` flag rather than inferring it from nullability. A spec from another server that lists a nullable argument as required produces a required argument, which needs an explicit value or null.

Dart keeps requiredness and nullability separate: a required nullable field or argument is still required, and its `null` is written to JSON. An optional nullable value uses the three-state `Presence` wrapper, so omitting it, sending `null`, and sending a value stay distinct. Go and Rust still omit optional nullable fields, so those fields cannot send explicit null separately from absence. Objects that combine named fields with explicit `additionalProperties` produce a warning because the generated model has no field or index signature for the extra keys.

`leptoskit rpc generate` prints a warning for each such mapping, with the schema path that caused it:

```text
warning: typescript: components.Account.properties.id: `uint64` is rendered as `number`, which cannot represent integers beyond 2^53-1 exactly
```

The warning names the generated fallback, not a validation rule the client enforces. Pass `--strict` to fail instead, before any file is written:

```bash
leptoskit rpc generate --target typescript --strict
```

Strict runs the same diagnostics for every requested target first. If a diagnostic is found, no client files are written; fix the schema or generate that target without `--strict`. These checks cover known representation losses, not full JSON Schema validation or proof that every value round-trips. The OpenAPI target preserves schema nodes and does not run typed-client diagnostics.

## Optional values in Go

When an endpoint has a default, omitting its argument and sending a zero value can mean different things. Generated Go clients use pointers for optional arguments and fields: `nil` omits the value, while `&enabled` sends `false` when `enabled` is false. The same applies to zero numbers and empty strings. This works in Go clients on any platform, for HTTP and live calls. HTTP and live calls preserve empty collections. Query and form requests encode an empty collection as `key=`, and an explicit null as a bare `key`, matching the server codec. A typed list or map reads `key=` as empty, but a free-form JSON value (`serde_json::Value`) reads it as an empty string, so send free-form values that may be empty collections with JSON encoding. Strict generation reports this encoding limitation for free-form parameters, including nested values and referenced schemas.

Optional nullable fields can still collapse JSON null into absence; `--strict` reports this limitation for fields, and for arguments whose schema declares a default. A plain `Option` argument loses nothing, because the server reads an omitted one as `None`. An `Option` argument with a server default function, `#[server(default = "...")]`, is the exception: Go and Rust clients cannot send an explicit null for it. Exported schemas record `x-leptoskit-server-default: true` for those arguments without running the default function, so `--strict` reports the limitation. A `#[serde(default = "...")]` on an optional nullable model field is also covered by strict field diagnostics.

## Optional values in Python

Omitting an optional argument lets the server apply its default. Passing `None` sends an explicit null. To forward an optional argument without sending it, import `UNSET` from the generated package and pass that value. This works for synchronous, asynchronous and live calls:

```python
from my_api import Client, UNSET

api = Client()
api.update_note(note=None)  # clear the nullable note
api.update_note(note=UNSET)  # leave the argument absent
```

After regenerating, replace `None` with `UNSET` wherever you previously used `None` to mean omission. Dictionary model fields retain their usual distinction: a missing key is absent, and a key with `None` is null.

## Optional and nullable values in Dart

A Dart nullable type has two states, so it cannot tell an omitted optional field from an explicit `null`. Generated Dart clients therefore keep the two dimensions separate:

- A **required nullable** field or argument is `required` and its type is nullable. Its key is always written, including when its value is `null`.
- An **optional non-nullable** field or argument is a nullable Dart type. Omitting it leaves the key out; `false`, `0`, an empty string, an empty list, and an empty map are all written to JSON and live payloads. Query-string and form requests preserve empty collections too.
- An **optional nullable** field or argument is a `Presence<T?>` with three states: `const Presence<T?>.absent()` leaves the key out, `Presence<T?>.present(null)` writes `null`, and `Presence<T?>.present(value)` writes the value. Free-form JSON that admits `null` uses the same wrapper when it is optional.

```dart
final todo = Todo(
  id: 1,
  title: 'Milk',
  note: const Presence<String?>.present(null), // send "note": null
  // An optional non-nullable field is simply omitted.
);

// Reading a nullable optional field:
if (todo.note.isPresent) {
  show(todo.note.value); // may be null
}
```

A JSON Schema default is an annotation: a field listed as required still needs an explicit value. A null-only schema uses Dart's `Null` value type in fields, collections, and channels. Decoding a model rejects missing required properties, including required nullable properties.

Regenerating changes the Dart signatures of optional nullable fields and arguments from `T?` to `Presence<T?>`. Required nullable fields become required constructor arguments and required operation arguments. An `Option` argument of a server function is optional, so it also becomes `Presence<T?>`: a call that passed `limit: 5` now passes `limit: const Presence<int?>.present(5)`, or leaves `limit` out. JSON, live, query-string and form calls preserve all three states. A channel's optional presence argument also uses `null` for absence, so a presence schema that itself allows `null` is reported too.

## What regeneration overwrites

Every generated file is either **code** — the typed client, the commands, the OpenAPI document — or **scaffolding** — manifests (`package.json`, `pyproject.toml`, `go.mod`, `Cargo.toml`, `pubspec.yaml`), `tsconfig.json`, `.gitignore`, READMEs. Code has to track the RPC and is always rewritten. Generated Rust clients and CLIs now require `serde_qs` 1.1.3 to match the server URL codec. Update an existing generated package’s manifest when regenerating its code.

Scaffolding is yours once it exists, so `--scaffold` (or `scaffold` on a `[[rpc.targets]]` entry) decides how much of a package is generated:

| Mode     | Code   | Scaffolding                                                      |
| -------- | ------ | ---------------------------------------------------------------- |
| `create` | always | only where the file does not exist yet — the default             |
| `full`   | always | always, overwriting your edits (useful for CI or a fresh start)  |
| `files`  | always | never: you define the package and point it at the generated code |

`leptoskit rpc generate` reports what it kept, and how to rewrite it.

## The clients in use

TypeScript:

```ts
import { Client, FnError } from "@acme/todos";

const api = new Client({ serverUrl: "https://api.todos.example" });
try {
	const todos = await api.listTodos({ filter: "all", limit: 20 }); // Todo[]
} catch (error) {
	if (error instanceof FnError && error.retryable) {
		// a network or server failure: safe to try again
	}
}
```

Python:

```python
from todos_api import Client, FnError

api = Client("https://api.todos.example")
try:
    todos = api.list_todos(filter="all", limit=20)  # list[Todo]
except FnError as error:
    ...
```

## Calling an RPC from the terminal

On macOS, Linux or Windows, run a generated CLI with plain strings and JSON numbers, booleans, lists or objects. Scripts can keep using JSON-quoted strings.

```bash
todos-cli --server-url https://api.todos.example list-todos --filter all --limit 20
```

To explore the generated CLI before connecting to a server, run `todos-cli snapshot` or `todos-cli --snapshot`. Both print [the command tree as JSON](../01-installation.md#inspect-commands-offline) without signing in. Run `todos-cli list-todos --snapshot` to see just that command, including its required flags.

If an RPC already uses the command `snapshot`, it keeps that name. The discovery command moves to `snapshot2`, then `snapshot3` and so on until the name is free. Check `--help` for the chosen name. An RPC argument named `snapshot` still accepts `--snapshot '<json>'`.

When regenerating an older CLI with a manifest you maintain, add `monochange_snapshot = "0.1.4"` and `clap_complete = "4"` under `[dependencies]`. The default scaffolding preserves existing manifests.

Mutations take an optional idempotency key: `idempotencyKey` in TypeScript's options and Dart's named arguments, `idempotency_key=` in Python, a context from `WithIdempotencyKey` in Go, `Client::with_idempotency_key` in Rust, and `--idempotency-key` on the command line. Send the same key again when a call's answer was lost, and it still runs once.

## Generate app commands from Rust

To give operators a smaller set of commands, opt in the [RPC operations your app shares with agents](../43-mcp.md). For example, publish a query with `#[rpc::api(agent, group = "notes", verb = "find", scope = "notes:read")]`. Give it a documented `title` argument. Generate the standalone binary from your exported spec in Rust.

```rust
use leptoskit_rpc_codegen::{GenerateOptions, Scaffold, TargetLanguage};

let options = GenerateOptions::new(TargetLanguage::Cli, "notebook");
let cli = spec.generate_app_cli(&options)?;
cli.write_to(std::path::Path::new("clients/notebook"), Scaffold::Create)?;
```

The app binary includes only opted-in commands. The general-purpose `rpc generate --target cli` still uses the flat RPC names. Writes with a confirmation prompt stay out of the app CLI unless you also set `cli = true`. The server enforces approval even if a script calls the route directly.

After building the generated crate, explore it offline on your desktop. Help, discovery, snapshots and completions run before any sign-in or server connection.

```bash
notebook notes find --help
notebook discover
notebook describe notes find
notebook snapshot --view index
notebook notes find --snapshot
notebook completions bash > notebook.bash
```

`discover` lists command paths, stable RPC IDs, scopes, effects, examples and input and output schemas. `describe` accepts a path or RPC ID. App CLIs reserve `snapshot`, `discover`, `describe` and `completions` at the root. Generation fails if a command or group uses one of these names at the root. A nested command such as `notes snapshot` is allowed. The generated `SKILL.md` explains how an agent can use the binary.

For a script, set up a scoped sign-in first. Use the wire keys shown by `describe` in one JSON object. Choose argument flags, `--input-json @file` or `--input-json -` for stdin. Unknown top-level keys and mixed input sources fail before the call.

```bash
notebook notes find --title "Release notes"
notebook --json --non-interactive notes find --input-json @args.json
echo '{"title":"Release notes"}' | notebook --json notes find --input-json -
```

With `--json`, a successful call writes `{"ok":true,"result":...}` to stdout. A failure writes `{"ok":false,"error":{"code":"...","message":"..."}}` to stderr. Exit codes are 2 for input errors, 3 for sign-in, 4 for permission denied, 5 for RPC errors, 6 for network errors and 7 for a pending browser review. Both `--non-interactive` and `--json` prevent device login from starting. Watches and joins keep printing one JSON event per line.

### Review a write before it runs

To let someone check the exact note a script will delete, [enable browser approval on the server](../43-mcp.md) and publish the mutation with `#[rpc::api(agent, cli = true, group = "notes", verb = "delete", scope = "notes:write", destructive, confirm = "Delete this note?")]`. On macOS, Linux or Windows, start the request from a terminal signed in with an account-backed grant.

```bash
notebook notes delete --id 42 --idempotency-key delete-note-42
```

The command sends JSON even when the CLI defaults to binary transport. It exits with code 7 and prints a review link, the lifetime in seconds and an approval ID. The note is still there. Open the link in a browser signed in to the same account, check the client and arguments, then choose **Approve once**. Repeat the exact command with the ID the CLI printed.

```bash
notebook notes delete --id 42 --idempotency-key delete-note-42 --approval "$approval_id"
```

Keep the same credentials, arguments and idempotency key. The approval works once and expires five minutes after the first request. A rejected retry exits with code 4. Start a new review if needed.

For scripts, look for `approval.required` in the operation returned by `discover` or `describe`. With `--json`, exit 7 writes an `approval_required` error to stderr with `error.review_url`, `error.approval_id`, `error.expires_in` and `error.resume_flag`. Show the link to the account owner and wait for their decision. The CLI never opens the link or submits the review.
