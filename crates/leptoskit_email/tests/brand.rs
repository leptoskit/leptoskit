//! What a reader gets of an email an app lays out in its brand.

use leptoskit_email::Brand;
use leptoskit_email::BrandWords;
use leptoskit_email::Color;
use leptoskit_email::Detail;
use leptoskit_email::Logo;
use leptoskit_email::Shape;
use leptoskit_email::WebUrl;

fn url(url: &str) -> WebUrl {
	WebUrl::parse(url).unwrap()
}

fn notes() -> Brand {
	Brand::new("Notes", Color::hex(0x3b_5bdb))
		.url(url("https://notes.example"))
		.support("help@notes.example")
		.footer(["Notes Ltd, 1 High Street"])
}

#[test]
fn a_placeholder_someone_typed_is_not_filled_in() {
	let brand = notes().translated(
		"fr",
		BrandWords {
			sent_to: "{brand} a écrit à {recipient}.".to_owned(),
			..BrandWords::default()
		},
	);
	let message = brand.email("Bonjour").to("{brand}@example.com").render();
	assert!(
		message
			.text
			.contains("Notes (https://notes.example) a écrit à {brand}@example.com."),
		"{}",
		message.text
	);
	assert!(message.html.contains("<html dir=\"ltr\" lang=\"fr\""));
}

#[test]
fn every_part_keeps_what_someone_typed_as_words() {
	let brand = notes();
	let typed = "<img src=x>\r\nBcc: all@example.com https://evil.example";
	let message = brand
		.email(typed)
		.preview(typed)
		.to(typed)
		.child(brand.heading(typed))
		.child(brand.text(typed))
		.child(brand.sentence(&format!("From {typed}."), &[typed]))
		.child(brand.code(typed))
		.child(brand.button(typed, &url("https://notes.example")))
		.child(brand.details(&[Detail::new(typed, typed)]))
		.child(brand.warning(typed))
		.child(brand.note(typed))
		.render();

	for part in [&message.subject, &message.html, &message.text] {
		assert!(!part.contains("evil.example"), "{part}");
	}

	assert_eq!(message.subject.lines().count(), 1);
	assert!(!message.html.contains("<img"));
	assert!(
		message.text.lines().all(|line| !line.starts_with("Bcc")),
		"{}",
		message.text
	);
}

#[test]
fn an_email_loads_nothing_but_the_logo() {
	let logo = || Logo::wordmark(url("https://notes.example/logo.png"), 120, 32);
	let render = |brand: &Brand| brand.email("Hello").render().html;
	assert!(!render(&notes()).contains("<img"));

	let html = render(&notes().logo(logo()));
	assert_eq!(html.matches("<img").count(), 1);
	assert!(
		html.contains("alt=\"Notes\""),
		"pictures off, the name shows"
	);

	let html = render(&notes().logo(logo().dark(url("https://notes.example/dark.png"))));
	let pictures: Vec<&str> = html
		.split("<img ")
		.skip(1)
		.map(|rest| rest.split_once("/>").unwrap().0)
		.collect();
	assert_eq!(pictures.len(), 2);
	assert!(pictures[0].contains("logo.png") && !pictures[0].contains("display:none"));
	assert!(pictures[1].contains("dark.png") && pictures[1].contains("display:none"));
	assert!(html.contains(".tw-dark_3a_hidden{display:none !important;}"));
	assert!(html.contains(".tw-dark_3a_block{display:block !important;}"));
	assert!(
		html.contains("<!--[if !mso]><!--><img src=\"https://notes.example/dark.png\""),
		"Outlook on Windows never sees the hidden one"
	);
}

#[test]
fn a_mark_has_the_name_beside_it_once() {
	let brand = notes().logo(Logo::mark(url("https://notes.example/mark.png"), 32));
	let message = brand.email("Hello").render();
	assert!(message.html.contains("alt=\"\""));
	assert_eq!(
		message.text,
		"Notes\n\nQuestions? Write to help@notes.example.\n\nNotes Ltd, 1 High Street"
	);
}

#[test]
fn support_can_be_a_web_address() {
	let message = notes()
		.support("https://help.notes.example/contact")
		.email("Hello")
		.render();
	assert!(
		message
			.html
			.contains("href=\"https://help.notes.example/contact\"")
	);
	assert!(
		message
			.text
			.contains("Write to help.notes.example (https://help.notes.example/contact).")
	);
}

#[test]
fn a_button_too_pale_for_its_card_has_a_line_round_it() {
	let button = |brand: &Brand| {
		let html = brand
			.email("Hello")
			.child(brand.button("Open", &url("https://notes.example")))
			.render()
			.html;
		let (before, _) = html.split_once("Open</span>").expect("a button");
		before.rsplit_once("<a ").expect("a link").1.to_owned()
	};
	let line = |button: &str| {
		let (_, color) = button.split_once("border-color:").expect("a line");
		color[..7].parse::<Color>().expect("a colour")
	};
	let pale = Color::hex(0xff_f59d);

	for shape in [Shape::SOFT, Shape::SQUARE] {
		let button = button(&Brand::new("Notes", pale).shape(shape));
		assert!(button.contains("border-width:1px"), "{button}");
		assert!(line(&button).contrast(Color::WHITE) >= 3.0, "{button}");
	}

	assert!(!button(&notes()).contains("border-width"), "blue shows");
	let square = notes().shape(Shape::SQUARE);
	assert_eq!(line(&button(&square)), square.light.edge);
	// A line the brand chose, and that shows, stays as it is.
	let mut drawn = Brand::new("Notes", pale).shape(Shape::DRAWN);
	drawn.light.edge = Color::hex(0x2b_1b3d);
	assert_eq!(line(&button(&drawn)), drawn.light.edge);
}

#[test]
fn a_shape_changes_corners_borders_and_shadow() {
	let link = url("https://notes.example");
	let html = |shape: Shape| {
		let brand = notes().shape(shape);
		brand
			.email("Hello")
			.child(brand.button("Open", &link))
			.render()
			.html
	};
	let soft = html(Shape::SOFT);
	assert!(soft.contains("border-radius:14px") && soft.contains("border-radius:10px"));
	assert!(!soft.contains("box-shadow:4px"));
	let drawn = html(Shape::DRAWN);
	assert_eq!(drawn.matches("border-width:2px").count(), 2);
	assert!(drawn.contains("box-shadow:4px 4px 0 #"));
	assert!(!html(Shape::SQUARE).contains("border-radius"));
}
