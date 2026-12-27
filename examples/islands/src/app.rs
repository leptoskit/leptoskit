//! The page and its islands.

use std::sync::Arc;
use std::sync::OnceLock;

use leptoskit::components::Button;
use leptoskit::components::Slider;
use leptoskit::components::SliderState;
use leptoskit::reactive::ArcRwSignal;
use leptoskit::reactive::Get;
use leptoskit::reactive::Set;
use leptoskit::reactive::Update;
use leptoskit_web::HtmlElement;
use leptoskit_web::HtmlNode;
use leptoskit_web::MetaContext;
use leptoskit_web::VNode;
use leptoskit_web::compile_element;
use leptoskit_web::html;
use leptoskit_web::vdom::TreeScan;
use leptoskit_web::vdom::compile_html;
use serde::Deserialize;
use serde::Serialize;

/// Props serialized across the `Clap` island boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClapProps {
	/// Starting clap count rendered on the server and hydrated in the browser.
	pub start: u32,
}

/// Props serialized across the lazy OKLCH colour mixer island boundary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MixerProps {}

/// Registers every island component for selective browser hydration.
pub fn register_islands() {
	let clap_state: Arc<OnceLock<ArcRwSignal<u32>>> = Arc::new(OnceLock::new());
	leptoskit_web::register_island("Clap", move |props: ClapProps| {
		let claps = clap_state
			.get_or_init(|| ArcRwSignal::new(props.start))
			.clone();
		clap_vnode(&claps)
	});

	let mixer_state: Arc<OnceLock<MixerState>> = Arc::new(OnceLock::new());
	leptoskit_web::register_island("Mixer", move |_props: MixerProps| {
		let state = mixer_state.get_or_init(MixerState::new).clone();
		mixer_vnode(&state)
	});
}

fn set_document_head() {
	if let Some(meta) = MetaContext::current() {
		meta.set_title("Field notes");
		meta.add_link(
			html::link()
				.attr("rel", "stylesheet")
				.attr("href", "/style.css"),
		);
	}
}

/// Renders the `/` notes route with its document `<head>` metadata for SSR.
pub fn notes_page() -> HtmlNode {
	set_document_head();
	notes()
}

/// Renders the `/lab` colour lab route with its document `<head>` metadata for SSR.
pub fn lab_page() -> HtmlNode {
	set_document_head();
	lab()
}

/// A page of static prose with one island in it.
pub fn notes() -> HtmlNode {
	html::main()
		.class("notes")
		.child(html::p().class("kicker").text("Field notes"))
		.child(html::h1().text("Most of a page is just words."))
		.child(html::p().text(
			"This page rendered on the server. The headline, these paragraphs, and the \
			 layout around them are plain HTML: the browser shows them before any wasm \
			 arrives, and none of their code was compiled for the client.",
		))
		.child(
			html::p()
				.text(
					"The button below is an island. It is the only component on this page marked ",
				)
				.child(html::code().text("#[island]"))
				.text(
					", so it is the only one in the wasm bundle, and the only part of the page \
					 that hydrates.",
				),
		)
		.child(island_boundary(
			"Clap",
			&ClapProps { start: 3 },
			false,
			clap_html(3),
		))
		.child(
			html::p()
				.text("The ")
				.child(html::a().attr("href", "/lab").text("colour lab"))
				.text(" has a heavier island, marked ")
				.child(html::code().text("#[island(lazy)]"))
				.text(
					". Its code is split into its own wasm chunk, so this page never downloads it.",
				),
		)
		.into()
}

/// A page whose only island is lazy: its chunk loads here, and nowhere else.
pub fn lab() -> HtmlNode {
	html::main()
		.class("notes")
		.child(html::p().class("kicker").text("Colour lab"))
		.child(html::h1().text("This island loaded on demand."))
		.child(html::p().text(
			"The mixer below lives in a wasm chunk of its own. This page fetched it as \
			 the island hydrated; the notes page never does.",
		))
		.child(island_boundary(
			"Mixer",
			&MixerProps {},
			true,
			mixer_html(0.68, 0.17, 28.0, None),
		))
		.child(html::p().child(html::a().attr("href", "/").text("← Back to the notes")))
		.into()
}

fn island_boundary<P: Serialize>(name: &str, props: &P, lazy: bool, content: HtmlNode) -> HtmlNode {
	let props_json = serde_json::to_string(props).expect("island props must serialize to JSON");
	HtmlElement::new("lk-island")
		.attr("data-lk-island", name)
		.attr("data-lk-props", props_json)
		.attr_opt("data-lk-lazy", lazy.then_some("true"))
		.child(content)
		.into()
}

#[derive(Clone)]
struct MixerState {
	lightness: ArcRwSignal<f64>,
	chroma: ArcRwSignal<f64>,
	hue: ArcRwSignal<f64>,
}

impl MixerState {
	fn new() -> Self {
		Self {
			lightness: ArcRwSignal::new(0.68),
			chroma: ArcRwSignal::new(0.17),
			hue: ArcRwSignal::new(28.0),
		}
	}
}

fn mixer_vnode(state: &MixerState) -> VNode {
	let node = mixer_html(
		state.lightness.get(),
		state.chroma.get(),
		state.hue.get(),
		Some(state),
	);
	let mut stylesheets = Vec::new();
	let mut scan = TreeScan::default();
	compile_html(&node, &mut stylesheets, &mut scan)
}

fn mixer_html(lightness: f64, chroma: f64, hue: f64, state: Option<&MixerState>) -> HtmlNode {
	let colour = oklch_to_hex(lightness, chroma, hue);
	html::div()
		.class("mixer")
		.child(
			html::div()
				.class("swatch")
				.attr("style", format!("background:{colour}"))
				.child(html::code().text(colour)),
		)
		.child(mixer_slider(
			"Lightness",
			0.0,
			1.0,
			0.01,
			lightness,
			state.map(|s| s.lightness.clone()),
		))
		.child(mixer_slider(
			"Chroma",
			0.0,
			0.37,
			0.005,
			chroma,
			state.map(|s| s.chroma.clone()),
		))
		.child(mixer_slider(
			"Hue",
			0.0,
			360.0,
			1.0,
			hue,
			state.map(|s| s.hue.clone()),
		))
		.into()
}

fn mixer_slider(
	label: &'static str,
	min: f64,
	max: f64,
	step: f64,
	value: f64,
	signal: Option<ArcRwSignal<f64>>,
) -> HtmlNode {
	let slider_state = SliderState::new(min, max, value, Some(step))
		.unwrap_or_else(|_| SliderState::new(min, max, min, Some(step)).expect("valid slider"));
	let mut control = Slider(slider_state).aria_label(label);

	if let Some(signal) = signal {
		control = control.on_value_change(move |next| signal.set(next));
	}

	html::label()
		.child(html::span().text(label))
		.child(HtmlNode::native(control))
		.into()
}

fn clap_html(count: u32) -> HtmlNode {
	html::button()
		.attr("type", "button")
		.class("clap")
		.child(html::span().attr("aria-hidden", "true").text("✺"))
		.text(" Clap ")
		.child(html::span().class("count").text(count.to_string()))
		.into()
}

fn clap_vnode(claps: &ArcRwSignal<u32>) -> VNode {
	let node = clap_html(claps.get());
	let mut stylesheets = Vec::new();
	let mut scan = TreeScan::default();
	let mut vnode = compile_html(&node, &mut stylesheets, &mut scan);
	let claps = claps.clone();
	let button = compile_element(Button("Clap").on_press(move || {
		claps.update(|count| *count += 1);
	}));

	if let (VNode::Element(target), VNode::Element(source)) = (&mut vnode, button.root) {
		target.handlers = source.handlers;

		target.kind = source.kind;
	}

	vnode
}

/// An OKLCH colour as a `#rrggbb` sRGB hex string, clamped into gamut.
fn oklch_to_hex(lightness: f64, chroma: f64, hue_degrees: f64) -> String {
	let hue = hue_degrees.to_radians();
	// OKLab's opponent axes, then the long, medium, and short cone responses.
	let (green_red, blue_yellow) = (chroma * hue.cos(), chroma * hue.sin());
	let long = (lightness + 0.396_337_777_4 * green_red + 0.215_803_757_3 * blue_yellow).powi(3);
	let medium = (lightness - 0.105_561_345_8 * green_red - 0.063_854_172_8 * blue_yellow).powi(3);
	let short = (lightness - 0.089_484_177_5 * green_red - 1.291_485_548_0 * blue_yellow).powi(3);
	let linear = [
		4.076_741_662_1 * long - 3.307_711_591_3 * medium + 0.230_969_929_2 * short,
		-1.268_438_004_6 * long + 2.609_757_401_1 * medium - 0.341_319_396_5 * short,
		-0.004_196_086_3 * long - 0.703_418_614_7 * medium + 1.707_614_701_0 * short,
	];
	let [red, green, blue] = linear.map(|channel| {
		let encoded = if channel <= 0.003_130_8 {
			12.92 * channel
		} else {
			1.055 * channel.powf(1.0 / 2.4) - 0.055
		};

		(encoded.clamp(0.0, 1.0) * 255.0).round() as u8
	});
	format!("#{red:02x}{green:02x}{blue:02x}")
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_notes_page_renders_its_prose_around_the_clap_island() {
		let html = leptoskit_web::render_to_string(notes);
		assert!(html.contains("Most of a page is just words."), "{html}");
		assert!(html.contains(r#"<span class="count">3</span>"#), "{html}");
		assert!(html.contains(r#"href="/lab""#), "{html}");
	}

	#[test]
	fn the_lab_renders_the_mixer_at_its_starting_colour() {
		let html = leptoskit_web::render_to_string(lab);
		assert!(html.contains("This island loaded on demand."), "{html}");
		let start = oklch_to_hex(0.68, 0.17, 28.0);
		assert!(html.contains(&format!("<code>{start}</code>")), "{html}");
		assert!(html.contains(&format!("background:{start}")), "{html}");

		for label in ["Lightness", "Chroma", "Hue"] {
			assert!(html.contains(&format!("<span>{label}</span>")), "{html}");
		}

		assert_eq!(html.matches(r#"type="range""#).count(), 3, "{html}");
	}

	#[test]
	fn oklch_converts_to_srgb_and_clamps_out_of_gamut_colours() {
		assert_eq!(oklch_to_hex(0.0, 0.0, 0.0), "#000000");
		assert_eq!(oklch_to_hex(1.0, 0.0, 0.0), "#ffffff");
		// The OKLCH coordinates of sRGB red.
		assert_eq!(oklch_to_hex(0.627_955, 0.257_683, 29.233_885), "#ff0000");
		// Past either end of the lightness range every channel clamps.
		assert_eq!(oklch_to_hex(2.0, 0.0, 0.0), "#ffffff");
		assert_eq!(oklch_to_hex(-1.0, 0.0, 0.0), "#000000");
	}
}
