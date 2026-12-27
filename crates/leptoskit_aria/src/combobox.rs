//! Combobox: a text field with a list of options to pick from.

use std::fmt;
use std::sync::Arc;

use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::FocusRequest;
use leptoskit_native::KeyPress;
use leptoskit_native::Placement;
use leptoskit_native::Role;
use leptoskit_native::components::Popover;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_native::components::component_labels;
use leptoskit_native::components::helpers::Row;

use crate::Field;

/// What a combobox calls with its next state.
type OnChange = Arc<dyn Fn(ComboBoxState) + Send + Sync>;
/// What a combobox calls with the text the person typed.
type OnInput = Arc<dyn Fn(&str) + Send + Sync>;
/// What a combobox calls when the person picks.
type OnPick = Arc<dyn Fn(ComboBoxPick) + Send + Sync>;

/// Everything a [`ComboBox`] shows that changes as the person uses it.
///
/// The screen owns it: keep one in a signal, build the combobox from it, and
/// store the value [`ComboBox::on_change`] hands back. The three parts change
/// together (picking an option puts its label in the field, closes the list,
/// and clears the active option), so they travel as one value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComboBoxState {
	/// The text in the field.
	pub text: String,
	/// Whether the list of options is showing.
	pub open: bool,
	/// The option the arrow keys are on, by its index among the options
	/// given to the combobox. `None` while the list is closed and until an
	/// arrow key moves into it.
	pub active: Option<usize>,
}

/// What the person picked in a [`ComboBox`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComboBoxPick {
	/// The option at this index among the options given to the combobox.
	Option(usize),
	/// Text that matches no option, picked with Enter. Only a combobox
	/// built with [`ComboBox::allow_custom`] picks it.
	Custom(String),
}

/// One option in a [`ComboBox`]'s list.
#[derive(Debug, Clone)]
pub struct ComboBoxOption {
	label: String,
	detail: Option<String>,
	disabled: bool,
	content: Option<Element>,
}

impl ComboBoxOption {
	/// An option named `label`. Picking it puts `label` in the field.
	pub fn new(label: impl Into<String>) -> Self {
		Self {
			label: label.into(),
			detail: None,
			disabled: false,
			content: None,
		}
	}

	/// Secondary text shown beside the label, such as a count. Assistive
	/// technology reads it as the option's description, after its name.
	#[must_use]
	pub fn detail(mut self, detail: impl Into<String>) -> Self {
		self.detail = Some(detail.into());
		self
	}

	/// Shows the option but refuses to pick it: a category that can't be
	/// targeted. The arrow keys still reach it, so a keyboard or screen
	/// reader user learns it is there and why; put the reason in
	/// [`detail`](Self::detail).
	#[must_use]
	pub fn disabled(mut self, disabled: bool) -> Self {
		self.disabled = disabled;
		self
	}

	/// Shows `content` in place of the label and detail, such as an icon
	/// beside the words. The label still names the option.
	#[must_use]
	pub fn content(mut self, content: Element) -> Self {
		self.content = Some(content);
		self
	}
}

/// A text field with a list of options to pick from, such as a category
/// picker that searches as the person types: the WAI-ARIA combobox pattern
/// with list autocomplete.
///
/// The field is a `TextInput` with the `combobox` role. It says whether the
/// list is showing (`aria-expanded`), which list it controls
/// (`aria-controls`), and which option the arrow keys are on
/// (`aria-activedescendant`). The list is a `listbox` in a
/// [`Popover`](fn@Popover) hanging from the field, and each option has the
/// `option` role. Focus stays in the field the whole time: the arrow keys move
/// a highlight through the list and assistive technology follows it, the way a
/// browser's own address bar suggestions work.
///
/// - Typing opens the list and shows the options whose label contains the text,
///   ignoring case. [`ComboBox::on_input`] hears the text, so the app can fetch
///   options for it (debounced, from a server) and show them with
///   [`ComboBox::filter`] off.
/// - Down and Up move through the options and wrap. With the list closed, Down
///   opens it on the first option and Up on the last; Alt+Down opens it with no
///   option active, and Alt+Up closes it.
/// - Enter picks the active option. With none active, it picks the option whose
///   label is the text, or, with [`ComboBox::allow_custom`], the text itself.
/// - Escape closes the list; a second Escape clears the field.
/// - Home, End, Left and Right stay in the text and move its caret.
/// - Tab closes the list and moves on.
/// - Pressing an option picks it, and focus goes back to the field.
///
/// A [`disabled`](ComboBoxOption::disabled) option shows and the arrow keys
/// reach it, but it can't be picked. Secondary text such as a count goes in
/// [`detail`](ComboBoxOption::detail). While no option matches, the list
/// says so; while [`loading`](ComboBox::loading), it is busy and says that
/// instead. A screen reader hears that too, and how many options show, such
/// as "Suggestions: 3", since the list opens without taking focus.
/// `ComponentLabels` of `leptoskit_native` holds these words, so an app can
/// translate them.
///
/// The screen owns a [`ComboBoxState`]: the text, whether the list is
/// open, and the active option. [`ComboBox::on_change`] proposes the next
/// one after each key, press or keystroke, and [`ComboBox::on_pick`] says
/// what was picked. Store the state and build the next combobox from it.
/// Label the field with a [`Field`] of the same id, and place its
/// `label_element()` where the label goes.
///
/// ```
/// use leptoskit_aria::ComboBox;
/// use leptoskit_aria::ComboBoxOption;
/// use leptoskit_aria::ComboBoxState;
/// use leptoskit_aria::Field;
/// use leptoskit_native::Role;
/// use leptoskit_native::components::View;
///
/// let field = Field::new("category", "Category");
/// let state = ComboBoxState {
/// 	text: "b".to_owned(),
/// 	open: true,
/// 	active: Some(0),
/// };
/// let screen = View().child(field.label_element()).child(
/// 	ComboBox::new("category", state)
/// 		.field(field)
/// 		.option(ComboBoxOption::new("Billing").detail("1,204"))
/// 		.option(
/// 			ComboBoxOption::new("Legacy")
/// 				.detail("Can't be targeted")
/// 				.disabled(true),
/// 		)
/// 		.on_change(|_next| ())
/// 		.on_pick(|_pick| ())
/// 		.into(),
/// );
///
/// let combobox = &screen.children[1];
/// let (input, list) = (&combobox.children[0], &combobox.children[1].children[0]);
/// assert_eq!(input.props.aria().role, Some(Role::ComboBox));
/// assert_eq!(input.props.aria().controls, ["category-listbox"]);
/// assert_eq!(
/// 	input.props.aria().extra["aria-activedescendant"],
/// 	"category-option-0"
/// );
/// assert_eq!(list.props.aria().role, Some(Role::ListBox));
/// assert_eq!(list.children.len(), 1, "only Billing contains a b");
/// assert!(screen.validate().is_ok());
/// ```
///
/// # Where it works
///
/// Everything above works on the web, which is what it is built for. In the
/// terminal and on the native platforms the field is typed in, its keys work
/// and a press on an option picks it, with two differences:
///
/// - `aria-activedescendant` and `aria-autocomplete` reach only the web. On the
///   native platforms the combobox has the screen reader say the option the
///   arrow keys move to, with its detail.
/// - iOS and Android hear the keys of a connected keyboard, not those of the
///   one on the screen.
pub struct ComboBox {
	id: String,
	state: ComboBoxState,
	field: Option<Field>,
	input: Option<Element>,
	options: Vec<ComboBoxOption>,
	filter: bool,
	allow_custom: bool,
	loading: bool,
	empty_text: Option<String>,
	loading_text: Option<String>,
	placement: Placement,
	list_class: Option<String>,
	option_class: Option<String>,
	active_class: Option<String>,
	on_change: Option<OnChange>,
	on_input: Option<OnInput>,
	on_pick: Option<OnPick>,
	/// Hands focus back to the field after a press on an option.
	focus: FocusRequest,
}

impl fmt::Debug for ComboBox {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter
			.debug_struct("ComboBox")
			.field("id", &self.id)
			.field("state", &self.state)
			.field("options", &self.options)
			.field("filter", &self.filter)
			.field("allow_custom", &self.allow_custom)
			.field("loading", &self.loading)
			.finish_non_exhaustive()
	}
}

impl ComboBox {
	/// A combobox whose field carries the id `id`, showing `state`. Its
	/// list is `{id}-listbox` and its options are `{id}-option-{index}`.
	#[track_caller]
	pub fn new(id: impl Into<String>, state: ComboBoxState) -> Self {
		Self {
			id: id.into(),
			state,
			field: None,
			input: None,
			options: Vec::new(),
			filter: true,
			allow_custom: false,
			loading: false,
			empty_text: None,
			loading_text: None,
			placement: Placement::default(),
			list_class: None,
			option_class: None,
			active_class: None,
			on_change: None,
			on_input: None,
			on_pick: None,
			focus: FocusRequest::new(),
		}
	}

	/// Labels the field, with the field's help and error. The list is
	/// labelled by the same label.
	///
	/// # Panics
	///
	/// When the field's id is not the combobox's.
	#[must_use]
	#[track_caller]
	pub fn field(mut self, field: Field) -> Self {
		assert!(
			field.id() == self.id,
			"the field's id `{}` is not the combobox's id `{}`",
			field.id(),
			self.id
		);
		self.field = Some(field);
		self
	}

	/// The text field to use, for its classes and placeholder: a
	/// `TextInput`. The combobox gives it its id, value, role and handlers.
	#[must_use]
	pub fn input(mut self, input: Element) -> Self {
		self.input = Some(input);
		self
	}

	/// Adds one option.
	#[must_use]
	pub fn option(mut self, option: ComboBoxOption) -> Self {
		self.options.push(option);
		self
	}

	/// Adds every option in `options`.
	#[must_use]
	pub fn options(mut self, options: impl IntoIterator<Item = ComboBoxOption>) -> Self {
		self.options.extend(options);
		self
	}

	/// Whether the list shows only the options whose label contains the
	/// text, ignoring case. On unless told otherwise; turn it off when the
	/// options already match the text, as options fetched for it do.
	#[must_use]
	pub fn filter(mut self, filter: bool) -> Self {
		self.filter = filter;
		self
	}

	/// Whether Enter picks text that names no option, as
	/// [`ComboBoxPick::Custom`]. Off unless told otherwise: the person must
	/// pick one of the options. Text that names a disabled option is never
	/// picked.
	#[must_use]
	pub fn allow_custom(mut self, allow: bool) -> Self {
		self.allow_custom = allow;
		self
	}

	/// Whether the options are still arriving: the list is marked busy and
	/// says [`loading_text`](Self::loading_text) instead of saying that
	/// nothing matches.
	#[must_use]
	pub fn loading(mut self, loading: bool) -> Self {
		self.loading = loading;
		self
	}

	/// What the list says when no option is shown: `no_matches` of the app's
	/// `ComponentLabels`, "No matches", unless told otherwise.
	#[must_use]
	pub fn empty_text(mut self, text: impl Into<String>) -> Self {
		self.empty_text = Some(text.into());
		self
	}

	/// What the list says while loading: `loading` of the app's
	/// `ComponentLabels`, "Loading…", unless told otherwise.
	#[must_use]
	pub fn loading_text(mut self, text: impl Into<String>) -> Self {
		self.loading_text = Some(text.into());
		self
	}

	/// Which side of the field the list opens on. It opens below the
	/// field, start edges aligned, unless told otherwise.
	#[must_use]
	pub fn placement(mut self, placement: Placement) -> Self {
		self.placement = placement;
		self
	}

	/// Classes for the box the list shows in: its background, border and
	/// width.
	#[must_use]
	pub fn list_class(mut self, class: impl Into<String>) -> Self {
		self.list_class = Some(class.into());
		self
	}

	/// Classes for every option.
	#[must_use]
	pub fn option_class(mut self, class: impl Into<String>) -> Self {
		self.option_class = Some(class.into());
		self
	}

	/// Classes added to the option the arrow keys are on, so sighted
	/// keyboard users see it.
	#[must_use]
	pub fn active_class(mut self, class: impl Into<String>) -> Self {
		self.active_class = Some(class.into());
		self
	}

	/// Calls `on_change` with the next state after each keystroke, key or
	/// press that changes it. Store it and build the next combobox from it;
	/// a screen that keeps the old state refuses the change.
	#[must_use]
	pub fn on_change(mut self, on_change: impl Fn(ComboBoxState) + Send + Sync + 'static) -> Self {
		self.on_change = Some(Arc::new(on_change));
		self
	}

	/// Calls `on_input` with the text when the person types, or clears the
	/// field with Escape. Picking an option puts its label in the field
	/// without calling it. Fetch the options for the text here.
	#[must_use]
	pub fn on_input(mut self, on_input: impl Fn(&str) + Send + Sync + 'static) -> Self {
		self.on_input = Some(Arc::new(on_input));
		self
	}

	/// Calls `on_pick` when the person picks an option, or custom text, after
	/// [`on_change`](Self::on_change) has the state that shows it.
	#[must_use]
	pub fn on_pick(mut self, on_pick: impl Fn(ComboBoxPick) + Send + Sync + 'static) -> Self {
		self.on_pick = Some(Arc::new(on_pick));
		self
	}
}

impl From<ComboBox> for Element {
	fn from(combobox: ComboBox) -> Self {
		let ComboBox {
			id,
			state,
			field,
			input,
			options,
			filter,
			allow_custom,
			loading,
			empty_text,
			loading_text,
			placement,
			list_class,
			option_class,
			active_class,
			on_change,
			on_input,
			on_pick,
			focus,
		} = combobox;
		let list_id = format!("{id}-listbox");
		let option_id = |index: usize| format!("{id}-option-{index}");
		let needle = state.text.trim().to_lowercase();
		let shown: Vec<usize> = options
			.iter()
			.enumerate()
			.filter(|(_, option)| !filter || option.label.to_lowercase().contains(&needle))
			.map(|(index, _)| index)
			.collect();
		// An option the list no longer shows is not active, nor is any
		// while the list is closed.
		let active = state
			.active
			.filter(|active| state.open && shown.contains(active));
		let model = Arc::new(Model {
			state: ComboBoxState { active, ..state },
			options: options
				.iter()
				.map(|option| (option.label.clone(), option.disabled))
				.collect(),
			shown,
			allow_custom,
		});
		let emit = Arc::new(Emit {
			change: on_change,
			input: on_input,
			pick: on_pick,
		});

		let input = input.unwrap_or_else(TextInput);

		let input = match &field {
			Some(field) => field.wire(input),
			None => input,
		};

		let input = input
			.id(id.clone())
			.role(Role::ComboBox)
			.value(model.state.text.clone())
			.aria_expanded(model.state.open)
			.aria_controls([list_id.clone()])
			.aria_attr("aria-autocomplete", "list")
			.autocomplete("off")
			.focus_on(focus);

		let input = match active {
			Some(active) => input.aria_attr("aria-activedescendant", option_id(active)),
			None => input,
		};

		let input = {
			let (typed, keyed) = (Arc::clone(&emit), Arc::clone(&emit));
			let model = Arc::clone(&model);

			input
				.on_change(move |text| typed.apply(Change::typed(text)))
				.on_key(move |key| {
					let (outcome, change) = model.key(key);

					if let Some(change) = change {
						keyed.apply(change);
					}

					outcome
				})
		};

		let labels = component_labels();
		let status = if loading {
			Some(loading_text.unwrap_or(labels.loading))
		} else if model.shown.is_empty() {
			Some(empty_text.unwrap_or(labels.no_matches))
		} else {
			None
		};
		let news = if model.state.open {
			status
				.clone()
				.unwrap_or_else(|| format!("{}: {}", labels.suggestions, model.shown.len()))
		} else {
			String::new()
		};
		let news = News(
			&id,
			&news,
			active.map(|active| said(&options[active], &labels.unavailable)),
		);

		let classes = (option_class.as_deref(), active_class.as_deref());
		let shown = options
			.into_iter()
			.enumerate()
			.filter(|(index, _)| model.shown.contains(index))
			.map(|(index, option)| {
				let pick = (!option.disabled).then(|| {
					let (emit, model) = (Arc::clone(&emit), Arc::clone(&model));

					move || {
						emit.apply(model.pick(index));
						focus.request();
					}
				});

				option_element(
					option,
					option_id(index),
					active == Some(index),
					classes,
					pick,
				)
			})
			.collect::<Vec<_>>();
		let list = View().id(list_id).role(Role::ListBox);

		let list = match &field {
			Some(_) => list.aria_labelled_by([format!("{id}-label")]),
			None => list,
		};
		let list = if loading { list.aria_busy(true) } else { list };
		let list = list.children(shown);
		let dismiss = {
			let (emit, model) = (Arc::clone(&emit), Arc::clone(&model));

			move || {
				if model.state.open {
					emit.apply(model.close());
				}
			}
		};
		let popover = Popover(id.clone(), model.state.open)
			// The field keeps focus while the list is open.
			.initial_focus(id.clone())
			.placement(placement)
			.on_dismiss(dismiss)
			.child(list)
			.children(status.map(Text));

		let popover = match list_class {
			Some(class) => popover.class(class),
			None => popover,
		};

		View().child(input).child(popover).child(news)
	}
}

/// Has a screen reader say what happens in the list, which opens without
/// taking focus from the field: `news`, and the option the arrow keys are on.
///
/// It is outside the list, because a browser announces nothing in an element
/// that shows for the first time.
fn News(id: &str, news: &str, active: Option<String>) -> Element {
	// The list has the same words on the screen. A test that looks for one of
	// them by its exact text or label is after those, and the space, which
	// nobody hears, keeps this from being a second match.
	let quietly = |words: &str| format!("{words}\u{a0}");
	let region = View().role(Role::Status).id(format!("{id}-status"));
	let region = if news.is_empty() {
		region
	} else {
		region.child(Text(quietly(news)))
	};
	let region = region.class("sr-only");

	// On the web `aria-activedescendant` already says it, and a new name is
	// no news there. Natively the name is what a region says.
	match active {
		Some(option) => region.aria_label(quietly(&option)),
		None => region,
	}
}

/// What a screen reader says of `option`: its label, its detail, and
/// `unavailable` if it can't be picked.
fn said(option: &ComboBoxOption, unavailable: &str) -> String {
	let mut words = vec![option.label.as_str()];

	words.extend(option.detail.as_deref());

	if option.disabled {
		words.push(unavailable);
	}

	words.join(", ")
}

/// One option of the list. `pick` runs when it is pressed; a disabled
/// option has none.
fn option_element(
	option: ComboBoxOption,
	id: String,
	active: bool,
	(option_class, active_class): (Option<&str>, Option<&str>),
	pick: Option<impl Fn() + Send + Sync + 'static>,
) -> Element {
	let ComboBoxOption {
		label,
		detail,
		content,
		..
	} = option;
	let content = content.unwrap_or_else(|| {
		Row()
			.class("justify-between gap-4")
			.child(Text(label.clone()))
			.children(detail.clone().map(Text))
	});
	// Only a pressable control can be pressed on every platform.
	let element = Pressable(label)
		.id(id)
		.role(Role::Option)
		// Options are not in the Tab order: focus stays in the field, which
		// points at the active one.
		.tab_index(-1)
		.child(content);

	let element = match detail {
		Some(detail) => element.aria_description(detail),
		None => element,
	};

	let element = match option_class {
		Some(class) => element.class(class),
		None => element,
	};

	let element = match (active, active_class) {
		(true, Some(class)) => element.aria_selected(true).class(class),
		(true, None) => element.aria_selected(true),
		(false, _) => element,
	};

	match pick {
		Some(pick) => element.on_press(pick),
		None => element.enabled(false),
	}
}

/// What the combobox calls.
struct Emit {
	change: Option<OnChange>,
	input: Option<OnInput>,
	pick: Option<OnPick>,
}

impl Emit {
	/// Proposes the next state, then says what was typed and picked.
	fn apply(&self, change: Change) {
		let Change { next, typed, pick } = change;

		if typed && let Some(input) = &self.input {
			input(&next.text);
		}

		if let Some(change) = &self.change {
			change(next);
		}

		if let Some(pick) = pick
			&& let Some(on_pick) = &self.pick
		{
			on_pick(pick);
		}
	}
}

/// What one keystroke, key or press asks of the screen.
struct Change {
	next: ComboBoxState,
	/// Whether the text changed because the person typed or cleared it.
	typed: bool,
	pick: Option<ComboBoxPick>,
}

impl Change {
	/// A change to `next` that types and picks nothing.
	const fn to(next: ComboBoxState) -> Self {
		Self {
			next,
			typed: false,
			pick: None,
		}
	}

	/// The field empties.
	fn cleared() -> Self {
		Self {
			next: ComboBoxState::default(),
			typed: true,
			pick: None,
		}
	}

	/// The person typed `text`: the list opens on it, with nothing active.
	fn typed(text: &str) -> Self {
		Self {
			next: ComboBoxState {
				text: text.to_owned(),
				open: true,
				active: None,
			},
			typed: true,
			pick: None,
		}
	}
}

/// The combobox as one build shows it, which its handlers answer from.
struct Model {
	state: ComboBoxState,
	/// Each option's label, and whether it is disabled.
	options: Vec<(String, bool)>,
	/// The options the list shows, in order, by index.
	shown: Vec<usize>,
	allow_custom: bool,
}

impl Model {
	/// What a key pressed in the field does, and whether the field keeps
	/// it from everything else.
	fn key(&self, key: &KeyPress) -> (EventOutcome, Option<Change>) {
		let open = self.state.open;
		let plain = !key.ctrl && !key.meta && !key.shift;
		let bare = plain && !key.alt;

		match key.key.as_str() {
			"ArrowDown" if plain && key.alt && !open => (EventOutcome::Handled, Some(self.open())),
			"ArrowUp" if plain && key.alt && open => (EventOutcome::Handled, Some(self.close())),
			"ArrowDown" if bare => (EventOutcome::Handled, Some(self.step(true))),
			"ArrowUp" if bare => (EventOutcome::Handled, Some(self.step(false))),
			// Taken while the list is open, even when it picks nothing, so
			// a surrounding form does not submit a half-made choice.
			"Enter" if bare && open => (EventOutcome::Handled, self.enter()),
			"Escape" if bare && open => (EventOutcome::Handled, Some(self.close())),
			"Escape" if bare && !self.state.text.is_empty() => {
				(EventOutcome::Handled, Some(Change::cleared()))
			}
			// The list closes and focus moves on as it always does.
			"Tab" if open && !key.ctrl && !key.meta && !key.alt => {
				(EventOutcome::Unhandled, Some(self.close()))
			}
			// The caret moves, and the person is back in the text.
			"Home" | "End" | "ArrowLeft" | "ArrowRight" if self.state.active.is_some() => (
				EventOutcome::Unhandled,
				Some(Change::to(ComboBoxState {
					active: None,
					..self.state.clone()
				})),
			),
			_ => (EventOutcome::Unhandled, None),
		}
	}

	/// The list opens with no option active.
	fn open(&self) -> Change {
		Change::to(ComboBoxState {
			text: self.state.text.clone(),
			open: true,
			active: None,
		})
	}

	/// The list closes, and the text stays.
	fn close(&self) -> Change {
		Change::to(ComboBoxState {
			text: self.state.text.clone(),
			open: false,
			active: None,
		})
	}

	/// The next option the list shows, or the previous one, wrapping at the
	/// ends. A closed list opens on its first or last option.
	fn step(&self, forward: bool) -> Change {
		let shown = &self.shown;
		let at = self
			.state
			.active
			.filter(|_| self.state.open)
			.and_then(|active| shown.iter().position(|index| *index == active));

		let active = match (at, forward) {
			(Some(at), true) => shown.get((at + 1) % shown.len()),
			(Some(at), false) => shown.get((at + shown.len() - 1) % shown.len()),
			(None, true) => shown.first(),
			(None, false) => shown.last(),
		};

		Change::to(ComboBoxState {
			text: self.state.text.clone(),
			open: true,
			active: active.copied(),
		})
	}

	/// The option at `index` is picked: its label fills the field and the
	/// list closes.
	fn pick(&self, index: usize) -> Change {
		Change {
			next: ComboBoxState {
				text: self.options[index].0.clone(),
				open: false,
				active: None,
			},
			typed: false,
			pick: Some(ComboBoxPick::Option(index)),
		}
	}

	/// What Enter picks: the active option, else the option the text names,
	/// else the text itself where custom text is allowed. A disabled
	/// option is never picked, by either route.
	fn enter(&self) -> Option<Change> {
		if let Some(active) = self.state.active {
			return (!self.options[active].1).then(|| self.pick(active));
		}

		let text = self.state.text.trim();

		if text.is_empty() {
			return None;
		}

		let named = text.to_lowercase();

		if let Some(index) = self
			.options
			.iter()
			.position(|(label, _)| label.trim().to_lowercase() == named)
		{
			return (!self.options[index].1).then(|| self.pick(index));
		}

		self.allow_custom.then(|| Change {
			next: ComboBoxState {
				text: text.to_owned(),
				open: false,
				active: None,
			},
			typed: false,
			pick: Some(ComboBoxPick::Custom(text.to_owned())),
		})
	}
}
