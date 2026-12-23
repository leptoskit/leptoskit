//! <!-- {=ariaSummary|trim|linePrefix:"//! ":true} -->
//!
//! It owns behavior, not pixels: app code styles the pieces with Tailwind and gets shared
//! focus, keyboard, and ARIA metadata. Platform renderers determine which semantics reach
//! assistive technology. `leptoskit_form` builds its fields on top of it.
//!
//! <!-- {/ariaSummary} -->
//!
//! The [declarative ARIA model](leptoskit_native::aria) gives every element
//! roles, states, relationships, and live regions, and every backend maps them
//! onto its platform's accessibility API. What it leaves to each app is the
//! widget behavior: the expanded state of a disclosure, the selection of a tab
//! list, the label, help, and error wiring of a field. This crate is that
//! layer, in the spirit of react-aria and `leptos_aria`: the component owns the
//! semantics, the app owns the styling through the same Tailwind classes every
//! leptoskit component takes.
//!
//! Components are plain functions, or small values like [`Field`], built from
//! current state plus callbacks. A screen owns its state — signals, atomics, or
//! otherwise — and rebuilds the tree when it changes; each component renders
//! the state it is given, the way the gallery screens do. The parts of one
//! widget are separate elements, so layout stays the app's choice, and compound
//! parts share a caller-chosen id prefix: [`DisclosureButton`] and
//! [`DisclosurePanel`] wired by `{id}-button` and `{id}-panel` agree because
//! both derive from the same `"faq"` prefix.
//!
//! The renderer's validation enforces the wiring these components declare. A
//! [`Field`] whose input is labelled by an id no element carries, or a
//! [`Dialog`] container without its title element, is a tree that fails to
//! commit — wrong accessibility is an error a test catches, not a
//! screen-reader-only surprise.
//!
//! ```
//! use leptoskit_aria::DisclosureButton;
//! use leptoskit_aria::DisclosurePanel;
//! use leptoskit_native::components::Text;
//! use leptoskit_native::components::View;
//!
//! let open = true;
//! let screen = View()
//! 	.child(DisclosureButton(
//! 		"faq",
//! 		"Frequently asked questions",
//! 		open,
//! 		|_| (),
//! 	))
//! 	.child(DisclosurePanel("faq", open).child(Text(
//! 		"An open panel keeps its id, so the button's aria-controls always resolves.",
//! 	)));
//!
//! let (button, panel) = (&screen.children[0], &screen.children[1]);
//! assert_eq!(button.props.id.as_deref(), Some("faq-button"));
//! assert_eq!(button.props.aria().expanded, Some(true));
//! assert_eq!(button.props.aria().controls, ["faq-panel"]);
//! assert_eq!(panel.props.id.as_deref(), Some("faq-panel"));
//! assert_eq!(panel.props.aria().labelled_by, ["faq-button"]);
//! ```
//!
//! [`Tabs`] and [`RadioGroup`] are one Tab stop each: the arrow keys, Home and
//! End move inside them. That needs key presses, which the web, the
//! terminal, Windows and Linux deliver; on macOS, iOS and Android every item
//! stays reachable with Tab. [`Menu`] is a button that opens a list of actions in a popover, and
//! [`Dialog::modal`] is a dialog above the screen that keeps focus inside.
//! The web and the terminal present both fully; the accessibility guide
//! says what the other backends do.
//!
//! [`ComboBox`] is a text field with a list of options to pick from,
//! filtered as the person types, for lists too long to scroll. It is built
//! for the web, where the whole WAI-ARIA pattern works, and its keys work
//! in the terminal and on Linux too. The other native backends fall short:
//! macOS, iOS and Android deliver no key presses, and on Android and Windows
//! the list's own window takes focus from the field.
//! `aria-activedescendant` reaches no native screen reader.
//! Its documentation lists what each one does.

#![allow(non_snake_case)]

mod combobox;
mod dialog;
mod disclosure;
mod field;
mod menu;
mod radio_group;
mod roving;
mod tabs;
mod toggle;

pub use combobox::ComboBox;
pub use combobox::ComboBoxOption;
pub use combobox::ComboBoxPick;
pub use combobox::ComboBoxState;
pub use dialog::Dialog;
pub use disclosure::DisclosureButton;
pub use disclosure::DisclosurePanel;
pub use field::Field;
pub use menu::Menu;
pub use radio_group::RadioGroup;
pub use tabs::Tabs;
pub use toggle::ToggleButton;
