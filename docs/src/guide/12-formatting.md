# Formatting

Because leptoskit screens are plain Rust builder calls, standard `rustfmt` formats every screen and component without a separate markup parser. `leptoskit format` wraps `rustfmt` with parallel execution and content-addressed caching across your workspace.

```bash
leptoskit format                  # every Rust file under the current directory
leptoskit format src/app.rs       # one file, or any list of files and directories
leptoskit format --check          # write nothing; print a diff and fail if anything would change
leptoskit format --stdin --stdin-filepath src/app.rs < src/app.rs   # for editors
```

`lk format` is the same command. Directories are walked with `.gitignore` respected, and `--exclude '**/fixtures/**'` skips more. `--check` fails when any file would change, so it fits in CI as it is.

## The style

```rust,ignore
#[derive(Props)]
pub struct TodoListProps {
	pub todos: ReadSignal<Vec<Todo>>,
}

#[component]
pub fn TodoList(props: TodoListProps) -> Element {
	let draft = RwSignal::new(String::new());
	View()
		.class("flex-col gap-3 p-4")
		.child(Heading(1, "Todos"))
		.child(
			TextInput()
				.placeholder("What needs to be done?")
				.value(draft.get())
				.on_change(move |value: &str| draft.set(value.to_owned())),
		)
		.children(
			props
				.todos
				.get()
				.into_iter()
				.map(|todo| Text(todo.title))
				.collect::<Fragment>(),
		)
}
```

Formatting is idempotent: a formatted file formats to itself, and respects `#[rustfmt::skip]` and your project's `rustfmt.toml`.

## Configuration

Width, indentation, and edition come from `rustfmt.toml` (or `.rustfmt.toml`), found the way `rustfmt` finds it. The `[format]` table of `leptoskit.toml` configures which toolchain's `rustfmt` runs, and every key is optional:

```toml
[format]
# The rustup toolchain whose rustfmt runs: "stable" by default, or any
# installed toolchain name.
rustfmt_toolchain = "stable"
```

`--stable` or `--toolchain <name>` overrides `rustfmt_toolchain` for one run, and the `LEPTOSKIT_RUSTFMT` environment variable names a `rustfmt` binary to use instead of any toolchain's.

## Editors

Point rust-analyzer's formatter at the command, in VS Code's `settings.json`:

```json
{
	"rust-analyzer.rustfmt.overrideCommand": ["leptoskit", "format", "--stdin"]
}
```

or in Helix's `languages.toml`:

```toml
[[language]]
name = "rust"
auto-format = true
formatter = { command = "leptoskit", args = ["format", "--stdin"] }
```

With `--stdin`, configuration is found from `--stdin-filepath` when given, and from the working directory otherwise.

## How it is fast

- **Direct binary lookup.** `leptoskit format` resolves the toolchain's `rustfmt` binary directly instead of going through the `rustup` proxy on every file.
- **Parallel and cached.** Whole-workspace runs format files in parallel and record each file they leave formatted by a hash of its contents, its settings, the `rustfmt.toml` contents, and the `rustfmt` binary. The next run skips unchanged files without spawning `rustfmt`.
