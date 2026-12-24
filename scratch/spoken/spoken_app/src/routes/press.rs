//! `/press`: things to press, turn on and drag.

use leptoskit::aria::DisclosureButton;
use leptoskit::aria::DisclosurePanel;
use leptoskit::aria::ToggleButton;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::components::BUTTON;
use crate::components::last_action;
use crate::components::page;
use crate::components::section;

/// Names the route `Press`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Press;

fn row(control: Element, text: &str) -> Element {
	View()
		.class("flex-row items-center gap-3 min-h-12")
		.child(control)
		.child(Text(text.to_owned()).aria_hidden(true))
}

/// Every control that is pressed, switched or dragged.
#[component]
pub fn Page() -> Element {
	let last = last_action();
	let bold = remember(|| false);
	let wifi = remember(|| false);
	let terms = remember(|| false);
	let size = remember(|| 0_usize);
	let view = remember(|| "day".to_owned());
	let volume = remember(|| 40.0_f64);
	let faq = remember(|| false);
	let open = remember(|| None::<usize>);
	let sizes = RadioGroup::new("size").expect("a literal group name is valid");
	let say = move |text: &str| last.set(text.to_owned());

	page(
		"Pressing",
		last,
		[
			section("Buttons"),
			Button("Plain button")
				.class(BUTTON)
				.on_press(move || say("plain button")),
			Button("Button that is off")
				.class(BUTTON)
				.enabled(false)
				.on_press(move || say("this must never show")),
			Button("Delete")
				.class(BUTTON)
				.aria_description("Removes the file for good")
				.on_press(move || say("delete")),
			ToggleButton("Bold", bold.get(), move |on| {
				bold.set(on);
				last.set(format!("bold {on}"));
			})
			.class(BUTTON),
			Pressable("Open invoice 42")
				.class("p-4 border border-slate-400 rounded-lg")
				.on_press(move || say("invoice"))
				.child(Text("Invoice 42").class("font-semibold"))
				.child(Text("Due tomorrow")),
			section("Choices"),
			row(
				Switch(wifi.get()).aria_label("Wi-Fi").on_toggle(move |on| {
					wifi.set(on);
					last.set(format!("wifi {on}"));
				}),
				"Wi-Fi",
			),
			row(
				Checkbox(terms.get())
					.aria_label("I agree to the terms")
					.on_toggle(move |on| {
						terms.set(on);
						last.set(format!("terms {on}"));
					}),
				"I agree to the terms",
			),
			row(
				Checkbox(false)
					.indeterminate(true)
					.aria_label("All mailboxes")
					.on_toggle(move |_| say("all mailboxes")),
				"All mailboxes",
			),
			View().role(Role::RadioGroup).aria_label("Size").children(
				["Small", "Large"]
					.into_iter()
					.enumerate()
					.map(|(index, name)| {
						row(
							Radio(sizes.clone(), size.get() == index)
								.aria_label(name)
								.on_toggle(move |_| {
									size.set(index);
									last.set(format!("size {name}"));
								}),
							name,
						)
					}),
			),
			SegmentedControl(
				"Calendar view",
				&[
					SegmentedOption::new("day", "Day"),
					SegmentedOption::new("week", "Week"),
				],
				&view.get(),
				move |value| {
					view.set(value.to_owned());
					last.set(format!("view {value}"));
				},
			),
			section("Values"),
			Slider(
				SliderState::new(0.0, 100.0, volume.get(), Some(10.0))
					.expect("the volume stays inside its range"),
			)
			.aria_label("Volume")
			.class("w-full h-12")
			.on_value_change(move |value| {
				volume.set(value);
				last.set(format!("volume {value}"));
			}),
			LinearProgressIndicator(Progress::Determinate(
				ProgressValue::new(0.6).expect("0.6 is a completion fraction"),
			))
			.aria_label("Upload")
			.class("w-full"),
			ActivityIndicator(true).aria_label("Checking for updates"),
			section("Parts that open"),
			DisclosureButton("faq", "What does it cost?", faq.get(), move |on| {
				faq.set(on);
				last.set(format!("faq {on}"));
			}),
			DisclosurePanel("faq", faq.get()).child(Text("Nothing at all")),
			Accordion(
				"help",
				vec![
					AccordionItem::new("pay", "Paying", Text("Pay by card or by bank")),
					AccordionItem::new("ship", "Shipping", Text("Two days, everywhere")),
				],
				open.get(),
				move |next| {
					open.set(next);
					last.set(format!("accordion {next:?}"));
				},
			),
		],
	)
}
