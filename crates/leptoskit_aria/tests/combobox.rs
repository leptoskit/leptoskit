//! The combobox over the real headless renderer: its roles and
//! relationships, the keys of the list autocomplete pattern, picking with
//! the keyboard and the pointer, filtering, disabled options, and text that
//! matches no option.

use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_aria::ComboBox;
use leptoskit_aria::ComboBoxOption;
use leptoskit_aria::ComboBoxPick;
use leptoskit_aria::ComboBoxState;
use leptoskit_aria::Field;
use leptoskit_native::Element;
use leptoskit_native::KeyPress;
use leptoskit_native::NativeKind;
use leptoskit_native::Placement;
use leptoskit_native::Role;
use leptoskit_native::components::ComponentLabels;
use leptoskit_native::components::View;
use leptoskit_native::components::provide_component_labels;
use leptoskit_native::remember::ScreenState;
use leptoskit_reactive::Owner;
use leptoskit_testing::Finder;
use leptoskit_testing::TestError;
use leptoskit_testing::WidgetTester;

/// The categories a notification can target, with how many people each
/// reaches. Legacy can't be targeted.
const CATEGORIES: [(&str, &str, bool); 4] = [
	("Billing", "1,204", true),
	("Bookings", "88", true),
	("Legacy", "Can't be targeted", false),
	("Marketing", "3,410", true),
];

/// What the screen holds and what it heard.
#[derive(Default)]
struct Picker {
	state: ComboBoxState,
	typed: Vec<String>,
	picked: Vec<ComboBoxPick>,
}

/// How the screen builds its combobox.
#[derive(Clone, Copy, Default)]
struct Setup {
	allow_custom: bool,
	loading: bool,
	unfiltered: bool,
}

/// A category picker labelled "Category", built from what `picker` holds.
fn categories(picker: &Arc<Mutex<Picker>>, setup: Setup) -> Element {
	let field = Field::new("category", "Category");
	let state = picker.lock().unwrap().state.clone();
	let changed = Arc::clone(picker);
	let typed = Arc::clone(picker);
	let chosen = Arc::clone(picker);
	let options = CATEGORIES.iter().map(|(label, detail, targetable)| {
		ComboBoxOption::new(*label)
			.detail(*detail)
			.disabled(!targetable)
	});

	View().child(field.label_element()).child(
		ComboBox::new("category", state)
			.field(field)
			.options(options)
			.allow_custom(setup.allow_custom)
			.loading(setup.loading)
			.filter(!setup.unfiltered)
			.placement(Placement::BelowStart)
			.on_change(move |next| changed.lock().unwrap().state = next)
			.on_input(move |text| typed.lock().unwrap().typed.push(text.to_owned()))
			.on_pick(move |pick| chosen.lock().unwrap().picked.push(pick))
			.into(),
	)
}

/// Runs `test` over the category picker, with its remembered state living
/// across pumps as it does in a running app.
fn with_picker(
	setup: Setup,
	test: impl FnOnce(&mut WidgetTester, &Arc<Mutex<Picker>>) -> Result<(), TestError>,
) -> Result<Arc<Mutex<Picker>>, TestError> {
	let picker = Arc::new(Mutex::new(Picker::default()));

	Owner::new().with(|| {
		let state = ScreenState::new();
		state.provide();
		let screen = {
			let picker = Arc::clone(&picker);
			move || categories(&picker, setup)
		};
		let mut tester = WidgetTester::new(move || state.build(&screen), 390.0, 844.0)?;

		test(&mut tester, &picker)
	})?;

	Ok(picker)
}

/// The category picker built once, in `state`.
fn built(state: ComboBoxState) -> Element {
	Owner::new().with(|| {
		let screen = ScreenState::new();
		screen.provide();
		let picker = Arc::new(Mutex::new(Picker {
			state,
			..Picker::default()
		}));

		screen.build(|| categories(&picker, Setup::default()))
	})
}

fn field() -> Finder {
	Finder::aria_role(Role::ComboBox, "Category")
}

fn option(name: &str) -> Finder {
	Finder::aria_role(Role::Option, name)
}

fn key(tester: &mut WidgetTester, name: &str) -> Result<(), TestError> {
	tester.press_key(&field(), KeyPress::new(name))
}

fn state(picker: &Arc<Mutex<Picker>>) -> ComboBoxState {
	picker.lock().unwrap().state.clone()
}

/// The `aria-activedescendant` the field carries.
fn active_descendant(tester: &WidgetTester) -> Result<Option<String>, TestError> {
	Ok(tester
		.find(&field())?
		.props
		.aria()
		.extra
		.get("aria-activedescendant")
		.cloned())
}

/// The options the list shows, by name.
fn shown(tester: &WidgetTester) -> Vec<&'static str> {
	CATEGORIES
		.iter()
		.map(|(label, ..)| *label)
		.filter(|label| tester.find(&option(label)).is_ok())
		.collect()
}

#[test]
fn the_field_is_a_labelled_combobox_that_controls_its_list() -> Result<(), TestError> {
	with_picker(Setup::default(), |tester, _| {
		let field = tester.find(&field())?;
		assert_eq!(field.kind, NativeKind::TextInput);
		assert_eq!(field.props.id.as_deref(), Some("category"));
		assert_eq!(field.props.aria().labelled_by, ["category-label"]);
		assert_eq!(field.props.aria().expanded, Some(false));
		assert_eq!(field.props.aria().controls, ["category-listbox"]);
		assert_eq!(
			field
				.props
				.aria()
				.extra
				.get("aria-autocomplete")
				.map(String::as_str),
			Some("list")
		);
		// The browser's own suggestions would cover the list.
		assert_eq!(field.props.autocomplete.as_deref(), Some("off"));
		assert_eq!(active_descendant(tester)?, None);
		assert!(shown(tester).is_empty(), "a closed list shows nothing");
		Ok(())
	})?;

	Ok(())
}

#[test]
fn the_list_is_a_popover_hanging_from_the_field_that_leaves_focus_there() {
	let tree = built(ComboBoxState {
		text: String::new(),
		open: true,
		active: Some(1),
	});
	assert!(View().child(tree.clone()).validate().is_ok());

	let combobox = &tree.children[1];
	let input = &combobox.children[0];
	let popover = &combobox.children[1];
	let overlay = popover
		.props
		.overlay
		.as_ref()
		.expect("the list is an overlay");
	assert_eq!(popover.kind, NativeKind::Popover);
	assert_eq!(overlay.anchor.as_deref(), Some("category"));
	assert_eq!(overlay.placement, Placement::BelowStart);
	// Opening the list must not take focus out of the field.
	assert_eq!(overlay.initial_focus.as_deref(), Some("category"));
	assert_eq!(input.props.aria().expanded, Some(true));
	assert_eq!(
		input
			.props
			.aria()
			.extra
			.get("aria-activedescendant")
			.map(String::as_str),
		Some("category-option-1")
	);

	let list = &popover.children[0];
	assert_eq!(list.props.id.as_deref(), Some("category-listbox"));
	assert_eq!(list.props.aria().role, Some(Role::ListBox));
	assert_eq!(list.props.aria().labelled_by, ["category-label"]);
	assert_eq!(list.children.len(), CATEGORIES.len());

	for (index, (option, (label, detail, targetable))) in
		list.children.iter().zip(CATEGORIES).enumerate()
	{
		let id = format!("category-option-{index}");
		assert_eq!(option.props.id.as_deref(), Some(id.as_str()));
		assert_eq!(option.props.aria().role, Some(Role::Option));
		assert_eq!(option.props.accessibility_label.as_deref(), Some(label));
		assert_eq!(option.props.aria().description.as_deref(), Some(detail));
		// Options are reached with the arrow keys; focus stays in the field.
		assert_eq!(option.props.aria().tab_index, Some(-1));
		assert_eq!(
			option.props.enabled,
			(!targetable).then_some(false),
			"{label}"
		);
		assert_eq!(
			option.props.aria().selected,
			(index == 1).then_some(true),
			"only the active option is selected"
		);
	}
}

#[test]
fn typing_opens_the_list_filters_it_and_hands_the_text_to_the_app() -> Result<(), TestError> {
	let picker = with_picker(Setup::default(), |tester, picker| {
		tester.enter_text(&field(), "ING")?;

		assert_eq!(
			state(picker),
			ComboBoxState {
				text: "ING".to_owned(),
				open: true,
				active: None,
			}
		);
		assert_eq!(tester.find(&field())?.props.aria().expanded, Some(true));
		// Case is ignored, and the text can be anywhere in the label.
		assert_eq!(shown(tester), ["Billing", "Bookings", "Marketing"]);
		assert_eq!(active_descendant(tester)?, None);

		tester.enter_text(&field(), "bo")?;
		assert_eq!(shown(tester), ["Bookings"]);

		tester.enter_text(&field(), "")?;
		assert_eq!(shown(tester).len(), CATEGORIES.len(), "no text, no filter");
		Ok(())
	})?;

	assert_eq!(picker.lock().unwrap().typed, ["ING", "bo", ""]);
	Ok(())
}

#[test]
fn down_and_up_move_the_active_option_and_wrap() -> Result<(), TestError> {
	with_picker(Setup::default(), |tester, picker| {
		// Down opens the list on the first option.
		key(tester, "ArrowDown")?;
		assert!(state(picker).open);
		assert_eq!(state(picker).active, Some(0));
		assert_eq!(
			active_descendant(tester)?.as_deref(),
			Some("category-option-0")
		);
		assert_eq!(
			tester.find(&option("Billing"))?.props.aria().selected,
			Some(true)
		);
		assert_eq!(
			tester.find(&option("Bookings"))?.props.aria().selected,
			None
		);

		// A disabled option is on the way, and the last wraps to the first.
		for expected in [1, 2, 3, 0] {
			key(tester, "ArrowDown")?;
			assert_eq!(state(picker).active, Some(expected));
		}
		assert_eq!(
			active_descendant(tester)?.as_deref(),
			Some("category-option-0")
		);

		key(tester, "ArrowUp")?;
		assert_eq!(state(picker).active, Some(3));

		// Alt+Up closes the list and leaves the text alone.
		tester.press_key(&field(), KeyPress::new("ArrowUp").alt())?;
		assert_eq!(state(picker), ComboBoxState::default());
		assert_eq!(active_descendant(tester)?, None);
		assert!(shown(tester).is_empty(), "no option shows");

		// Up opens the list on the last option.
		key(tester, "ArrowUp")?;
		assert_eq!(state(picker).active, Some(3));
		key(tester, "Escape")?;

		// Alt+Down opens the list without making any option active.
		tester.press_key(&field(), KeyPress::new("ArrowDown").alt())?;
		assert_eq!(
			state(picker),
			ComboBoxState {
				text: String::new(),
				open: true,
				active: None,
			}
		);
		assert_eq!(shown(tester).len(), CATEGORIES.len());
		assert_eq!(active_descendant(tester)?, None);

		// Keys held with Ctrl or ⌘ belong to whatever else wants them.
		assert!(
			tester
				.press_key(&field(), KeyPress::new("ArrowDown").ctrl())
				.is_err()
		);
		assert!(
			tester
				.press_key(&field(), KeyPress::new("ArrowDown").meta())
				.is_err()
		);
		Ok(())
	})?;

	Ok(())
}

#[test]
fn the_arrows_step_through_the_options_the_filter_shows() -> Result<(), TestError> {
	with_picker(Setup::default(), |tester, picker| {
		tester.enter_text(&field(), "ing")?;

		// The active option is named by its place among every option, and
		// Legacy, hidden by the filter, is skipped.
		for expected in [0, 1, 3, 0] {
			key(tester, "ArrowDown")?;
			assert_eq!(state(picker).active, Some(expected));
		}

		// Typing again starts over with no option active.
		tester.enter_text(&field(), "ingx")?;
		assert_eq!(state(picker).active, None);
		Ok(())
	})?;

	Ok(())
}

#[test]
fn enter_picks_the_active_option_and_closes_the_list() -> Result<(), TestError> {
	let picker = with_picker(Setup::default(), |tester, picker| {
		key(tester, "ArrowDown")?;
		key(tester, "ArrowDown")?;
		key(tester, "Enter")?;

		assert_eq!(
			state(picker),
			ComboBoxState {
				text: "Bookings".to_owned(),
				open: false,
				active: None,
			}
		);
		assert_eq!(
			tester.find(&field())?.props.value.as_deref(),
			Some("Bookings")
		);
		assert!(shown(tester).is_empty(), "no option shows");

		// With the list closed, Enter is left to the page, such as a form
		// that submits on it.
		assert!(key(tester, "Enter").is_err());
		Ok(())
	})?;

	let picker = picker.lock().unwrap();
	assert_eq!(picker.picked, [ComboBoxPick::Option(1)]);
	assert!(picker.typed.is_empty(), "picking is not typing");
	Ok(())
}

#[test]
fn escape_closes_the_list_and_a_second_escape_clears_the_field() -> Result<(), TestError> {
	let picker = with_picker(Setup::default(), |tester, picker| {
		tester.enter_text(&field(), "bil")?;
		key(tester, "ArrowDown")?;

		key(tester, "Escape")?;
		assert_eq!(
			state(picker),
			ComboBoxState {
				text: "bil".to_owned(),
				open: false,
				active: None,
			}
		);

		key(tester, "Escape")?;
		assert_eq!(state(picker), ComboBoxState::default());
		assert_eq!(tester.find(&field())?.props.value.as_deref(), Some(""));

		// An empty, closed field leaves Escape to what is around it, such
		// as a dialog that closes on it.
		assert!(key(tester, "Escape").is_err());
		Ok(())
	})?;

	let picker = picker.lock().unwrap();
	assert_eq!(picker.typed, ["bil", ""], "clearing tells the app");
	assert!(picker.picked.is_empty(), "nothing was picked");
	Ok(())
}

#[test]
fn home_end_and_the_side_arrows_stay_in_the_text() -> Result<(), TestError> {
	with_picker(Setup::default(), |tester, picker| {
		tester.enter_text(&field(), "bo")?;

		for name in ["Home", "End", "ArrowLeft", "ArrowRight"] {
			key(tester, "ArrowDown")?;
			assert_eq!(state(picker).active, Some(1));

			// The field moves its caret: the key is left to it, and the
			// person is back in the text, with the list still open.
			assert!(key(tester, name).is_err(), "{name} is the field's");
			tester.pump();
			assert_eq!(state(picker).active, None, "{name}");
			assert!(state(picker).open, "{name}");
			assert_eq!(active_descendant(tester)?, None, "{name}");
		}
		Ok(())
	})?;

	Ok(())
}

#[test]
fn pressing_an_option_picks_it_and_keeps_focus_in_the_field() -> Result<(), TestError> {
	let picker = with_picker(Setup::default(), |tester, picker| {
		tester.press_key(&field(), KeyPress::new("ArrowDown").alt())?;
		assert_eq!(tester.find(&field())?.props.focus_request, None);

		tester.tap(&option("Marketing"))?;

		assert_eq!(
			state(picker),
			ComboBoxState {
				text: "Marketing".to_owned(),
				open: false,
				active: None,
			}
		);
		assert!(
			tester.find(&field())?.props.focus_request.is_some(),
			"a press on the list hands focus back to the field"
		);
		Ok(())
	})?;

	assert_eq!(picker.lock().unwrap().picked, [ComboBoxPick::Option(3)]);
	Ok(())
}

#[test]
fn a_disabled_option_is_shown_and_reached_but_never_picked() -> Result<(), TestError> {
	let picker = with_picker(Setup::default(), |tester, picker| {
		for _ in 0..3 {
			key(tester, "ArrowDown")?;
		}
		assert_eq!(state(picker).active, Some(2));
		let legacy = tester.find(&option("Legacy"))?;
		assert_eq!(legacy.props.enabled, Some(false));
		assert_eq!(
			legacy.props.aria().description.as_deref(),
			Some("Can't be targeted")
		);

		// Enter is taken, so nothing else acts on it, but picks nothing.
		key(tester, "Enter")?;
		assert!(state(picker).open);
		assert_eq!(state(picker).active, Some(2));

		assert!(tester.tap(&option("Legacy")).is_err());
		assert!(state(picker).open);

		// Typing its name exactly doesn't pick it either.
		tester.enter_text(&field(), "legacy")?;
		key(tester, "Enter")?;
		assert!(state(picker).open);
		Ok(())
	})?;

	assert!(
		picker.lock().unwrap().picked.is_empty(),
		"nothing was picked"
	);
	Ok(())
}

#[test]
fn typed_text_that_names_an_option_picks_that_option() -> Result<(), TestError> {
	for allow_custom in [false, true] {
		let setup = Setup {
			allow_custom,
			..Setup::default()
		};
		let picker = with_picker(setup, |tester, picker| {
			tester.enter_text(&field(), "marketing")?;
			key(tester, "Enter")?;

			assert_eq!(state(picker).text, "Marketing", "the label's own case");
			assert!(!state(picker).open);
			Ok(())
		})?;

		assert_eq!(
			picker.lock().unwrap().picked,
			[ComboBoxPick::Option(3)],
			"allow_custom: {allow_custom}"
		);
	}

	Ok(())
}

#[test]
fn text_that_matches_no_option_is_picked_only_when_custom_text_is_allowed() -> Result<(), TestError>
{
	let refused = with_picker(Setup::default(), |tester, picker| {
		tester.enter_text(&field(), "Support")?;
		// Taken, so a surrounding form doesn't submit a half-made choice.
		key(tester, "Enter")?;
		assert!(state(picker).open);
		assert_eq!(state(picker).text, "Support");
		Ok(())
	})?;
	assert!(
		refused.lock().unwrap().picked.is_empty(),
		"nothing was picked"
	);

	let setup = Setup {
		allow_custom: true,
		..Setup::default()
	};
	let allowed = with_picker(setup, |tester, picker| {
		tester.enter_text(&field(), "   ")?;
		key(tester, "Enter")?;
		assert!(state(picker).open, "blank text is no choice");

		tester.enter_text(&field(), "Support")?;
		key(tester, "Enter")?;
		assert_eq!(
			state(picker),
			ComboBoxState {
				text: "Support".to_owned(),
				open: false,
				active: None,
			}
		);
		Ok(())
	})?;
	assert_eq!(
		allowed.lock().unwrap().picked,
		[ComboBoxPick::Custom("Support".to_owned())]
	);

	Ok(())
}

#[test]
fn a_list_with_nothing_to_show_says_so() -> Result<(), TestError> {
	with_picker(Setup::default(), |tester, _| {
		tester.enter_text(&field(), "zzz")?;

		assert!(shown(tester).is_empty(), "no option shows");
		let region = tester.find(&Finder::aria_role(Role::Status, "No matches"))?;
		assert_eq!(region.props.id.as_deref(), Some("category-status"));
		assert!(tester.find(&Finder::text("Loading…")).is_err());
		Ok(())
	})?;

	Ok(())
}

/// What a screen reader hears from the region beside the field.
fn said(tester: &WidgetTester) -> String {
	let surface = tester.surface();
	let mut pending = vec![surface.root().expect("a screen")];

	while let Some(node) = pending.pop() {
		let props = surface.props(node);

		if props.id.as_deref() == Some("category-status") {
			return props.aria().live_text.clone().unwrap_or_default();
		}

		pending.extend(surface.children(node));
	}

	panic!("the region is always there")
}

#[test]
fn a_screen_reader_hears_what_the_list_shows() -> Result<(), TestError> {
	with_picker(Setup::default(), |tester, _| {
		assert_eq!(said(tester), "");

		tester.enter_text(&field(), "b")?;
		assert_eq!(said(tester), "Suggestions: 2");
		key(tester, "ArrowDown")?;
		assert_eq!(said(tester), "Billing, 1,204");
		key(tester, "ArrowDown")?;
		assert_eq!(said(tester), "Bookings, 88");
		tester.find(&Finder::label("Bookings"))?;

		tester.enter_text(&field(), "leg")?;
		key(tester, "ArrowDown")?;
		assert_eq!(said(tester), "Legacy, Can't be targeted, Unavailable");

		tester.enter_text(&field(), "zzz")?;
		assert_eq!(said(tester), "No matches");
		tester.find(&Finder::text("No matches"))?;
		key(tester, "Escape")?;
		assert_eq!(said(tester), "");
		Ok(())
	})?;

	Ok(())
}

#[test]
fn the_apps_own_words_are_said_and_shown() {
	let element = Owner::new().with(|| {
		provide_component_labels(|| ComponentLabels {
			suggestions: "Vorschläge".to_owned(),
			no_matches: "Keine Treffer".to_owned(),
			..ComponentLabels::default()
		});
		let screen = ScreenState::new();
		screen.provide();
		screen.build(|| {
			let list = |text: &str| {
				let state = ComboBoxState {
					text: text.to_owned(),
					open: true,
					active: None,
				};
				ComboBox::new("city", state).option(ComboBoxOption::new("Köln"))
			};

			View()
				.child(list("k").into())
				.child(list("x").into())
				.child(list("x").empty_text("Nichts").into())
		})
	});
	let said = |index: usize| element.children[index].children[2].text_content();
	let shown = |index: usize| element.children[index].children[1].text_content();

	assert_eq!(said(0), "Vorschläge: 1");
	assert_eq!(
		(said(1), shown(1)),
		("Keine Treffer".into(), "Keine Treffer".into())
	);
	assert_eq!((said(2), shown(2)), ("Nichts".into(), "Nichts".into()));
}

#[test]
fn a_loading_list_is_busy_and_says_so() -> Result<(), TestError> {
	let setup = Setup {
		loading: true,
		..Setup::default()
	};

	with_picker(setup, |tester, _| {
		// The options it has so far still show.
		key(tester, "ArrowDown")?;
		let list = tester.find(&Finder::aria_role(Role::ListBox, "Category"))?;
		assert_eq!(list.props.aria().busy, Some(true));
		assert_eq!(shown(tester).len(), CATEGORIES.len());
		tester.find(&Finder::text("Loading…"))?;

		tester.enter_text(&field(), "zzz")?;
		tester.find(&Finder::aria_role(Role::Status, "Loading…"))?;
		assert!(
			tester.find(&Finder::text("No matches")).is_err(),
			"it can't say nothing matches before the options arrive"
		);
		Ok(())
	})?;

	with_picker(Setup::default(), |tester, _| {
		key(tester, "ArrowDown")?;
		let list = tester.find(&Finder::aria_role(Role::ListBox, "Category"))?;
		assert_eq!(list.props.aria().busy, None);
		Ok(())
	})?;

	Ok(())
}

#[test]
fn a_list_filtered_by_the_app_shows_every_option_it_is_given() -> Result<(), TestError> {
	let setup = Setup {
		unfiltered: true,
		..Setup::default()
	};

	with_picker(setup, |tester, _| {
		tester.enter_text(&field(), "zzz")?;
		assert_eq!(shown(tester).len(), CATEGORIES.len());
		Ok(())
	})?;

	Ok(())
}

#[test]
fn tab_closes_the_list_and_moves_on() -> Result<(), TestError> {
	with_picker(Setup::default(), |tester, picker| {
		key(tester, "ArrowDown")?;

		// Focus moves on as usual: the key is the platform's.
		assert!(key(tester, "Tab").is_err());
		assert!(!state(picker).open);
		assert_eq!(state(picker).active, None);
		Ok(())
	})?;

	Ok(())
}

#[test]
#[should_panic(expected = "the field's id `topic` is not the combobox's id `category`")]
fn a_field_for_another_input_is_refused() {
	let _ = Element::from(
		ComboBox::new("category", ComboBoxState::default()).field(Field::new("topic", "Topic")),
	);
}
