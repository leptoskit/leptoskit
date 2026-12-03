//! `view!` and `#[component]` against the real components: the markup must
//! build the same element tree as the builder calls it stands for.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit::components::helpers;
use leptoskit::components::helpers::Card;
use leptoskit::native::Color;
use leptoskit::native::HeadlessBackend;
use leptoskit::native::NativeKind;
use leptoskit::prelude::*;

/// A tree's shape and content, for comparing two ways of building it.
fn outline(element: &Element) -> String {
	let mut outline = format!(
		"{:?}[{}] {:?} {:?} {:?}",
		element.kind,
		element.classes().classes(),
		element.props,
		element.style,
		element.children.len()
	);

	for child in &element.children {
		outline.push_str("\n  ");
		outline.push_str(&outline_child(child));
	}

	outline
}

fn outline_child(element: &Element) -> String {
	outline(element).replace('\n', "\n  ")
}

#[cfg(feature = "rive")]
#[test]
fn rive_markup_builds_the_same_named_scene_as_the_builder() {
	use leptoskit::rive::Asset;
	use leptoskit::rive::Playback;
	let content = Playback::new(Asset::new(b"RIVE\x07\x00\x00\x00").unwrap());
	let markup = Rive(content.clone())
		.aria_label("Upload progress")
		.running(true)
		.class("w-32 h-32");
	let builder = Rive(content)
		.aria_label("Upload progress")
		.running(true)
		.class("w-32 h-32");
	assert_eq!(outline(&markup), outline(&builder));
	markup.validate().unwrap();
}

#[test]
fn markup_matches_the_builder_calls() {
	let count = 3;
	let ink = Color::rgba(22, 17, 31, 255);
	let markup = View()
		.class("flex-col gap-2 p-4")
		.background(ink)
		.child(Text(format!("Count: {count}")).class("font-semibold text-[17px]"))
		.child(
			Button("Add one")
				.class("rounded-lg")
				.border(1.0, ink)
				.enabled(false),
		)
		.child(TextInput().placeholder("Name").value("Ada"))
		.child(Image("avatar.png").accessibility_label("Ada"));
	let builders = View()
		.class("flex-col gap-2 p-4")
		.background(ink)
		.child(Text("Count: 3").class("text-[17px] font-semibold"))
		.child(
			Button("Add one")
				.class("rounded-lg")
				.border(1.0, ink)
				.enabled(false),
		)
		.child(TextInput().placeholder("Name").value("Ada"))
		.child(Image("avatar.png").accessibility_label("Ada"));

	assert_eq!(outline(&markup), outline(&builders));
}

#[test]
fn controls_take_their_values_as_props() {
	let group = RadioGroup::new("size").unwrap();
	let slider = SliderState::new(0.0, 1.0, 0.5, Some(0.1)).unwrap();
	let markup = View()
		.child(Switch(true))
		.child(Checkbox(false))
		.child(Radio(group.clone(), true).accessibility_label("Small"))
		.child(Slider(slider))
		.child(LinearProgressIndicator(Progress::Indeterminate))
		.child(ActivityIndicator(false))
		.child(PasswordInput().placeholder("Password"))
		.child(TextArea().placeholder("Notes").max_length(200))
		.child(CanvistEditor(3).placeholder("Write a note…"))
		.child(Pressable("Open").child(Text("Open")))
		.child(ScrollView().class("flex-1"));
	let builders = View().children([
		Switch(true),
		Checkbox(false),
		Radio(group, true).accessibility_label("Small"),
		Slider(slider),
		LinearProgressIndicator(Progress::Indeterminate),
		ActivityIndicator(false),
		PasswordInput().placeholder("Password"),
		TextArea().placeholder("Notes").max_length(200),
		CanvistEditor(3).placeholder("Write a note…"),
		Pressable("Open").child(Text("Open")),
		ScrollView().class("flex-1"),
	]);

	assert_eq!(outline(&markup), outline(&builders));
	markup.validate().expect("the controls form a valid tree");
}

#[test]
fn live_regions_take_their_text_as_content() {
	let markup = View()
		.child(Status("Saved").class("text-sm"))
		.child(Alert("Offline"));
	let builders = View()
		.child(Status("Saved").class("text-sm"))
		.child(Alert("Offline"));

	assert_eq!(outline(&markup), outline(&builders));
}

#[test]
fn helpers_with_paths_are_tags() {
	let markup = Card().child(helpers::Divider());
	assert_eq!(outline(&markup), outline(&Card().child(helpers::Divider())));
}

#[test]
fn handlers_fire_from_markup() {
	let presses = Arc::new(AtomicUsize::new(0));
	let counter = Arc::clone(&presses);
	let changes = Arc::new(AtomicUsize::new(0));
	let change_count = Arc::clone(&changes);
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(390.0, 844.0);
	surface.set_root(
		&View()
			.child(Button("Tap").on_press(move || {
				counter.fetch_add(1, Ordering::SeqCst);
			}))
			.child(
				TextInput()
					.placeholder("Name")
					.on_change(move |value: &str| {
						change_count.fetch_add(value.len(), Ordering::SeqCst);
					}),
			),
	);

	let root = surface.root().expect("a mounted root");
	let [button, input] = surface.children(root) else {
		panic!("two children");
	};
	let (button, input) = (*button, *input);
	surface.dispatch_event(button, &NativeEvent::Press);
	surface.dispatch_event(
		input,
		&NativeEvent::Change {
			value: "four".to_owned(),
		},
	);

	assert_eq!(presses.load(Ordering::SeqCst), 1);
	assert_eq!(changes.load(Ordering::SeqCst), 4);
}

#[test]
fn children_can_be_optional_repeated_or_closures() {
	let names = ["Ada", "Grace"];
	let unread = Some(2);
	let markup = View()
		.children(names.iter().map(|name| Text(*name)).collect::<Fragment>())
		.children(unread.map(|count| Text(format!("{count} unread"))))
		.children(
			Fragment::new()
				.with(None::<Element>)
				.with(move || "from a closure"),
		)
		.child(Text("in a fragment"))
		.children(Fragment::new().with({
			let shout = "!";
			shout.repeat(2)
		}));
	let texts = markup
		.children
		.iter()
		.map(|child| child.props.text.clone().unwrap_or_default())
		.collect::<Vec<_>>();

	assert_eq!(
		texts,
		[
			"Ada",
			"Grace",
			"2 unread",
			"from a closure",
			"in a fragment",
			"!!"
		]
	);
}

#[test]
fn several_roots_make_a_fragment() {
	let fragment: Fragment = Fragment::new().with(Text("one")).with(Text("two"));
	assert_eq!(fragment.len(), 2);

	let empty: Fragment = Fragment::new();
	assert!(empty.is_empty());
}

/// A labelled row; the docs on each prop appear in this function's docs.
#[component]
fn Row(
	/// What the row is about.
	#[prop(into)]
	title: String,
	#[prop(optional)] detail: Option<String>,
	#[prop(default = 1)] weight: u8,
	#[prop(optional)] tags: Vec<&'static str>,
	children: Children,
) -> impl IntoView {
	View()
		.class("flex-row gap-2")
		.child(Text(title))
		.child(Text(detail.unwrap_or_default()))
		.child(Text(weight.to_string()))
		.child(Text(tags.join(",")))
		.children(children)
}

#[test]
fn components_take_named_props() {
	let built = Row::builder()
		.title("Wi-Fi")
		.detail("On".to_owned())
		.tags(vec!["fast"])
		.children(Fragment::new().with(Switch(true)))
		.build()
		.into_view();
	let positional = Row(
		"Wi-Fi".to_owned(),
		Some("On".to_owned()),
		1,
		vec!["fast"],
		Fragment::new().with(Switch(true)),
	)
	.into_view();

	assert_eq!(outline(&built), outline(&positional));
}

#[test]
fn optional_props_fall_back_to_their_defaults() {
	let built = Row::builder()
		.title("Bluetooth")
		.weight(3)
		.children(Fragment::new())
		.build()
		.into_view();
	let texts = built
		.children
		.iter()
		.map(|child| child.props.text.clone().unwrap_or_default())
		.collect::<Vec<_>>();
	assert_eq!(texts, ["Bluetooth", "", "3", ""]);
}

/// A greeting that borrows its name and takes any displayable count.
#[component]
fn Greeting<T: std::fmt::Display + 'static>(
	name: &str,
	count: T,
	format: impl Fn(&str, &T) -> String,
) -> Element {
	Text(format(name, &count))
}

#[test]
fn components_keep_generics_and_borrowed_props() {
	let name = String::from("Ada");
	let built = Greeting(&name, 3_u8, |name, count| format!("{name} has {count}"));
	assert_eq!(built.props.text.as_deref(), Some("Ada has 3"));
	assert_eq!(built.kind, NativeKind::Text);
}

mod screens {
	use leptoskit::prelude::*;

	/// A component in another module, called through its path.
	#[component]
	pub fn Banner(#[prop(into)] message: String) -> impl IntoView {
		move || Text(message.clone()).class("font-bold")
	}
}

#[test]
fn components_are_called_through_paths() {
	let built = screens::Banner::builder()
		.message("Saved")
		.build()
		.into_view();
	assert_eq!(built.props.text.as_deref(), Some("Saved"));
	assert_eq!(built.classes().classes(), "font-bold");
}

#[test]
fn components_and_markup_nest() {
	let markup = View()
		.child(screens::Banner("Top".into()).into_view())
		.child(screens::Banner("Positional".to_owned()).into_view());
	assert_eq!(markup.children.len(), 2);
	assert_eq!(markup.children[1].props.text.as_deref(), Some("Positional"));
}

/// A meter whose prop names match the builder's own words.
#[component]
fn Meter(value: u8, #[prop(optional)] r#type: Option<&'static str>) -> Element {
	Text(format!("{}: {value}", r#type.unwrap_or("level")))
}

#[test]
fn props_may_share_names_with_builder_internals() {
	let markup = Meter(7, Some("volume"));
	assert_eq!(markup.props.text.as_deref(), Some("volume: 7"));
	assert_eq!(Meter(2, None).props.text.as_deref(), Some("level: 2"));
}

#[test]
fn a_field_names_its_label_by_id() {
	let markup = View()
		.child(Text("Email").id("email-label"))
		.child(TextInput().id("email").aria_labelled_by(["email-label"]))
		.child(
			Checkbox(false)
				.id("remember")
				.aria_labelled_by(["remember-label"]),
		)
		.child(Text("Remember me").id("remember-label"));
	let builders = View().children([
		Text("Email").id("email-label"),
		TextInput().id("email").aria_labelled_by(["email-label"]),
		Checkbox(false)
			.id("remember")
			.aria_labelled_by(["remember-label"]),
		Text("Remember me").id("remember-label"),
	]);

	assert_eq!(outline(&markup), outline(&builders));
	markup.validate().expect("the labels exist");
}

#[test]
fn a_field_takes_focus_from_a_request() {
	reactive_graph::owner::Owner::new().with(|| {
		let to_code = FocusRequest::new();
		let screen = move || {
			View()
				.child(Button("Send code").on_press(move || to_code.request()))
				.child(TextInput().aria_label("Code").focus_on(to_code))
		};
		assert_eq!(screen().children[1].props.focus_request, None);

		to_code.request();
		let first = screen().children[1].props.focus_request;
		assert!(first.is_some(), "the field carries the request");

		to_code.request();
		assert!(screen().children[1].props.focus_request > first);
	});
}

#[test]
fn an_element_is_revealed_from_a_request() {
	reactive_graph::owner::Owner::new().with(|| {
		let to_notice = Reveal::new();
		let screen = move || {
			ScrollView()
				.child(Button("Save").on_press(move || to_notice.request()))
				.child(Text("Saved.").reveal_on(to_notice, ScrollAlign::Center))
		};
		assert_eq!(screen().children[1].props.reveal, None);

		to_notice.request();
		let first = screen().children[1]
			.props
			.reveal
			.expect("the notice carries the request");
		assert_eq!(first.align, ScrollAlign::Center);

		to_notice.request();
		assert!(screen().children[1].props.reveal.unwrap().serial > first.serial);
	});
}
