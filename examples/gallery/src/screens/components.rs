//! A shared primitive studio with controlled inputs and Tailwind compositions.

use leptoskit::prelude::*;

use crate::ScreenState;

/// A numbered card heading, with the card title as a level-two heading.
#[component]
fn Title(number: &'static str, heading: &'static str, detail: &'static str) -> Element {
	View()
		.class("gap-2")
		.child(Text(number).class("text-xs font-semibold text-indigo-600"))
		.child(Heading(2, heading).class("font-bold text-[22px] text-slate-900"))
		.child(Text(detail).class("text-sm text-slate-500"))
}

/// A small rounded label; `class` sets its colors.
#[component]
fn Pill(#[prop(into)] class: String, children: Children) -> Element {
	View()
		.class("justify-center items-center self-start py-0.5 px-1.5 font-semibold min-w-5 min-h-5 rounded-[10px] text-[11px]")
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
		.class("gap-4 p-4 bg-white rounded-xl")
		.child(Title(
			"01 / INPUT",
			"Make it yours",
			"Real controls. One shared state.",
		))
		.child(Separator())
		.child(
			View()
				.class("flex-row gap-3 items-center min-h-8")
				.child(Text("Haptic feedback").class("flex-1 min-w-0 text-sm"))
				.child(
					Switch(state.is_on("Haptics"))
						.accessibility_label("Haptic feedback")
						.on_toggle(state.set_switch("Haptics")),
				),
		)
		.child(
			View()
				.class("flex-row gap-3 items-center min-h-8")
				.child(
					Checkbox(state.is_on("Preview enabled"))
						.accessibility_label("Enable previews")
						.on_toggle(state.set_switch("Preview enabled")),
				)
				.child(Text("Enable previews").class("flex-1 min-w-0 text-sm")),
		)
		.child(Text("Density").class("text-xs font-semibold text-slate-500"))
		.child(
			View()
				.class("flex-row flex-wrap gap-3 items-center")
				.child(
					Radio(group.clone(), state.density() == 0)
						.accessibility_label("Comfortable")
						.on_toggle(state.select_density(0)),
				)
				.child(Text("Comfortable").class("text-sm"))
				.child(
					Radio(group, state.density() == 1)
						.accessibility_label("Compact")
						.on_toggle(state.select_density(1)),
				)
				.child(Text("Compact").class("text-sm")),
		)
		.child(
			View()
				.class("gap-2")
				.child(
					View()
						.class("flex-row justify-between")
						.child(Text("Volume").class("text-sm"))
						.child(
							Text(format!("{:.0}%", state.volume())).class("text-sm font-semibold"),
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
				.child(Text("Password").class("text-xs font-semibold text-slate-500"))
				.child(
					View()
						.class("p-2 w-full h-10 rounded-lg border border-slate-300")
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
				.child(Text("Syncing in the background").class("text-xs text-slate-500")),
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
		.class("gap-5 p-4 bg-white rounded-xl")
		.child(Title(
			"02 / COMPOSE",
			"Small pieces, more room",
			"Native primitives plus Tailwind.",
		))
		.child(
			View()
				.class(
					"overflow-hidden relative justify-center items-center bg-indigo-100 rounded-xl h-[148px]",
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
						.child(Text("1 share").class("text-xs text-slate-500")),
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
				.class("flex-row gap-3 p-4 text-white bg-indigo-600 rounded-xl")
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
				.class("flex-row gap-3 items-center p-2 rounded-xl min-h-12 bg-slate-50")
				.child(
					View()
						.class("justify-center items-center bg-rose-100 rounded-lg size-10")
						.child(
							Text(format!("{index:02}"))
								.class("text-xs font-semibold text-rose-700"),
						),
				)
				.child(
					View()
						.class("flex-1 gap-1 min-w-0 min-h-0")
						.child(
							Text(format!("Preview {index:02}"))
								.class("text-sm font-semibold text-slate-900"),
						)
						.child(Text("Ready to explore").class("text-xs text-slate-500")),
				)
				.child(Pill(
					"bg-slate-100 text-slate-500".into(),
					Fragment::new().with("NEW"),
				))
		})
		.collect::<Fragment>();

	View()
		.class("gap-5 p-4 bg-white rounded-xl")
		.child(Title(
			"03 / COLLECT",
			"A place for every idea",
			"An eager list with room to scroll.",
		))
		.child(
			ScrollView()
				.class("gap-3 min-w-0 h-80 min-h-0 lg:h-auto lg:grow lg:shrink")
				.children(Fragment::new().with(previews)),
		)
}

/// A responsive studio rendered from native primitives on every adapter.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	View()
		.class("overflow-scroll w-full h-full lg:overflow-hidden bg-slate-100 text-slate-900")
		.child(
			View()
				.class(
					"flex-row flex-wrap gap-3 items-center px-6 pb-3 bg-white pt-safe-offset-3 min-h-20",
				)
				.child(
					View()
						.class("flex-row flex-wrap flex-1 gap-3 items-center min-w-0")
						.child(Text("leptoskit").class("font-bold text-[22px] text-slate-900"))
						.child(Pill(
							"text-indigo-700 bg-indigo-100".into(),
							Fragment::new().with("COMPONENT STUDIO"),
						)),
				)
				.child(Text("Shared by design").class("text-sm text-slate-500")),
		)
		.child(
			View()
				.class(
					"grid grid-cols-1 gap-5 p-6 min-w-0 min-h-0 lg:flex-1 lg:grid-cols-3 lg:grid-rows-1",
				)
				.child(Controls(state))
				.child(Composition(state))
				.child(Collection()),
		)
		.child(
			View()
				.class(
					"flex-row flex-wrap gap-3 justify-between items-center px-6 pt-3 pb-safe-offset-3",
				)
				.child(Text("Primitives first. Helpers optional.").class("text-xs text-slate-500"))
				.child(Text("Native + Web").class("text-xs font-semibold text-indigo-600")),
		)
}
