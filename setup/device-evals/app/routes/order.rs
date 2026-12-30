//! `/order`: a form with one of every control, and a question before it is
//! sent. What was sent stays on the page, where a check can read it.

use leptoskit::native::Keyboard;
use leptoskit::prelude::*;
use leptoskit_router::Route;

/// Names the route `Order`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Order;

const FIELD: &str = "w-full h-12 px-3 rounded-lg border border-slate-500 bg-white text-slate-900";

#[derive(Clone, Copy)]
struct Form {
	name: RwSignal<String>,
	email: RwSignal<String>,
	date: RwSignal<String>,
	notes: RwSignal<String>,
	size: RwSignal<String>,
	courier: RwSignal<bool>,
	gift: RwSignal<bool>,
	texts: RwSignal<bool>,
	donation: RwSignal<f64>,
	asks: RwSignal<bool>,
	sent: RwSignal<String>,
}

impl Form {
	fn new() -> Self {
		Self {
			name: RwSignal::new(String::new()),
			email: RwSignal::new(String::new()),
			date: RwSignal::new(String::new()),
			notes: RwSignal::new(String::new()),
			size: RwSignal::new("medium".to_owned()),
			courier: RwSignal::new(false),
			gift: RwSignal::new(false),
			texts: RwSignal::new(false),
			donation: RwSignal::new(0.0),
			asks: RwSignal::new(false),
			sent: RwSignal::new(String::new()),
		}
	}

	fn summary(self) -> String {
		format!(
			"Ordered: {} | {} | {} | {} | {} | {} | {} | {}% | {}",
			self.name.get_untracked(),
			self.email.get_untracked(),
			self.date.get_untracked(),
			self.size.get_untracked(),
			if self.courier.get_untracked() {
				"courier"
			} else {
				"pickup"
			},
			if self.gift.get_untracked() {
				"gift"
			} else {
				"no gift"
			},
			if self.texts.get_untracked() {
				"texts"
			} else {
				"no texts"
			},
			self.donation.get_untracked().round(),
			self.notes.get_untracked().replace('\n', " / "),
		)
	}
}

#[component]
pub fn Page() -> Element {
	let form = remember(Form::new).get();
	let Form {
		name,
		email,
		date,
		notes,
		size,
		courier,
		gift,
		texts,
		donation,
		asks,
		sent,
	} = form;
	let delivery = RadioGroup::new("delivery").expect("a literal group name is valid");

	let mut page = View()
		.class("gap-4 p-6")
		.child(Heading(1, "Order a trail map").class("text-3xl font-bold"))
		.child(labelled(
			"Full name",
			TextInput()
				.aria_label("Full name")
				.value(name.get())
				.on_change(move |text| name.set(text.to_owned())),
		))
		.child(labelled(
			"Email",
			TextInput()
				.aria_label("Email")
				.keyboard(Keyboard::Email)
				.value(email.get())
				.on_change(move |text| email.set(text.to_owned())),
		))
		.child(labelled(
			"Delivery date",
			DatePicker()
				.aria_label("Delivery date")
				.value(date.get())
				.on_change(move |text| date.set(text.to_owned())),
		))
		.child(labelled(
			"Size",
			Select()
				.aria_label("Size")
				.value(size.get())
				.option("small", "Small (A5)")
				.option("medium", "Medium (A3)")
				.option("large", "Large (A1)")
				.on_change(move |value| size.set(value.to_owned())),
		))
		.child(Text("Delivery").class("text-base font-semibold"))
		.child(beside(
			"Pick up at the shop",
			Radio(delivery.clone(), !courier.get())
				.aria_label("Pick up at the shop")
				.on_toggle(move |_| courier.set(false)),
		))
		.child(beside(
			"By courier",
			Radio(delivery, courier.get())
				.aria_label("By courier")
				.on_toggle(move |_| courier.set(true)),
		))
		.child(beside(
			"Wrap it as a gift",
			Checkbox(gift.get())
				.aria_label("Wrap it as a gift")
				.on_toggle(move |on| gift.set(on)),
		))
		.child(beside(
			"Text me updates",
			Switch(texts.get())
				.aria_label("Text me updates")
				.on_toggle(move |on| texts.set(on)),
		))
		.child(Text(format!("Donation: {}%", donation.get().round())).class("text-base"))
		.child(
			Slider(
				SliderState::new(0.0, 100.0, donation.get(), None)
					.expect("the donation stays inside its range"),
			)
			.aria_label("Donation")
			.class("w-full h-10")
			.on_value_change(move |value| donation.set(value)),
		)
		.child(
			View()
				.class("gap-1")
				.child(Text("Notes").class("text-base font-semibold"))
				.child(
					TextArea()
						.aria_label("Notes")
						.class("w-full h-28 p-3 rounded-lg border border-slate-500")
						.value(notes.get())
						.on_change(move |text| notes.set(text.to_owned())),
				),
		)
		.child(
			Button("Place order")
				.class("rounded-lg bg-indigo-700 px-6 py-3 font-semibold text-white")
				.on_press(move || asks.set(true)),
		)
		.child(Status(sent.get()).class("text-base"));

	if asks.get() {
		page = page.child(AlertDialog(
			"confirm-order",
			"Place this order?",
			"The map is printed for you and can't be returned.",
			"Yes, place it",
			"Go back",
			true,
			move || {
				sent.set(form.summary());
				asks.set(false);
			},
			move || asks.set(false),
		));
	}

	page
}

fn labelled(label: &'static str, field: Element) -> Element {
	View()
		.class("gap-1")
		.child(Text(label).class("text-base font-semibold"))
		.child(field.class(FIELD))
}

fn beside(label: &'static str, control: Element) -> Element {
	View()
		.class("flex-row items-center justify-between gap-4 min-h-12")
		.child(Text(label).class("text-base"))
		.child(control)
}
