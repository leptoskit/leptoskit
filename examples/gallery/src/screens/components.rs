//! A shared primitive studio with controlled inputs and Tailwind compositions.

use leptoskit::prelude::*;

use crate::ScreenState;

// Shared by the five studio screens. Keep the canvas outside the native
// scroll view, whose document can be shorter than the viewport.
pub(super) const CARD: &str =
	"min-w-0 gap-4 p-4 lg:p-5 bg-white rounded-xl border border-slate-200";
pub(super) const ACTION: &str =
	"min-h-11 px-4 py-3 rounded-lg bg-indigo-700 text-white text-sm font-semibold";
pub(super) const GRID: &str =
	"grid grid-cols-1 lg:grid-cols-2 gap-4 lg:gap-5 p-3 lg:p-6 pb-safe-offset-6";

#[component]
pub(super) fn StudioFrame(document: Element) -> Element {
	View()
		.class("w-full h-full bg-slate-100 text-slate-900")
		.child(document)
}

#[component]
pub(super) fn StudioHeader(
	section: &'static str,
	title: &'static str,
	detail: &'static str,
) -> Element {
	View()
		.class("gap-1.5 px-4 lg:px-6 pt-safe-offset-5 pb-5 bg-slate-900")
		.child(
			View()
				.class("flex-row items-center gap-2")
				.child(View().class("w-5 h-1 rounded bg-teal-300"))
				.child(Text(section).class("text-xs font-bold text-teal-200")),
		)
		.child(Heading(1, title).class("text-2xl lg:text-[28px] font-bold text-white"))
		.child(Text(detail).class("text-sm text-slate-200"))
}

/// A numbered card heading, with the card title as a level-two heading.
#[component]
fn Title(number: &'static str, heading: &'static str, detail: &'static str) -> Element {
	View()
		.class("gap-1.5")
		.child(Text(number).class("text-xs font-bold text-indigo-700"))
		.child(Heading(2, heading).class("font-bold text-xl text-slate-900"))
		.child(Text(detail).class("text-sm text-slate-600"))
}

/// A small rounded label; `class` sets its colors.
#[component]
fn Pill(#[prop(into)] class: String, children: Children) -> Element {
	View()
		.class("justify-center items-center self-center py-1 px-2 font-semibold min-w-5 min-h-6 rounded-lg text-xs")
		.class(class)
		.children(children)
}

#[component]
fn Separator() -> Element {
	View().class("self-stretch h-px bg-slate-300")
}

#[component]
fn Controls(state: &ScreenState) -> Element {
	let group = RadioGroup::new("density").expect("a literal group name is valid");
	let volume = SliderState::new(0.0, 100.0, state.volume(), Some(1.0))
		.expect("gallery volume stays on its validated grid");
	let completion =
		ProgressValue::new(state.volume() / 100.0).expect("volume is a completion fraction");

	View()
		.class(CARD)
		.child(Title(
			"01 / INPUT",
			"Make it yours",
			"Adjust volume to move the progress bar.",
		))
		.child(Separator())
		.child(
			View()
				.class("flex-row gap-3 items-center min-h-11")
				.child(Text("Haptic feedback").class("flex-1 min-w-0 text-sm"))
				.child(
					Switch(state.is_on("Haptics"))
						.accessibility_label("Haptic feedback")
						.on_toggle(state.set_switch("Haptics")),
				),
		)
		.child(
			View()
				.class("flex-row gap-3 items-center min-h-11")
				.child(Text("Enable previews").class("flex-1 min-w-0 text-sm"))
				.child(
					Checkbox(state.is_on("Preview enabled"))
						.class("size-6")
						.accessibility_label("Enable previews")
						.on_toggle(state.set_switch("Preview enabled")),
				),
		)
		.child(
			View()
				.class("gap-1")
				.child(Text("Density").class("text-sm font-semibold text-slate-800"))
				.child(
					View()
						.class("flex-row flex-wrap gap-3 items-center")
						.child(
							View()
								.class("flex-row gap-2 items-center min-h-11")
								.child(
									Radio(group.clone(), state.density() == 0)
										.class("size-6")
										.accessibility_label("Comfortable")
										.on_toggle(state.select_density(0)),
								)
								.child(Text("Comfortable").class("text-sm")),
						)
						.child(
							View()
								.class("flex-row gap-2 items-center min-h-11")
								.child(
									Radio(group, state.density() == 1)
										.class("size-6")
										.accessibility_label("Compact")
										.on_toggle(state.select_density(1)),
								)
								.child(Text("Compact").class("text-sm")),
						),
				),
		)
		.child(
			View()
				.class("gap-2")
				.child(
					View()
						.class("flex-row justify-between")
						.child(Text("Volume").class("text-sm font-semibold text-slate-800"))
						.child(
							Text(format!("{:.0}%", state.volume()))
								.class("text-sm font-bold text-indigo-700"),
						),
				)
				.child(
					Slider(volume)
						.class("w-full")
						.accessibility_label("Volume")
						.on_value_change(state.set_volume()),
				),
		)
		.child(
			View()
				.class("gap-2")
				.child(Text("Password").class("text-sm font-semibold text-slate-800"))
				.child(
					View()
						.class("px-3 py-2 w-full h-11 rounded-lg border border-slate-500")
						.child(
							PasswordInput()
								.class("w-full h-full border-0 text-slate-900")
								.value(state.password())
								.placeholder("Try a masked value")
								.autocomplete("new-password")
								.accessibility_label("Demo password")
								.on_change(state.set_password()),
						),
				),
		)
		.child(View().class("flex-1 min-h-0"))
		.child(
			View()
				.class("flex-row gap-3 items-center")
				.child(ActivityIndicator(true).accessibility_label("Syncing component preview"))
				.child(
					Text("Syncing in the background")
						.class("flex-1 min-w-0 text-sm text-slate-700"),
				),
		)
		.child(
			LinearProgressIndicator(Progress::Determinate(completion))
				.class("w-full")
				.accessibility_label("Preview completion"),
		)
}

/// A filled sparkle that keeps its shape wherever it is placed.
#[component]
fn Sparkle() -> Element {
	let ink = Color::rgba(0x1e, 0x40, 0xaf, 0xff);
	let sparkle = VectorPath::new(
		PathData::parse(
			"M12 0 C13 8 16 11 24 12 C16 13 13 16 12 24 C11 16 8 13 0 12 C8 11 11 8 12 0 Z",
		)
		.expect("literal path data is valid"),
	)
	.fill(ink);

	Vector(ViewBox::new(0.0, 0.0, 24.0, 24.0).expect("a literal view box is valid"))
		.path(sparkle)
		.class("absolute top-3 left-3 size-6")
}

/// A dashed stamp with a tick, imported once from an SVG document. Its
/// strokes use `currentColor`, so the `Vector`'s text color paints them.
static STAMP: std::sync::LazyLock<Drawing> = std::sync::LazyLock::new(|| {
	Drawing::parse_svg(
		r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 48 48" fill="none"
			stroke="currentColor" stroke-linecap="round" stroke-linejoin="round">
			<circle cx="24" cy="24" r="20" stroke-width="2.5" stroke-dasharray="4 5"/>
			<path d="M15 25 l6 6 l12 -14" stroke-width="3.5"/>
		</svg>"#,
	)
	.expect("the stamp is a supported SVG document")
});

#[component]
fn Stamp() -> Element {
	Vector(ViewBox::UNIT)
		.drawing(STAMP.clone())
		.class("absolute bottom-3 left-3 size-12 text-[#1e40af]")
}

/// A hand-drawn underline stretched to whatever frame it is given, with a
/// stroke that stays three units wide.
#[component]
fn Underline() -> Element {
	let ink = Color::rgba(0x1e, 0x40, 0xaf, 0xff);
	let underline = VectorPath::new(
		PathData::parse("M2 6 C20 2 38 9 56 5 S86 2 98 6").expect("literal path data is valid"),
	)
	.stroke(Stroke::new(ink, 3.0).expect("a positive width").round());

	View().class("mt-1 w-[180px] h-[12px]").child(
		Vector(ViewBox::new(0.0, 0.0, 100.0, 10.0).expect("a literal view box is valid"))
			.scaling(VectorScaling::Stretch)
			.path(underline)
			.class("absolute inset-0"),
	)
}

#[component]
fn Composition(state: &ScreenState) -> Element {
	let tags = ["Native", "Web", "Tailwind"].map(|label| {
		View()
			.class("items-center self-start py-1.5 px-3 font-medium rounded-2xl min-h-8 bg-slate-100 text-slate-900 text-[13px]")
			.child(Text(label))
	});

	View()
		.class(CARD)
		.child(Title(
			"02 / COMPOSE",
			"Small pieces, more room",
			"Vectors, labels and flexible sizing.",
		))
		.child(
			View()
				.class(
					"overflow-hidden relative justify-center items-center bg-indigo-100 rounded-xl h-[176px]",
				)
				.child(Sparkle())
				.child(Stamp())
				.child(Text("Built together").class("font-bold text-indigo-900 text-[24px]"))
				.child(Underline())
				.child(Pill(
					"absolute top-3 right-3 text-white bg-[#1e40af]".into(),
					Fragment::new().with("LIVE"),
				)),
		)
		.child(
			View()
				.class("flex-row flex-wrap gap-2 content-start")
				.children(Fragment::new().with(tags)),
		)
		.child(Separator())
		.child(
			View()
				.class("flex-row gap-3 h-16")
				.child(
					View()
						.class(
							"flex-1 justify-center items-center min-w-0 min-h-0 rounded-lg bg-slate-100",
						)
						.child(Text("1 share").class("text-xs text-slate-600")),
				)
				.child(
					View()
						.class(
							"justify-center items-center min-w-0 min-h-0 bg-indigo-100 rounded-lg grow-2 shrink basis-0",
						)
						.child(Text("2 shares").class("text-xs text-indigo-900")),
				),
		)
		.child(View().class("flex-1 min-h-0"))
		.child(
			Pressable("Add a preview")
				.class("flex-row gap-3 items-center p-4 text-white bg-indigo-700 rounded-xl")
				.on_press(state.adjust_count(1))
				.child(Text("+").class("font-semibold text-[26px]"))
				.child(
					View()
						.class("gap-1")
						.child(Text("Add a preview").class("text-sm font-semibold"))
						.child(
							Text(format!("{} previews created", state.count())).class("text-xs"),
						),
				),
		)
}

#[component]
fn Collection() -> Element {
	let previews = (1..=12)
		.map(|index| {
			View()
				.class("flex-row gap-2 items-center py-2 px-1 min-h-12 border-b border-slate-200")
				.child(
					View()
						.class("justify-center items-center bg-indigo-100 rounded-lg size-10")
						.child(
							Text(format!("{index:02}"))
								.class("text-xs font-semibold text-indigo-800"),
						),
				)
				.child(
					View()
						.class("flex-1 gap-1 min-w-0 min-h-0")
						.child(
							Text(format!("Preview {index:02}"))
								.class("text-sm font-semibold text-slate-900"),
						)
						.child(Text("Ready to explore").class("text-xs text-slate-600")),
				)
				.child(Pill(
					"bg-teal-100 text-teal-900".into(),
					Fragment::new().with("NEW"),
				))
		})
		.collect::<Fragment>();

	View()
		.class(CARD)
		.child(Title(
			"03 / COLLECT",
			"A place for every idea",
			"Scroll through the sample list.",
		))
		.child(
			ScrollView()
				.class("gap-1 min-w-0 h-80 min-h-0 lg:h-auto lg:grow lg:shrink")
				.children(Fragment::new().with(previews)),
		)
}

/// A responsive studio rendered from native primitives on every adapter.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	View()
		.class("overflow-scroll w-full h-full lg:overflow-hidden bg-slate-100 text-slate-900")
		.child(StudioHeader(
			"LEPTOSKIT / GALLERY",
			"Component studio",
			"Try the controls, build a preview and browse the collection.",
		))
		.child(
			View()
				.class(
					"grid grid-cols-1 gap-4 p-3 pb-safe-offset-6 min-w-0 min-h-0 lg:p-6 lg:gap-5 lg:flex-1 lg:grid-cols-3 lg:grid-rows-1",
				)
				.child(Controls(state))
				.child(Composition(state))
				.child(Collection()),
		)
}
