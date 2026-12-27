//! Whole-session tests: scripted input through the host loop, asserted
//! against recorded frames.

use std::sync::Arc;
use std::sync::Mutex;

use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::Keyboard;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeEventSlot;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::Button;
use leptoskit_native::components::Checkbox;
use leptoskit_native::components::NumberInput;
use leptoskit_native::components::Radio;
use leptoskit_native::components::RadioGroup;
use leptoskit_native::components::ScrollView;
use leptoskit_native::components::Slider;
use leptoskit_native::components::SliderState;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextArea;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::helpers::Column;
use leptoskit_tui::Exit;
use leptoskit_tui::Key;
use leptoskit_tui::KeyCode;
use leptoskit_tui::Mouse;
use leptoskit_tui::SourceEvent;
use leptoskit_tui::TuiBackend;
use leptoskit_tui::TuiHost;
use leptoskit_tui::TuiOptions;
use leptoskit_tui::testing::Recorder;
use leptoskit_tui::testing::Scripted;

fn shared<T>(value: T) -> Arc<Mutex<T>> {
	Arc::new(Mutex::new(value))
}

fn plain(code: KeyCode) -> SourceEvent {
	SourceEvent::Key(Key::plain(code))
}

fn char(key: char) -> SourceEvent {
	SourceEvent::Key(Key::plain(KeyCode::Char(key)))
}

/// Whether the bracketed button label on `row` draws reversed, as the focused
/// control does. A column stretches its buttons across the terminal, so the
/// label sits wherever centring puts it.
fn label_is_focused(frame: &leptoskit_tui::Buffer, row: u16) -> bool {
	let line = &frame.to_plain_lines()[usize::from(row)];
	let column = line.find('[').expect("a button label on the row");
	let column = u16::try_from(line[..column].chars().count()).expect("a terminal column");
	frame.cell(column, row).expect("a cell").attrs.reverse()
}

/// Runs a screen through a scripted session at a terminal size.
fn session(
	screen: impl FnMut() -> Element + 'static,
	events: Vec<SourceEvent>,
	cols: u16,
	rows: u16,
) -> Recorder {
	let mut surface = NativeSurface::new(TuiBackend::new());
	let mut app = leptoskit_tui::testing::surface_app(&mut surface, screen);
	let mut source = Scripted::new(events);
	let mut sink = Recorder::new(cols, rows);

	let exit = TuiHost::new(TuiOptions::default())
		.run(&mut *app, &mut source, &mut sink)
		.expect("session runs");

	assert_eq!(exit, Exit::SourceEnded);
	sink
}

#[test]
fn tab_moves_focus_through_the_ring() {
	let sink = session(
		|| {
			Column()
				.child(Button("One"))
				.child(Button("Two"))
				.child(Text("plain"))
		},
		vec![plain(KeyCode::Tab), plain(KeyCode::Tab)],
		24,
		4,
	);

	// The text label is not focusable; two tabs land on the second button.
	let frame = sink.frames.last().unwrap();
	assert!(label_is_focused(frame, 1));
	assert!(!label_is_focused(frame, 0));
}

#[test]
fn backtab_from_nothing_lands_on_the_last_focusable() {
	let sink = session(
		|| Column().child(Button("One")).child(Button("Two")),
		vec![plain(KeyCode::BackTab)],
		24,
		4,
	);

	let frame = sink.frames.last().unwrap();
	assert!(label_is_focused(frame, 1));
	assert!(!label_is_focused(frame, 0));
}

#[test]
fn enter_presses_the_focused_button_and_re_renders() {
	let count = shared(0u32);
	let screen = {
		let count = Arc::clone(&count);
		move || {
			let current = *count.lock().unwrap();
			Column().child(Button(format!("Pressed {current}")).on_press({
				let count = Arc::clone(&count);
				move || *count.lock().unwrap() += 1
			}))
		}
	};

	let sink = session(
		screen,
		vec![plain(KeyCode::Tab), plain(KeyCode::Enter)],
		24,
		2,
	);

	assert_eq!(*count.lock().unwrap(), 1);
	assert!(sink.lines()[0].contains("Pressed 1"));
}

#[test]
fn space_toggles_checkboxes() {
	let checked = shared(false);
	let screen = {
		let checked = Arc::clone(&checked);
		move || {
			let state = *checked.lock().unwrap();
			Column()
				.child(Checkbox(state).on_toggle({
					let checked = Arc::clone(&checked);
					move |next: bool| *checked.lock().unwrap() = next
				}))
				.child(Text(if state { "on" } else { "off" }))
		}
	};

	let sink = session(
		screen,
		vec![plain(KeyCode::Tab), plain(KeyCode::Char(' '))],
		16,
		3,
	);

	assert!(*checked.lock().unwrap());
	assert!(sink.lines()[1].contains("on"));
}

#[test]
fn typing_edits_fields_and_enter_submits() {
	let value = shared(String::new());
	let submitted = shared(String::new());

	let screen = {
		let value = Arc::clone(&value);
		let submitted = Arc::clone(&submitted);
		move || {
			let current = value.lock().unwrap().clone();
			let sent = submitted.lock().unwrap().clone();
			Column()
				.child(
					TextInput()
						.placeholder("Name")
						.accessibility_label("Name")
						.value(current)
						.on_change({
							let value = Arc::clone(&value);
							move |next: &str| *value.lock().unwrap() = next.to_owned()
						})
						.on(NativeEventSlot::Submit, {
							let submitted = Arc::clone(&submitted);
							move |event: &NativeEvent| {
								if let NativeEvent::Submit { value } = event {
									*submitted.lock().unwrap() = value.clone();
								}

								EventOutcome::Handled
							}
						})
						.class("w-16"),
				)
				.child(Text(if sent.is_empty() { "-" } else { &sent }))
		}
	};

	let sink = session(
		screen,
		vec![
			plain(KeyCode::Tab),
			char('h'),
			char('i'),
			plain(KeyCode::Backspace),
			char('!'),
			plain(KeyCode::Enter),
		],
		24,
		4,
	);

	assert_eq!(value.lock().unwrap().as_str(), "h!");
	assert_eq!(submitted.lock().unwrap().as_str(), "h!");
	assert!(sink.lines()[0].starts_with("h!"));
}

/// The app hears each letter without giving the field a value, so the letters
/// stay when it shows something else, and go when it takes a value away.
#[test]
fn a_field_without_a_value_keeps_what_the_person_typed() {
	let heard = shared(String::new());
	let screen = {
		let heard = Arc::clone(&heard);
		move || {
			let length = heard.lock().unwrap().len();
			let field = TextInput()
				.accessibility_label("Name")
				.on_change({
					let heard = Arc::clone(&heard);
					move |next: &str| *heard.lock().unwrap() = next.to_owned()
				})
				.class("w-10");

			Column()
				.child(if length == 3 {
					field.value("Ada")
				} else {
					field
				})
				.child(Text(format!("{length} letters")))
		}
	};
	let typed = |letters: &str| {
		let mut events = vec![plain(KeyCode::Tab)];
		events.extend(letters.chars().map(char));
		events
	};

	let sink = session(screen.clone(), typed("hi"), 16, 3);
	assert_eq!(heard.lock().unwrap().as_str(), "hi");
	assert!(sink.lines()[0].starts_with("hi"), "{:?}", sink.lines());

	// The third letter brings the app's own value, the fourth takes it away.
	heard.lock().unwrap().clear();
	let sink = session(screen, typed("hi!?"), 16, 3);
	assert_eq!(heard.lock().unwrap().as_str(), "Ada?");
	assert!(!sink.lines()[0].contains("Ada"), "{:?}", sink.lines());
}

#[test]
fn a_number_field_takes_typed_numbers_and_steps_from_them() {
	let amount = shared(String::new());
	let field = |controlled: bool| {
		let amount = Arc::clone(&amount);
		move || {
			let field = NumberInput()
				.accessibility_label("Amount")
				.on_change({
					let amount = Arc::clone(&amount);
					move |next: &str| *amount.lock().unwrap() = next.to_owned()
				})
				.class("w-10");

			if controlled {
				field.value(amount.lock().unwrap().clone())
			} else {
				field
			}
		}
	};

	for controlled in [true, false] {
		amount.lock().unwrap().clear();
		// Letters are refused; so is a space.
		let mut events = vec![plain(KeyCode::Tab)];
		events.extend("-1a 2".chars().map(char));
		events.extend([plain(KeyCode::Up), plain(KeyCode::Up)]);
		let sink = session(field(controlled), events, 16, 2);

		assert_eq!(amount.lock().unwrap().as_str(), "-10");
		assert!(sink.lines()[0].starts_with("-10"), "{:?}", sink.lines());
	}
}

#[test]
fn caret_moves_within_the_draft() {
	let value = shared("ab".to_owned());
	let screen = {
		let value = Arc::clone(&value);
		move || {
			let current = value.lock().unwrap().clone();
			TextInput()
				.placeholder("Edit")
				.accessibility_label("Edit")
				.value(current)
				.on_change({
					let value = Arc::clone(&value);
					move |next: &str| *value.lock().unwrap() = next.to_owned()
				})
				.class("w-10")
		}
	};

	// Left moves the caret before "b"; "x" lands between them.
	let sink = session(
		screen,
		vec![plain(KeyCode::Tab), plain(KeyCode::Left), char('x')],
		16,
		2,
	);

	assert_eq!(value.lock().unwrap().as_str(), "axb");
	assert!(sink.lines()[0].starts_with("axb"));
}

#[test]
fn the_caret_stays_at_what_is_typed_when_the_application_rewrites_it() {
	let digits = shared(String::new());
	let screen = {
		let digits = Arc::clone(&digits);
		move || {
			// The application groups the digits it is given.
			let mut grouped = digits.lock().unwrap().clone();

			if let Some(thousands) = grouped.len().checked_sub(3).filter(|at| *at > 0) {
				grouped.insert(thousands, ',');
			}

			TextInput()
				.accessibility_label("Amount")
				.value(grouped)
				.on_change({
					let digits = Arc::clone(&digits);
					move |next: &str| *digits.lock().unwrap() = next.replace(',', "")
				})
				.class("w-20")
		}
	};
	let mut events = vec![plain(KeyCode::Tab)];
	events.extend("12345".chars().map(char));
	// Between "3" and "4", where a letter pushes the comma along.
	events.extend([
		plain(KeyCode::Left),
		plain(KeyCode::Left),
		char('0'),
		char('9'),
	]);
	let sink = session(screen, events, 16, 2);

	assert_eq!(digits.lock().unwrap().as_str(), "1230945");
	assert!(
		sink.lines()[0].starts_with("1230,945"),
		"{:?}",
		sink.lines()
	);
}

#[test]
fn an_application_rewrite_replaces_the_draft() {
	let value = shared(String::new());
	let screen = {
		let value = Arc::clone(&value);
		move || {
			// The application uppercases whatever it is given.
			let current = value.lock().unwrap().to_uppercase();
			TextInput()
				.placeholder("Caps")
				.accessibility_label("Caps")
				.value(current)
				.on_change({
					let value = Arc::clone(&value);
					move |next: &str| *value.lock().unwrap() = next.to_owned()
				})
				.class("w-10")
		}
	};

	let sink = session(screen, vec![plain(KeyCode::Tab), char('a')], 16, 2);

	// The application keeps the raw draft but renders it uppercased.
	assert_eq!(value.lock().unwrap().as_str(), "a");
	assert!(sink.lines()[0].starts_with('A'));
}

/// A date or time field the application keeps in `value`.
fn date_screen(
	value: &Arc<Mutex<String>>,
	keyboard: Keyboard,
) -> impl FnMut() -> Element + 'static {
	let value = Arc::clone(value);

	move || {
		let current = value.lock().unwrap().clone();
		TextInput()
			.keyboard(keyboard)
			.min("2026-12-02T09:00")
			.accessibility_label("When")
			.value(current)
			.on_change({
				let value = Arc::clone(&value);
				move |next: &str| next.clone_into(&mut value.lock().unwrap())
			})
			.class("w-20")
	}
}

#[test]
fn an_empty_date_field_shows_its_format() {
	let value = shared(String::new());
	let sink = session(date_screen(&value, Keyboard::DateTime), Vec::new(), 24, 2);

	assert!(
		sink.lines()[0].starts_with("YYYY-MM-DDTHH:MM"),
		"{:?}",
		sink.lines()
	);
}

#[test]
fn a_date_field_takes_only_the_characters_and_length_of_its_format() {
	let value = shared(String::new());
	let mut events = vec![plain(KeyCode::Tab)];
	// Letters, spaces and slashes are refused; so is a character past the
	// format's sixteen.
	events.extend("2026-12-24xT18:30 /7".chars().map(char));
	let sink = session(date_screen(&value, Keyboard::DateTime), events, 24, 2);

	assert_eq!(value.lock().unwrap().as_str(), "2026-12-24T18:30");
	assert!(sink.lines()[0].starts_with("2026-12-24T18:30"));
	assert_eq!(
		Keyboard::DateTime.check(&value.lock().unwrap(), Some("2026-12-02T09:00"), None),
		Ok(())
	);
}

#[test]
fn a_date_and_a_time_field_refuse_each_others_separators() {
	let date = shared(String::new());
	let mut events = vec![plain(KeyCode::Tab)];
	events.extend("2026:12-02T".chars().map(char));
	session(date_screen(&date, Keyboard::Date), events, 24, 2);
	assert_eq!(date.lock().unwrap().as_str(), "202612-02");

	let time = shared(String::new());
	let mut events = vec![plain(KeyCode::Tab)];
	events.extend("09-:30:5".chars().map(char));
	session(date_screen(&time, Keyboard::Time), events, 24, 2);
	assert_eq!(time.lock().unwrap().as_str(), "09:30");
}

#[test]
fn a_date_value_the_app_sets_round_trips_through_an_edit() {
	let value = shared("2026-12-24T18:30".to_owned());
	let sink = session(
		date_screen(&value, Keyboard::DateTime),
		vec![
			plain(KeyCode::Tab),
			plain(KeyCode::End),
			plain(KeyCode::Backspace),
			char('5'),
		],
		24,
		2,
	);

	assert_eq!(value.lock().unwrap().as_str(), "2026-12-24T18:35");
	assert!(sink.lines()[0].starts_with("2026-12-24T18:35"));
}

fn area_screen(
	value: &Arc<Mutex<String>>,
	submitted: &Arc<Mutex<bool>>,
	max_length: Option<usize>,
) -> impl FnMut() -> Element + 'static {
	let value = Arc::clone(value);
	let submitted = Arc::clone(submitted);

	move || {
		let current = value.lock().unwrap().clone();
		let mut area = TextArea()
			.placeholder("Note")
			.accessibility_label("Note")
			.value(current)
			.on_change({
				let value = Arc::clone(&value);
				move |next: &str| next.clone_into(&mut value.lock().unwrap())
			})
			.on(NativeEventSlot::Submit, {
				let submitted = Arc::clone(&submitted);
				move |_: &NativeEvent| {
					*submitted.lock().unwrap() = true;

					EventOutcome::Handled
				}
			})
			.class("w-20 h-12");

		if let Some(max_length) = max_length {
			area = area.max_length(max_length);
		}

		area
	}
}

#[test]
fn enter_adds_a_line_to_a_text_area_and_never_submits() {
	let value = shared(String::new());
	let submitted = shared(false);
	let sink = session(
		area_screen(&value, &submitted, None),
		vec![
			plain(KeyCode::Tab),
			char('a'),
			char('b'),
			plain(KeyCode::Enter),
			char('c'),
		],
		16,
		4,
	);

	assert_eq!(value.lock().unwrap().as_str(), "ab\nc");
	assert!(!*submitted.lock().unwrap());
	let lines = sink.lines();
	assert!(lines[0].starts_with("ab"));
	assert!(lines[1].starts_with('c'));
	// The caret follows the text onto the second line.
	assert_eq!(sink.frames.last().unwrap().cursor(), Some((1, 1)));
}

#[test]
fn arrows_home_and_end_move_between_a_text_areas_lines() {
	let value = shared("abc\nde".to_owned());
	let submitted = shared(false);
	// The caret starts at the end. Up keeps column 2 on the first line,
	// Home goes to its start, Down returns to the second line's start, and
	// End to its end.
	let sink = session(
		area_screen(&value, &submitted, None),
		vec![
			plain(KeyCode::Tab),
			plain(KeyCode::Up),
			char('1'),
			plain(KeyCode::Home),
			char('2'),
			plain(KeyCode::Down),
			char('3'),
			plain(KeyCode::End),
			char('4'),
		],
		16,
		4,
	);

	assert_eq!(value.lock().unwrap().as_str(), "2ab1c\nd3e4");
	assert_eq!(sink.frames.last().unwrap().cursor(), Some((4, 1)));
}

#[test]
fn a_text_area_wraps_long_lines_and_scrolls_to_the_caret() {
	let value = shared(String::new());
	let submitted = shared(false);
	let mut events = vec![plain(KeyCode::Tab)];

	for line in ['a', 'b', 'c', 'd'] {
		events.push(char(line));
		events.push(plain(KeyCode::Enter));
	}

	events.extend("hello world".chars().map(char));

	let sink = session(area_screen(&value, &submitted, None), events, 16, 4);

	assert_eq!(value.lock().unwrap().as_str(), "a\nb\nc\nd\nhello world");
	// Ten columns wrap "hello world" onto two lines; three rows show the
	// last three wrapped lines, with the caret on the bottom one.
	let lines = sink.lines();
	assert!(lines[0].starts_with('d'));
	assert!(lines[1].starts_with("hello"));
	assert!(lines[2].starts_with("world"));
	assert_eq!(sink.frames.last().unwrap().cursor(), Some((5, 2)));
}

#[test]
fn a_text_area_refuses_typing_past_its_max_length() {
	let value = shared(String::new());
	let submitted = shared(false);
	let sink = session(
		area_screen(&value, &submitted, Some(3)),
		vec![
			plain(KeyCode::Tab),
			char('a'),
			plain(KeyCode::Enter),
			char('b'),
			char('c'),
			plain(KeyCode::Enter),
		],
		16,
		4,
	);

	assert_eq!(value.lock().unwrap().as_str(), "a\nb");
	assert!(sink.lines()[1].starts_with('b'));
}

#[test]
fn a_click_places_a_text_areas_caret_on_the_clicked_line() {
	let value = shared("abc\ndef".to_owned());
	let submitted = shared(false);
	let sink = session(
		area_screen(&value, &submitted, None),
		vec![
			SourceEvent::Mouse(Mouse::Click { col: 1, row: 0 }),
			char('x'),
		],
		16,
		4,
	);

	assert_eq!(value.lock().unwrap().as_str(), "axbc\ndef");
	assert_eq!(sink.frames.last().unwrap().cursor(), Some((2, 0)));
}

fn slider_screen(value: &Arc<Mutex<f64>>) -> impl FnMut() -> Element + 'static {
	let value = Arc::clone(value);
	move || {
		let current = *value.lock().unwrap();
		Slider(SliderState::new(0.0, 10.0, current, Some(1.0)).unwrap()).on_value_change({
			let value = Arc::clone(&value);
			move |next: f64| *value.lock().unwrap() = next
		})
	}
}

#[test]
fn arrows_step_sliders_and_home_goes_to_the_minimum() {
	let stepped = shared(0.0f64);
	let sink = session(
		slider_screen(&stepped),
		vec![plain(KeyCode::Tab), plain(KeyCode::Right)],
		24,
		2,
	);
	assert!((*stepped.lock().unwrap() - 1.0).abs() < f64::EPSILON);
	assert_ne!(sink.frames[0], sink.frames[1]);

	let homed = shared(0.0f64);
	let sink = session(
		slider_screen(&homed),
		vec![
			plain(KeyCode::Tab),
			plain(KeyCode::Right),
			plain(KeyCode::Right),
			plain(KeyCode::Home),
		],
		24,
		2,
	);
	assert!((*homed.lock().unwrap() - 0.0).abs() < f64::EPSILON);
	assert!(sink.lines()[0].starts_with("●"));
}

#[test]
fn radio_arrows_walk_the_group_and_enter_selects() {
	let group = RadioGroup::new("speed").unwrap();
	let selected = shared("slow".to_owned());

	fn option(
		group: &RadioGroup,
		name: &'static str,
		checked: bool,
		selected: &Arc<Mutex<String>>,
	) -> Element {
		Radio(group.clone(), checked)
			.accessibility_label(name)
			.on_toggle({
				let selected = Arc::clone(selected);
				move |on: bool| {
					if on {
						*selected.lock().unwrap() = name.to_owned();
					}
				}
			})
	}

	let screen = {
		let selected = Arc::clone(&selected);
		move || {
			let current = selected.lock().unwrap().clone();
			let slow = current == "slow";
			let fast = current == "fast";
			Column()
				.child(option(&group, "slow", slow, &selected))
				.child(option(&group, "fast", fast, &selected))
				.child(Text(current))
		}
	};

	let sink = session(
		screen,
		vec![
			plain(KeyCode::Tab),
			plain(KeyCode::Down),
			plain(KeyCode::Enter),
		],
		16,
		4,
	);

	assert_eq!(selected.lock().unwrap().as_str(), "fast");
	assert!(sink.lines().join("\n").contains("fast"));
}

#[test]
fn clicks_focus_and_press_at_cell_coordinates() {
	let count = shared(0u32);
	let screen = {
		let count = Arc::clone(&count);
		move || {
			Button("Go").on_press({
				let count = Arc::clone(&count);
				move || *count.lock().unwrap() += 1
			})
		}
	};

	let sink = session(
		screen,
		vec![SourceEvent::Mouse(Mouse::Click { col: 2, row: 0 })],
		16,
		2,
	);

	assert_eq!(*count.lock().unwrap(), 1);
	assert!(sink.lines()[0].contains("Go"));
}

#[test]
fn the_wheel_scrolls_the_scrollview_under_the_pointer() {
	let offset = shared((0.0f32, 0.0f32));
	let screen = {
		let offset = Arc::clone(&offset);
		move || {
			ScrollView()
				.class("w-20 h-8")
				.on(NativeEventSlot::Scroll, {
					let offset = Arc::clone(&offset);
					move |event: &NativeEvent| {
						if let NativeEvent::Scroll { offset_x, offset_y } = event {
							*offset.lock().unwrap() = (*offset_x, *offset_y);
						}

						EventOutcome::Handled
					}
				})
				.child(
					Column()
						.child(Text("one"))
						.child(Text("two"))
						.child(Text("three"))
						.child(Text("four")),
				)
		}
	};

	let sink = session(
		screen,
		vec![SourceEvent::Mouse(Mouse::ScrollDown { col: 1, row: 0 })],
		20,
		3,
	);

	// Three rows of wheel travel clamp to the content's one hidden row.
	assert!((offset.lock().unwrap().1 - 32.0).abs() < f32::EPSILON);
	assert!(sink.lines()[0].trim_end().contains("three"));
}

/// The lines on screen after `events`, in a terminal of four rows. The page
/// has six buttons, and then a page of its own that shows two of three lines.
fn page_of_buttons(events: Vec<SourceEvent>) -> Vec<String> {
	let button = |name| Button(name).class("h-4 shrink-0");
	let screen = move || {
		ScrollView().class("w-full h-[64px]").children([
			Column()
				.class("shrink-0")
				.children(["One", "Two", "Three", "Four", "Five", "Six"].map(button)),
			ScrollView()
				.class("w-full h-[32px] shrink-0")
				.child(Column().children([Text("Seven"), button("Eight"), button("Nine")])),
		])
	};

	session(screen, events, 20, 4)
		.lines()
		.iter()
		.map(|line| line.trim_matches([' ', '[', ']']).to_owned())
		.collect()
}

#[test]
fn a_page_scrolls_to_the_control_with_focus() {
	let tabs = |count| vec![plain(KeyCode::Tab); count];
	let back = |count| [tabs(10), vec![plain(KeyCode::BackTab); count]].concat();

	// The page itself is the first stop.
	assert_eq!(page_of_buttons(tabs(5)), ["One", "Two", "Three", "Four"]);
	assert_eq!(page_of_buttons(tabs(6)), ["Two", "Three", "Four", "Five"]);
	// Both pages scroll for the last button.
	assert_eq!(page_of_buttons(tabs(10)), ["Five", "Six", "Eight", "Nine"]);
	// On the way back, the page stays until a button is above it.
	assert_eq!(page_of_buttons(back(4)), ["Five", "Six", "Eight", "Nine"]);
	assert_eq!(page_of_buttons(back(5)), ["Four", "Five", "Six", "Eight"]);
}

#[test]
fn a_page_scrolls_to_a_heading_the_app_sends_the_reader_to() {
	let asked = shared(None::<u64>);
	let screen = move || {
		let request = *asked.lock().unwrap();
		let ask = {
			let asked = Arc::clone(&asked);
			move || *asked.lock().unwrap() = Some(1)
		};

		ScrollView().class("w-full h-[32px]").children([
			Button("Search").class("h-4 shrink-0").on_press(ask),
			Text("3 found").class("shrink-0"),
			Text("Results")
				.class("shrink-0")
				.with_props(|props| props.focus_request = request),
		])
	};
	let events = [KeyCode::Tab, KeyCode::Tab, KeyCode::Enter].map(plain);
	let sink = session(screen, events.to_vec(), 20, 2);

	assert_eq!(sink.lines()[1].trim_end(), "Results");
}

#[test]
fn a_click_leaves_the_page_where_it_is() {
	let wheel = SourceEvent::Mouse(Mouse::ScrollDown { col: 1, row: 0 });
	let lines = ["Four", "Five", "Six", "Seven"];
	assert_eq!(page_of_buttons(vec![wheel.clone()]), lines);

	// This gives focus to the page inside, which has a line below the screen.
	let click = SourceEvent::Mouse(Mouse::Click { col: 1, row: 3 });
	assert_eq!(page_of_buttons(vec![wheel, click]), lines);
}

#[test]
fn the_exit_key_stops_the_loop() {
	let mut surface = NativeSurface::new(TuiBackend::new());
	let mut app = leptoskit_tui::testing::surface_app(&mut surface, || Text("bye"));
	let mut source = Scripted::new(vec![SourceEvent::Key(Key::controlled(KeyCode::Char('c')))]);
	let mut sink = Recorder::new(20, 2);

	let exit = TuiHost::new(TuiOptions::default())
		.run(&mut *app, &mut source, &mut sink)
		.unwrap();

	assert_eq!(exit, Exit::ExitKey);
	assert_eq!(sink.frames.len(), 1);
}

#[test]
fn resize_relayouts_the_committed_tree() {
	let sink = session(
		|| Text("0123456789"),
		vec![SourceEvent::Resize(4, 1)],
		10,
		1,
	);

	// The 10-character label wraps into the 4-column terminal.
	assert_eq!(sink.lines()[0], "0123");
}

#[test]
fn disabled_buttons_neither_focus_nor_press() {
	let count = shared(0u32);
	let screen = {
		let count = Arc::clone(&count);
		move || {
			Button("Dead")
				.on_press({
					let count = Arc::clone(&count);
					move || *count.lock().unwrap() += 1
				})
				.with_props(|props| props.enabled = Some(false))
		}
	};

	let sink = session(
		screen,
		vec![plain(KeyCode::Tab), plain(KeyCode::Enter)],
		16,
		2,
	);

	assert_eq!(*count.lock().unwrap(), 0);
	let frame = sink.frames.last().unwrap();
	assert!(!frame.cell(1, 0).unwrap().attrs.reverse());
}

#[test]
fn screens_without_focusables_absorb_keys_quietly() {
	let sink = session(
		|| Column().child(Text("still")),
		vec![plain(KeyCode::Tab), plain(KeyCode::Enter), char('x')],
		16,
		2,
	);

	assert!(sink.lines()[0].contains("still"));
}

/// A menu whose first button asks for focus on the third, as a handler does
/// with `FocusRequest::request`.
fn focus_request_session(events: Vec<SourceEvent>) -> Recorder {
	let asked = shared(None::<u64>);

	session(
		move || {
			let request = *asked.lock().unwrap();

			Column()
				.child(Button("One").on_press({
					let asked = Arc::clone(&asked);
					move || *asked.lock().unwrap() = Some(1)
				}))
				.child(Button("Two"))
				.child(Button("Three").with_props(|props| props.focus_request = request))
		},
		events,
		24,
		4,
	)
}

#[test]
fn a_focus_request_moves_focus_to_its_widget() {
	let sink = focus_request_session(vec![plain(KeyCode::Tab), plain(KeyCode::Enter)]);

	let frame = sink.frames.last().unwrap();
	assert!(label_is_focused(frame, 2));
	assert!(!label_is_focused(frame, 0));
}

#[test]
fn a_focus_request_lets_the_person_move_on() {
	let sink = focus_request_session(vec![
		plain(KeyCode::Tab),
		plain(KeyCode::Enter),
		plain(KeyCode::BackTab),
		// Pressing the second button rebuilds the screen with the request
		// still in place.
		plain(KeyCode::Enter),
	]);

	let frame = sink.frames.last().unwrap();
	assert!(label_is_focused(frame, 1));
	assert!(!label_is_focused(frame, 2));
}
