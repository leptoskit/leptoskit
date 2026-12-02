---
"leptoskit_aria": minor
---

# A combobox in leptoskit_aria

`ComboBox::new("category", state)` is a text field with a list of options to pick from, filtered as the person types: the WAI-ARIA combobox pattern with list autocomplete. The field has the `combobox` role with `aria-expanded`, `aria-controls` and `aria-activedescendant`, and is labelled by a `Field` of the same id. The list is a `listbox` in a `Popover` hanging from the field, and focus stays in the field while it is open.

```rust
let field = Field::new("category", "Category");
let combobox = ComboBox::new("category", state.get())
	.field(field.clone())
	.option(ComboBoxOption::new("Billing").detail("1,204"))
	.option(ComboBoxOption::new("Legacy").detail("Can't be targeted").disabled(true))
	.on_change(move |next| state.set(next))
	.on_pick(choose_category);
```

The screen owns a `ComboBoxState`: the text, whether the list is open, and the active option. Down and Up move through the options and wrap, Alt+Down opens the list, Enter picks, Escape closes the list and a second Escape clears the field, and Home and End stay in the text. Pressing an option picks it. A `ComboBoxOption` can carry a `detail`, such as a count, and be `disabled`: shown and reachable with the arrows, never picked. `on_input` hears the text so the app can fetch options for it; `.filter(false)` shows them as given and `.loading(true)` marks the list busy. The list says "No matches" when nothing is shown. `.allow_custom(true)` lets Enter pick text that names no option.

It works on the web, and its keys work in the terminal. On macOS, iOS, Android, Linux and Windows typing filters and a press picks, but the keys do nothing, because those backends deliver no key presses; no native screen reader is told which option is active; and on Android and Windows the list's own window takes focus from the field. It has not been run on a native platform yet.
