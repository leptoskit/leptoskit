//! `/fields`: things to fill in.

use leptoskit::aria::ComboBox;
use leptoskit::aria::ComboBoxOption;
use leptoskit::aria::ComboBoxState;
use leptoskit::aria::Field;
use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::components::BUTTON;
use crate::components::FIELD;
use crate::components::last_action;
use crate::components::page;
use crate::components::section;

/// Names the route `Fields`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Fields;

fn labelled(id: &str, label: &str, input: Element) -> Element {
	let field = Field::new(id, label);
	View()
		.class("gap-1")
		.child(field.label_element())
		.child(field.wire(input))
}

/// Every control that takes text or a value.
#[component]
pub fn Page() -> Element {
	let last = last_action();
	let email = remember(String::new);
	let refused = remember(|| false);
	let secret = remember(String::new);
	let notes = remember(String::new);
	let seats = remember(|| "2".to_owned());
	let country = remember(String::new);
	let color = remember(|| "#2563eb".to_owned());
	let day = remember(|| "2026-12-24".to_owned());
	let time = remember(|| "09:30".to_owned());
	let file = remember(String::new);
	let city = remember(ComboBoxState::default);
	let to_email = FocusRequest::new();

	let mut address = Field::new("email", "Email").help("We only use it to answer you");
	if refused.get() {
		address = address.error("Enter an email address with an @");
	}
	let mut email_part = View().class("gap-1").child(address.label_element()).child(
		address.wire(
			TextInput()
				.required(true)
				.placeholder("name@example.com")
				.value(email.get())
				.class(FIELD)
				.focus_on(to_email)
				.on_change(move |text| email.set(text.to_owned())),
		),
	);
	if let Some(help) = address.help_element() {
		email_part = email_part.child(help);
	}
	if let Some(error) = address.error_element() {
		email_part = email_part.child(error.class("text-rose-700"));
	}

	let places = Field::new("city", "City");
	let cities = ComboBox::new("city", city.get())
		.field(places.clone())
		.option(ComboBoxOption::new("Bergen"))
		.option(ComboBoxOption::new("Bodø"))
		.option(ComboBoxOption::new("Oslo").detail("Capital"))
		.option(
			ComboBoxOption::new("Atlantis")
				.detail("Under water")
				.disabled(true),
		)
		.list_class("bg-white border border-slate-400 rounded-lg")
		.option_class("px-3 py-3")
		.active_class("bg-sky-100")
		.on_change(move |next| city.set(next))
		.on_pick(move |pick| last.set(format!("city {pick:?}")));

	page(
		"Filling in",
		last,
		[
			email_part,
			Button("Send").class(BUTTON).on_press(move || {
				let wrong = !email.get_untracked().contains('@');
				refused.set(wrong);
				last.set(if wrong {
					"refused".to_owned()
				} else {
					"sent".to_owned()
				});
				if wrong {
					to_email.request();
				}
			}),
			labelled(
				"secret",
				"Password",
				PasswordInput()
					.value(secret.get())
					.class(FIELD)
					.on_change(move |text| secret.set(text.to_owned())),
			),
			labelled(
				"notes",
				"Notes",
				TextArea()
					.value(notes.get())
					.placeholder("Anything else?")
					.class(
						"rounded-lg border border-slate-500 bg-white p-3 h-24 w-full text-slate-900",
					)
					.on_change(move |text| notes.set(text.to_owned())),
			),
			section("Pickers"),
			labelled(
				"seats",
				"Seats",
				NumberInput()
					.min("1")
					.max("9")
					.step("1")
					.value(seats.get())
					.class(FIELD)
					.on_change(move |text| {
						seats.set(text.to_owned());
						last.set(format!("seats {text}"));
					}),
			),
			labelled(
				"country",
				"Country",
				Select()
					.value(country.get())
					.placeholder("Pick a country")
					.option_item(SelectOption::new("no", "Norway").group("Europe"))
					.option_item(SelectOption::new("dk", "Denmark").group("Europe"))
					.option_item(SelectOption::new("ng", "Nigeria").group("Africa"))
					.option_item(SelectOption::new("aq", "Antarctica").disabled(true))
					.class(FIELD)
					.on_change(move |value| {
						country.set(value.to_owned());
						last.set(format!("country {value}"));
					}),
			),
			labelled(
				"color",
				"Colour",
				ColorPicker()
					.value(color.get())
					.class("w-16 h-12")
					.on_change(move |value| {
						color.set(value.to_owned());
						last.set(format!("colour {value}"));
					}),
			),
			labelled(
				"day",
				"Day",
				DatePicker()
					.value(day.get())
					.class(FIELD)
					.on_change(move |value| {
						day.set(value.to_owned());
						last.set(format!("day {value}"));
					}),
			),
			labelled(
				"time",
				"Time",
				TimePicker()
					.value(time.get())
					.class(FIELD)
					.on_change(move |value| {
						time.set(value.to_owned());
						last.set(format!("time {value}"));
					}),
			),
			labelled(
				"file",
				"Photo",
				FileInput()
					.value(file.get())
					.class("w-full min-h-12")
					.on_change(move |value| {
						file.set(value.to_owned());
						last.set("file".to_owned());
					}),
			),
			View()
				.class("gap-1")
				.child(places.label_element())
				.child(Element::from(cities)),
			Text("End of the form"),
		],
	)
}
