# Forms and validation

A form is field rules plus what the user did with them. `leptoskit_form` is that state, ported from [TanStack Form](https://tanstack.com/form) at its core loop, rendered through the [accessible components](16-accessible-components.md) field wiring: one form, correctly announced by screen readers on the web and every native backend.

```toml
[dependencies]
leptoskit_form = "0.5.2"
```

Or enable `leptoskit`'s `form` feature (which implies `aria`) and import `leptoskit::form::*`.

## Fields and state

A [`Form`][readme-form] declares its [`FieldSpec`][readme-field]s — label, initial value, `required`, and validation rules over the entered text — and is data, not state: build it once. `FormState` holds the values, the errors, and how far the user got. It never mutates itself; functions propose.

```rust,ignore
use leptoskit_form::{FieldSpec, Form, FormState, submit};

let form = Form::new("signup")
    .with_field(
        FieldSpec::new("email", "Email address")
            .with_help("We never share your address.")
            .required()
            .validate(|value| {
                (!value.contains('@'))
                    .then(|| "That address has no @.".to_owned())
            }),
    );

// An untouched submit shows every failing rule.
let state = FormState::initial(&form);
let rejected = submit(&form, &state).expect_err("a required email is missing");

// Typing proposes the next state; leaving a field resolves its error, and from
// then on every edit re-resolves it.
let state = state.for_change(&form, "email", "ifiok").for_blur(&form, "email");
let state = state.for_change(&form, "email", "ifiok@example.com");
let values = submit(&form, &state).expect("a valid fill stands");
```

A field's error first appears when the user leaves the field — focus moves away, on every platform leptoskit renders to — or submits the form, the way react-aria and TanStack Form surface errors. Typing into a fresh field never raises one mid-word. From then on every edit re-resolves the field's error, so a fix clears it at once. `submit` runs every rule: `Ok` carries the values, `Err` carries the state with every error filled in and `submitted` set, ready to render.

## The rendering

`field_wiring` builds the leptoskit_aria [`Field`](16-accessible-components.md#field) for one field of a form: its ids are prefixed with the form's id, so a `signup` and a `login` form can both have an `email` field on one screen, the input is named after its label, help and error ride `aria-describedby`, and the value turns `aria-invalid` while an error shows. `input` renders one field whole — label, wired input, help, error — calling `on_change` as the user types and `on_blur` when focus leaves, and `submit_button` runs the rules on press and hands the outcome to the screen. Neither carries styling: give them Tailwind classes, or build the parts from `field_wiring`. The renderer's own validation holds the contract: a wired field cannot ship half wired.

Build custom inputs from `field_wiring` when `TextInput` is not the control; everything the state produces is public.

## Native `<form>` and input primitives

Every form control is available directly as a leptoskit builder in `leptoskit::prelude`, without writing raw HTML:

- **`Form()`** renders a real `<form>` on the web (with `.action(...)`, `.method(FormMethod::Post)`, `.enctype(FormEnctype::Multipart)`, `.novalidate(true)`, and `.on_submit(Fn())`) and coordinates submit triggers on native platforms and the terminal.
- **`HiddenInput(name, value)`** emits `<input type="hidden">` on the web and takes zero layout space natively.
- **`Select()`**, **`NumberInput()`**, **`DatePicker()`**, **`TimePicker()`**, **`DateTimePicker()`**, **`FileInput()`**, **`ColorPicker()`**, **`TextInput()`**, **`PasswordInput()`**, **`TextArea()`**, **`Checkbox(checked).indeterminate(...)`**, **`Radio(group, checked)`**, and **`Button(label).submit()`** emit semantic HTML elements with `.name(...)`, `.required(true)`, `.pattern(...)`, `.min(...)`, `.max(...)`, `.step(...)`, `.accept(...)`, and `.multiple(true)` attributes so server-rendered pages progressively enhance before Wasm hydrates.

`FileInput()` is for the web and the terminal. It draws nothing in desktop and mobile apps: open the system's file picker there from a `Button`, with [`leptoskit_plugin_document_picker`](../platforms/plugin-inventory.md).

Try every form control live in the [live Forms and inputs components](../components/forms.md).

## What comes next

Async validators, form-level rules across fields, and dirty tracking follow the same reducer pattern; server-side validation results merge through the same `errors` map.

[readme-form]: https://github.com/leptoskit/leptoskit/tree/main/crates/leptoskit_form
[readme-field]: https://github.com/leptoskit/leptoskit/tree/main/crates/leptoskit_form#fields-and-state
