//! Seeded artwork from skribble's Rust engine, served with the book.
//! Like kit.pina.rs, frames use non-scaling strokes in SVG masks so the
//! same ink follows the page palette at every screen size.
//!
//! Skribble's Notebook look draws with three pens, so a page's heaviest
//! lines are the things to press. How strong each pen's ink is comes from
//! the `--sk-line-*` colours in docs/src/theme/skribble.css.
use skribble_rough::DrawConfig;
use skribble_rough::DrawOptions;
use skribble_rough::FillOptions;
use skribble_rough::FillStyle;
use skribble_rough::Filler;
use skribble_rough::Generator;
use skribble_rough::PathElementOptions;
use skribble_rough::Point;
use skribble_rough::RoughSvgPaths;
use skribble_rough::Shape;
use skribble_rough::SketchOptions;

/// A surface's edge: cards, panels, tables, rules.
const SURFACE: f64 = 1.0;
/// A control at rest: fields and secondary buttons.
const CONTROL: f64 = 1.5;
/// A primary action, a selection, and the underlines that mark one.
const STRONG: f64 = 2.0;

fn generator(seed: i64, fill: FillStyle) -> Generator {
	let options = DrawOptions {
		seed,
		roughness: 1.2,
		..DrawOptions::default()
	};
	Generator::new(
		DrawConfig::new(options),
		Filler::new(
			fill,
			FillOptions {
				hachure_gap: 10.0,
				..FillOptions::default()
			},
			DrawConfig::new(options),
		),
	)
}

fn svg(paths: &RoughSvgPaths, width: f64, height: f64, pen: f64) -> String {
	let elements = paths.to_path_elements(&PathElementOptions {
		stroke: "#000",
		fill: "#000",
		stroke_width: pen,
		sketch_width: 1.5,
		non_scaling_stroke: true,
	});
	format!(
		r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {width} {height}" preserveAspectRatio="none">{elements}</svg>"#
	)
}

/// Generated assets shared by the public landing page and the entire book.
/// Names and seeds are stable, and the source tree stays read-only.
pub fn files() -> Vec<(String, Vec<u8>)> {
	let mut files = Vec::new();

	for variant in 1..=4 {
		for (name, width, height, weight) in [
			("box", 240.0, 120.0, CONTROL),
			("bold-box", 240.0, 120.0, STRONG),
			// A wide, short box for a field (the docs' search), whose wobble
			// would flatten out if a box were squeezed to its height.
			("field", 240.0, 48.0, CONTROL),
			("card", 320.0, 200.0, SURFACE),
			("circle", 120.0, 120.0, STRONG),
			("rule", 600.0, 12.0, SURFACE),
			("bold-rule", 600.0, 12.0, STRONG),
			("edge", 12.0, 600.0, SURFACE),
			("tile", 12.0, 600.0, SURFACE),
			("underline", 200.0, 40.0, STRONG),
		] {
			let mut pen = generator(variant * 101, FillStyle::None);

			let drawing = match name {
				"circle" => pen.ellipse(60.0, 60.0, 112.0, 112.0),
				// Horizontal rules run the full width of their strip just like
				// vertical edges: stretched across wide desktop boards, a 4/600
				// inset opened ~9px corner gaps.
				"rule" | "bold-rule" => pen.line(0.0, 6.0, 600.0, 6.0),
				// A side edge runs the full height of its strip: stretched over a
				// tall table, an inset of 4 of 600 grew with it and opened the
				// corners (10px short at 2400px), while from the strip's ends
				// the edge always crosses the top and bottom rules by 6px.
				"edge" => pen.line(6.0, 0.0, 6.0, 600.0),
				// A vertical edge that repeats down a page of any length: it
				// runs past both ends, so tiles meet without a gap.
				"tile" => pen.line(6.0, -6.0, 6.0, 606.0),
				"underline" => pen.curve(&[
					Point::new(3.0, 28.0),
					Point::new(70.0, 25.0),
					Point::new(140.0, 28.0),
					Point::new(197.0, 23.0),
				]),
				_ => pen.rectangle(4.0, 4.0, width - 8.0, height - 8.0),
			};

			let paths = RoughSvgPaths::from_drawable(&drawing);
			files.push((
				format!("{name}-{variant}.svg"),
				svg(&paths, width, height, weight).into_bytes(),
			));
		}
		let mut hatch = RoughSvgPaths::from_drawable(
			&generator(variant * 101, FillStyle::Hachure).rectangle(4.0, 4.0, 232.0, 112.0),
		);
		hatch.outline.clear();
		files.push((
			format!("hatch-{variant}.svg"),
			svg(&hatch, 240.0, 120.0, SURFACE).into_bytes(),
		));
	}
	for (name, width, height, color, seed) in [
		("brand-tall", 125.0, 290.0, "#fb6a50", 21),
		("brand-square", 125.0, 125.0, "#fb6a50", 22),
		("brand-mint", 125.0, 125.0, "#2feda1", 23),
	] {
		let options = SketchOptions {
			draw: DrawOptions {
				seed,
				roughness: 0.9,
				..DrawOptions::default()
			},
			fill: Some(color.into()),
			fill_style: Some(FillStyle::Solid),
			stroke: "#2a1a40".into(),
			stroke_width: 2.0,
			..SketchOptions::default()
		};
		let mark = skribble_rough::sketch(
			&[Shape::rounded_rectangle(
				6.0,
				6.0,
				width - 12.0,
				height - 12.0,
				12.0,
			)],
			&options,
		)
		.expect("fixed finite brand geometry");
		files.push((
			format!("{name}.svg"),
			mark.to_svg_string(width, height, None).into_bytes(),
		));
	}
	// The theme button's sun and moon, the docs header's own glyphs, as
	// masks for the landing page's header, which draws no inline SVG.
	for (name, shape) in [
		(
			"sun",
			r#"<circle cx="12" cy="12" r="4"/><path d="M12 2v2M12 20v2M4.9 4.9l1.4 1.4M17.7 17.7l1.4 1.4M2 12h2M20 12h2M4.9 19.1l1.4-1.4M17.7 6.3l1.4-1.4"/>"#,
		),
		(
			"moon",
			r#"<path d="M20 14.5A8 8 0 0 1 9.5 4a8 8 0 1 0 10.5 10.5Z"/>"#,
		),
	] {
		files.push((
			format!("{name}.svg"),
			format!(
				r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">{shape}</svg>"##
			)
			.into_bytes(),
		));
	}
	files
}
