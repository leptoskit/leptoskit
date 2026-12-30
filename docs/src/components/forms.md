# Form controls

Writing forms in a cross-platform toolkit should not force you to choose between real browser semantics and native controls. leptoskit exposes first-class builders for `<form>` containers and every standard HTML input control.

On the web (SSR and CSR), they render real `<form>`, `<select>`, `<optgroup>`, `<textarea>`, `<input>`, and `<button>` elements that work with password managers, browser constraint validation, keyboard navigation, and progressive enhancement. On macOS, iOS, Android, Linux, Windows, and the terminal, the same tree lowers to native controls; HarmonyOS (experimental) currently renders `TextInput`, `PasswordInput`, and `Button`, and Wear OS / watchOS (experimental) use compact watch surfaces instead of full desktop forms.

## Live interactive studio

Type a project name, pick a region from the grouped dropdown, adjust seats, toggle the tri-state repository checkboxes, and press **Save project** to submit the form live in WebAssembly.

<Gallery>
	<Play app="gallery" start="?screen=forms" title="Forms studio" description="The Forms and Inputs studio with a native Form, TextInput, PasswordInput, grouped Select, NumberInput, DatePicker, TimePicker, ColorPicker, FileInput, tri-state Checkboxes, Radio group, and submit Button." width="1200" height="800">Real HTML form elements on the web and native controls on desktop, mobile, and terminal. Enter a project name and press **Save project**.</Play>
</Gallery>

## Native `<form>` and progressive enhancement

Wrap related fields in `Form()` with `.action(...)`, `.method(...)`, `.enctype(...)`, and `.on_submit(...)`. Include `HiddenInput(name, value)` for metadata and mark the submission button with `Button("Save").submit()`.

```rust
use leptoskit::prelude::*;

#[component]
pub fn DeployForm(
	project: String,
	region: String,
	on_project: impl Fn(&str) + Send + Sync + 'static,
	on_region: impl Fn(&str) + Send + Sync + 'static,
	on_submit: impl Fn() + Send + Sync + 'static,
) -> Element {
	Form()
		.action("/api/deploy")
		.method(FormMethod::Post)
		.on_submit(on_submit)
		.class("gap-4 p-5 bg-white rounded-xl border border-slate-200")
		.child(HiddenInput("workspace_id", "ws_123"))
		.child(
			TextInput()
				.name("project")
				.required(true)
				.placeholder("Project name")
				.value(project)
				.on_change(on_project)
				.class("w-full h-10 px-3 rounded-lg border border-slate-300"),
		)
		.child(
			Select()
				.name("region")
				.required(true)
				.value(region)
				.option_item(
					SelectOption::new("us-east", "US East").group("Americas"),
				)
				.option_item(
					SelectOption::new("eu-west", "EU West").group("Europe"),
				)
				.option_item(
					SelectOption::new("ap-south", "AP South (soon)")
						.group("Asia Pacific")
						.disabled(true),
				)
				.on_change(on_region)
				.class("w-full h-10 px-3 rounded-lg border border-slate-300"),
		)
		.child(Button("Deploy").submit().class(
			"px-4 py-2 rounded-lg bg-indigo-600 text-white font-semibold",
		))
}
```

- **Web SSR + hydration:** `Form()` renders a real `<form action="/api/deploy" method="post">`. Every named control emits `name="..."`, `value="..."`, `required`, and `pattern="..."`, so a plain browser POST submits valid form data even before WebAssembly finishes hydrating. Once hydrated, `on_submit` intercepts submission with `preventDefault()` and runs your Rust handler.
- **Native & terminal:** `Form()` groups its fields, presses on a `.submit()` button (or pressing Enter in a single-line input) trigger the enclosing form's `on_submit` handler, and `HiddenInput` occupies zero layout space while keeping its value in the tree.

## Specialized input primitives

```rust
use leptoskit::prelude::*;

#[component]
pub fn ReleaseSettings(
	seats: String,
	date: String,
	accent: String,
	all_selected: bool,
	some_selected: bool,
	on_seats: impl Fn(&str) + Send + Sync + 'static,
	on_date: impl Fn(&str) + Send + Sync + 'static,
	on_accent: impl Fn(&str) + Send + Sync + 'static,
	on_file: impl Fn(&str) + Send + Sync + 'static,
	on_toggle_all: impl Fn(bool) + Send + Sync + 'static,
) -> Element {
	View()
		.class("gap-3")
		.child(
			NumberInput()
				.name("seats")
				.min("1")
				.max("500")
				.step("1")
				.value(seats)
				.on_change(on_seats)
				.class("h-10 px-3 rounded-lg border border-slate-300"),
		)
		.child(
			DatePicker()
				.name("release_date")
				.min("2026-01-01")
				.value(date)
				.on_change(on_date)
				.class("h-10 px-3 rounded-lg border border-slate-300"),
		)
		.child(
			ColorPicker()
				.name("accent")
				.value(accent)
				.on_change(on_accent)
				.class("h-10 w-16 rounded-lg border border-slate-300"),
		)
		.child(
			FileInput()
				.name("bundle")
				.accept(".wasm,.zip,.png")
				.multiple(true)
				.on_change(on_file),
		)
		.child(
			Checkbox(all_selected)
				.indeterminate(some_selected && !all_selected)
				.accessibility_label("Select all repositories")
				.on_toggle(on_toggle_all),
		)
}
```

## Platform mapping

| Builder                                            | Key props & events                                                                                                     | Web DOM                                                                    | Native backends                          | Terminal                             |
| -------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------- | ---------------------------------------- | ------------------------------------ |
| `Form()`                                           | `.action()`, `.method()`, `.enctype()`, `.novalidate()`, `.on_submit(Fn())`                                            | `<form>`                                                                   | Container that submits its fields        | Container that submits its fields    |
| `HiddenInput(name, value)`                         | `.name()`, `.value()`                                                                                                  | `<input type="hidden">`                                                    | Non-visual hidden node                   | Non-visual hidden node               |
| `Select()`                                         | `.name()`, `.value()`, `.option()`, `.option_item(SelectOption)`, `.multiple()`, `.required()`, `.on_change(Fn(&str))` | `<select>` + `<optgroup>` + `<option>`                                     | Native popup / picker / dropdown         | Interactive option cycler            |
| `NumberInput()`                                    | `.min()`, `.max()`, `.step()`, `.name()`, `.required()`, `.on_change(Fn(&str))`                                        | `<input type="number">`                                                    | Numeric text / stepper control           | Numeric editor with Up/Down stepping |
| `DatePicker()`, `TimePicker()`, `DateTimePicker()` | `.min()`, `.max()`, `.name()`, `.on_change(Fn(&str))`                                                                  | `<input type="date\|time\|datetime-local">`                                | ISO 8601 text field (date/time keyboard) | ISO 8601 text field                  |
| `FileInput()`                                      | `.accept()`, `.multiple()`, `.name()`, `.on_change(Fn(&str))`                                                          | `<input type="file">`                                                      | Empty space, see below                   | Pressable file prompt                |
| `ColorPicker()`                                    | `.name()`, `.value("#rrggbb")`, `.on_change(Fn(&str))`                                                                 | `<input type="color">`                                                     | Hex color control                        | Interactive palette cycler           |
| `Checkbox(checked)`                                | `.indeterminate(bool)`, `.name()`, `.value()`, `.on_toggle(Fn(bool))`                                                  | `<input type="checkbox">` (sets `.indeterminate` + `aria-checked="mixed"`) | Native tri-state / mixed checkbox        | `[ ]` / `[-]` / `[x]` cell box       |
| `Radio(group, checked)`                            | `.name()`, `.value()`, `.on_toggle(Fn(bool))`                                                                          | `<input type="radio" name="…">`                                            | Native radio button in group             | `( )` / `(*)` group control          |
| `Button(label)`                                    | `.submit()`, `.button_type()`, `.on_press(Fn())`                                                                       | `<button type="button\|submit\|reset">`                                    | Native push button                       | Focusable terminal button            |

`FileInput` tells the app the names of the chosen files, and on the web the form sends the files themselves. Desktop and mobile apps have no form to send them with, so it draws nothing there yet. Give those apps a `Button` that calls `pick` of [`leptoskit_plugin_document_picker`](../platforms/plugin-inventory.md), which returns the file's name, type, and bytes in generated iOS, Android, and macOS apps. A Windows or Linux host written in Rust calls its `desktop::pick`; generated apps there cannot open a file picker yet.

For field validation state, touched/blur rules, and ARIA error wiring, pair these controls with [`leptoskit_form`](../guide/19-forms.md).
