//! Controlled native widgets with semantic browser equivalents.

use leptoskit_yoga::Dimension;

use crate::Element;
use crate::NativeKind;
pub use crate::controls::ControlTreeError;
pub use crate::controls::ControlValueError;
pub use crate::controls::Progress;
pub use crate::controls::ProgressValue;
pub use crate::controls::RadioGroup;
pub use crate::controls::SliderState;

#[cfg_attr(feature = "devtools", track_caller)]
fn sized(kind: NativeKind, width: f32, height: f32) -> Element {
	Element::new(kind).with_style(|style| {
		style.width = Dimension::Points(width);
		style.height = Dimension::Points(height);
	})
}

/// A controlled on/off switch; `on_toggle` proposes a new value.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Switch(checked: bool) -> Element {
	sized(NativeKind::Switch, 40.0, 24.0).with_props(|props| props.checked = Some(checked))
}

/// A controlled checkbox. [`Element::indeterminate`] shows it half ticked.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Checkbox(checked: bool) -> Element {
	sized(NativeKind::Checkbox, 20.0, 20.0).with_props(|props| props.checked = Some(checked))
}

/// A controlled radio option. Related options share an explicit group and
/// application-owned selection; label each option with `accessibility_label`.
/// Arrow keys move between enabled options in the group and propose selection.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Radio(group: RadioGroup, checked: bool) -> Element {
	sized(NativeKind::Radio, 20.0, 20.0).with_props(|props| {
		props.radio_group = Some(group);
		props.checked = Some(checked);
	})
}

/// A controlled horizontal slider over a validated finite step grid.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Slider(state: SliderState) -> Element {
	sized(NativeKind::Slider, 180.0, 24.0).with_props(|props| props.slider = Some(state))
}

/// A horizontal progress bar, including genuine indeterminate animation.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn LinearProgressIndicator(progress: Progress) -> Element {
	let bar = sized(NativeKind::LinearProgressIndicator, 180.0, 8.0)
		.with_props(|props| props.progress = Some(progress));

	match busy_words() {
		Some(words) if progress == Progress::Indeterminate => bar.aria_value_text(words),
		_ => bar,
	}
}

/// What a screen reader says of something that is busy, in the app's words. A
/// platform has English ones.
fn busy_words() -> Option<String> {
	super::labels::provided_labels().map(|labels| labels.loading)
}

/// An animated platform loading spinner. Stopped indicators hide while keeping
/// their layout space. Hidden and stopped indicators do not animate; disabled
/// interaction does not interrupt loading. Use a linear bar for known
/// fractions.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn ActivityIndicator(running: bool) -> Element {
	sized(NativeKind::ActivityIndicator, 20.0, 20.0).with_props(|props| {
		props.running = Some(running);
		props.accessibility_label = busy_words();
	})
}

/// An editable single-line password field backed by a secure native text field.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn PasswordInput() -> Element {
	sized(NativeKind::PasswordInput, 180.0, 28.0)
}

/// An accessible button containing arbitrary decorative component children.
///
/// `label` names the action for assistive technology; visible content comes
/// from children. The label must contain a non-whitespace character. Children
/// cannot contain interactive widgets, event handlers, or scrolling content.
/// Register activation with `on_press`; press phases and long presses are not
/// part of this control's contract.
#[inline]
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Pressable(label: impl Into<String>) -> Element {
	new_pressable(label.into())
}

#[inline(never)]
#[cfg_attr(feature = "devtools", track_caller)]
fn new_pressable(label: String) -> Element {
	Element::new(NativeKind::Pressable).accessibility_label(label)
}

/// A controlled dropdown/picker selection control (`<select>` on web, native
/// picker on desktop, mobile, and terminal). Populate choices with
/// [`Element::option`], [`Element::option_item`], or [`Element::options`],
/// select the current value with [`Element::value`], and handle selections
/// with [`Element::on_change`].
#[cfg_attr(feature = "devtools", track_caller)]
pub fn Select() -> Element {
	sized(NativeKind::Select, 180.0, 28.0)
}

/// A controlled numeric input field (`<input type="number">` on web, numeric
/// field on native and terminal). Configure bounds with [`Element::min`],
/// [`Element::max`], and [`Element::step`].
#[cfg_attr(feature = "devtools", track_caller)]
pub fn NumberInput() -> Element {
	sized(NativeKind::NumberInput, 140.0, 28.0)
}

/// A file selection control (`<input type="file">` on web, a prompt in the
/// terminal). Restrict types with [`Element::accept`] and allow multi-file
/// picks with [`Element::multiple`].
///
/// Desktop and mobile apps draw nothing for it yet. Open the system's picker
/// there from a [`Button`](crate::components::Button), with
/// `leptoskit_plugin_document_picker`.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn FileInput() -> Element {
	sized(NativeKind::FileInput, 220.0, 32.0)
}

/// A controlled color picker (`<input type="color">` on web, color selector on
/// native and terminal). Values use `#rrggbb` hex notation.
#[cfg_attr(feature = "devtools", track_caller)]
pub fn ColorPicker() -> Element {
	sized(NativeKind::ColorPicker, 44.0, 32.0)
}

/// A date input field (`<input type="date">` on web, ISO-8601 `YYYY-MM-DD`
/// validated date field on native and terminal).
#[cfg_attr(feature = "devtools", track_caller)]
pub fn DatePicker() -> Element {
	Element::text_input().keyboard(crate::Keyboard::Date)
}

/// A time input field (`<input type="time">` on web, ISO-8601 `HH:MM`
/// validated time field on native and terminal).
#[cfg_attr(feature = "devtools", track_caller)]
pub fn TimePicker() -> Element {
	Element::text_input().keyboard(crate::Keyboard::Time)
}

/// A local date-and-time input field (`<input type="datetime-local">` on web,
/// ISO-8601 `YYYY-MM-DDTHH:MM` validated field on native and terminal).
#[cfg_attr(feature = "devtools", track_caller)]
pub fn DateTimePicker() -> Element {
	Element::text_input().keyboard(crate::Keyboard::DateTime)
}

tag!(Switch => Switch(false));
tag!(Checkbox => Checkbox(false));
tag!(Radio => sized(NativeKind::Radio, 20.0, 20.0).checked(false));
tag!(Slider => Slider(SliderState::default()));
tag!(LinearProgressIndicator => LinearProgressIndicator(Progress::default()));
tag!(ActivityIndicator => ActivityIndicator(true));
tag!(PasswordInput => PasswordInput());
tag!(Pressable => Element::new(NativeKind::Pressable));
tag!(Select => Select());
tag!(NumberInput => NumberInput());
tag!(FileInput => FileInput());
tag!(ColorPicker => ColorPicker());
tag!(DatePicker => DatePicker());
tag!(TimePicker => TimePicker());
tag!(DateTimePicker => DateTimePicker());
