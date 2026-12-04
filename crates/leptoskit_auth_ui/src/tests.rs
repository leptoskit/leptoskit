use leptoskit_native::Color;
use leptoskit_native::NativeProps;
use leptoskit_native::StyleContext;
use leptoskit_native::Tailwind;
use leptoskit_native::Theme;
use leptoskit_native::components::View;
use leptoskit_reactive::Owner;

use crate::Appearance;
use crate::Element;
use crate::FooterLink;
use crate::Layout;
use crate::ProviderStyle;
use crate::Role;
use crate::Variables;
use crate::provide_appearance;
use crate::use_appearance;

fn drawn(classes: &str, dark: bool) -> NativeProps {
	View()
		.class(classes)
		.resolved(&StyleContext {
			dark,
			..StyleContext::default()
		})
		.props
}

fn rgb(value: u32) -> Color {
	Color::rgba((value >> 16) as u8, (value >> 8) as u8, value as u8, 0xff)
}

#[test]
fn the_tables_follow_the_declarations() {
	for (index, element) in Element::ALL.into_iter().enumerate() {
		assert_eq!(element as usize, index, "{element:?}");
	}
	for (index, role) in Role::ALL.into_iter().enumerate() {
		assert_eq!(role as usize, index, "{role:?}");
		assert_eq!(Role::from_name(role.name()), Some(role));
	}
}

#[test]
fn every_default_class_renders_on_every_platform() {
	let looks = [
		Appearance::default(),
		Appearance::unstyled(),
		Appearance::default().variables(
			Variables::default()
				.color(Role::Primary, "#6c47ff", "#8b6dff")
				.radius("12px")
				.card_radius("0px")
				.font("brand"),
		),
	];

	for appearance in looks {
		for element in Element::ALL {
			let classes = appearance.class(element);
			if let Err(error) = Tailwind::parse(classes) {
				panic!("{element:?}: {error}");
			}
		}
	}
}

#[test]
fn the_default_look_follows_the_appearance() {
	let button = Appearance::default()
		.class(Element::PrimaryButton)
		.to_owned();
	assert_eq!(drawn(&button, false).background, Some(rgb(0x0018_181b)));
	assert_eq!(drawn(&button, true).background, Some(rgb(0x00fa_fafa)));
	assert_eq!(drawn(&button, false).corner_radius, Some(8.0));

	let card = Appearance::default().class(Element::Card).to_owned();
	assert_eq!(drawn(&card, false).background, Some(rgb(0x00ff_ffff)));
	assert_eq!(drawn(&card, true).background, Some(rgb(0x0018_181b)));
	assert_eq!(drawn(&card, false).corner_radius, Some(12.0));
}

#[test]
fn an_apps_classes_replace_the_defaults_they_take_over() {
	let appearance = Appearance::default()
		.element(Element::PrimaryButton, "bg-violet-600 rounded-full")
		.element(Element::PrimaryButton, "px-6");
	let button = appearance.class(Element::PrimaryButton);

	assert!(
		button.ends_with("bg-violet-600 rounded-full px-6"),
		"{button}"
	);
	assert!(!button.contains("lk-auth-primary,"), "{button}");
	assert!(
		button.contains("py-2.5"),
		"px-6 refines the padding: {button}"
	);
	assert!(button.contains("text-[var(--lk-auth-primary-foreground"));

	let violet = Tailwind::parse("bg-violet-600").unwrap();
	let expected = drawn(violet.classes(), false).background;
	assert_eq!(drawn(button, false).background, expected);
	assert_eq!(drawn(button, true).background, expected, "dark too");
	assert_eq!(drawn(button, false).corner_radius, Some(9999.0));
}

#[test]
fn a_dark_class_replaces_only_the_dark_default() {
	let card = Appearance::default()
		.element(Element::Card, "dark:bg-zinc-950")
		.class(Element::Card)
		.to_owned();

	assert_eq!(drawn(&card, false).background, Some(rgb(0x00ff_ffff)));
	assert_eq!(drawn(&card, true).background, Some(rgb(0x0009_090b)));
}

#[test]
fn variables_recolour_and_reshape_every_part() {
	let appearance = Appearance::default().variables(
		Variables::default()
			.color(Role::Primary, "#6c47ff", "#8b6dff")
			.color(
				Role::Card,
				Color::rgba(1, 2, 3, 255),
				Color::rgba(4, 5, 6, 255),
			)
			.radius("0px"),
	);

	let button = appearance.class(Element::PrimaryButton);
	assert_eq!(drawn(button, false).background, Some(rgb(0x006c_47ff)));
	assert_eq!(drawn(button, true).background, Some(rgb(0x008b_6dff)));
	assert_eq!(drawn(button, false).corner_radius, Some(0.0));

	let card = appearance.class(Element::Card);
	assert_eq!(drawn(card, true).background, Some(rgb(0x0004_0506)));

	// The app's own classes can name roles too.
	let link = Appearance::default()
		.variables(Variables::default().color(Role::Primary, "#6c47ff", "#8b6dff"))
		.element(Element::LinkButton, "text-primary")
		.class(Element::LinkButton)
		.to_owned();
	assert_eq!(drawn(&link, false).color, Some(rgb(0x006c_47ff)));
	assert_eq!(drawn(&link, true).color, Some(rgb(0x008b_6dff)));
}

#[test]
fn a_custom_property_overrides_the_appearance() {
	let button = Appearance::default()
		.class(Element::PrimaryButton)
		.to_owned();

	Theme::set_color("--lk-auth-primary", rgb(0x0000_aa00));
	let light = drawn(&button, false).background;
	let dark = drawn(&button, true).background;
	Theme::set_color("--lk-auth-primary-dark", rgb(0x0000_00aa));
	let dark_set = drawn(&button, true).background;
	Theme::clear();

	assert_eq!(light, Some(rgb(0x0000_aa00)));
	// Setting only the light colour sets both; the dark one is its own.
	assert_eq!(dark, Some(rgb(0x0000_aa00)));
	assert_eq!(dark_set, Some(rgb(0x0000_00aa)));
}

#[test]
fn unstyled_keeps_only_what_works_and_what_the_app_adds() {
	let appearance = Appearance::unstyled().element(Element::PrimaryButton, "bg-black p-3");

	assert_eq!(
		appearance.class(Element::PrimaryButton),
		"flex-row items-center justify-center bg-black p-3"
	);
	assert_eq!(
		appearance.class(Element::Card),
		"w-full max-w-[400px] flex-col"
	);
	assert_eq!(appearance.class(Element::Title), "");
	assert!(appearance.is_unstyled());
}

#[test]
fn the_typeface_is_set_once_at_the_root() {
	let appearance = Appearance::default().variables(Variables::default().font("brand"));
	assert!(
		appearance
			.class(Element::Root)
			.ends_with("font-[var(--brand)]")
	);
	assert!(!appearance.class(Element::Title).contains("font-[var"));
}

/// WCAG's contrast ratio between two colours.
fn contrast(one: Color, two: Color) -> f64 {
	fn luminance(color: Color) -> f64 {
		let channel = |value: u8| {
			let value = f64::from(value) / 255.0;
			if value <= 0.039_28 {
				value / 12.92
			} else {
				((value + 0.055) / 1.055).powf(2.4)
			}
		};
		0.0722f64.mul_add(
			channel(color.blue()),
			0.2126f64.mul_add(channel(color.red()), 0.7152 * channel(color.green())),
		)
	}

	let (one, two) = (luminance(one), luminance(two));
	(one.max(two) + 0.05) / (one.min(two) + 0.05)
}

#[test]
fn the_default_colours_are_readable_in_both_appearances() {
	let variables = Variables::default();
	let pairs = [
		(Role::CardForeground, Role::Card, 4.5),
		(Role::MutedForeground, Role::Card, 4.5),
		(Role::Foreground, Role::Background, 4.5),
		(Role::PrimaryForeground, Role::Primary, 4.5),
		(Role::SecondaryForeground, Role::Secondary, 4.5),
		(Role::DestructiveForeground, Role::Destructive, 4.5),
		(Role::Destructive, Role::Card, 4.5),
		(Role::Success, Role::Card, 4.5),
		(Role::Input, Role::Card, 3.0),
	];

	for (text, behind, minimum) in pairs {
		let (text_light, text_dark) = variables.colors(text);
		let (behind_light, behind_dark) = variables.colors(behind);
		for (appearance, ratio) in [
			("light", contrast(text_light, behind_light)),
			("dark", contrast(text_dark, behind_dark)),
		] {
			assert!(
				ratio >= minimum,
				"{text:?} on {behind:?} in {appearance}: {ratio:.2} < {minimum}"
			);
		}
	}
}

#[test]
#[should_panic(expected = "isn't a colour")]
fn a_colour_must_be_hex() {
	let _ = Variables::default().color(Role::Primary, "violet", "#000000");
}

#[test]
#[should_panic(expected = "unsupported theme length")]
fn a_radius_must_be_a_length() {
	let _ = Variables::default().radius("large");
}

#[test]
fn screens_read_the_appearance_their_ancestor_provided() {
	let owner = Owner::new();
	owner.with(|| {
		assert!(!use_appearance().is_unstyled(), "the default, before any");
		provide_appearance(Appearance::unstyled());
		let child = Owner::new();
		child.with(|| assert!(use_appearance().is_unstyled()));
	});
}

#[test]
fn the_layout_says_what_surrounds_the_form() {
	let layout = Layout::default()
		.logo("/logo.svg", "Acme")
		.logo_href("/")
		.app_name("Acme")
		.terms_url("/terms")
		.help_url("/help");

	let logo = layout.logo_image().unwrap();
	assert_eq!(
		(logo.source.as_str(), logo.href.as_deref()),
		("/logo.svg", Some("/"))
	);
	assert_eq!(layout.name(), Some("Acme"));
	assert_eq!(
		layout.links().collect::<Vec<_>>(),
		[(FooterLink::Help, "/help"), (FooterLink::Terms, "/terms")]
	);
	assert!(!layout.providers_as_icons(3));
	assert!(layout.providers_as_icons(4));
	assert!(
		!layout
			.provider_style(ProviderStyle::Buttons)
			.providers_as_icons(9)
	);
}
