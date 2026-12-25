use leptoskit_native::Color;
use leptoskit_native::FontWeight;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeProps;
use leptoskit_native::NativeSurface;
use leptoskit_native::StyleContext;
use leptoskit_native::Tailwind;
use leptoskit_native::TextAlign;
use leptoskit_native::Theme;
use leptoskit_native::components::Status;
use leptoskit_native::components::View;
use leptoskit_yoga::Align;
use leptoskit_yoga::AvailableSpace;
use leptoskit_yoga::BoxSizing;
use leptoskit_yoga::Dimension;
use leptoskit_yoga::Display;
use leptoskit_yoga::FlexDirection;
use leptoskit_yoga::FlexWrap;
use leptoskit_yoga::GridAutoFlow;
use leptoskit_yoga::GridLine;
use leptoskit_yoga::GridStyle;
use leptoskit_yoga::JustifyContent;
use leptoskit_yoga::Overflow;
use leptoskit_yoga::PositionType;
use leptoskit_yoga::Rect;
use leptoskit_yoga::Size;
use leptoskit_yoga::Style;
use leptoskit_yoga::TrackSizing;
use leptoskit_yoga::Yoga;

fn resolve(classes: &str) -> (Style, NativeProps) {
	resolve_at(classes, 800.0, 600.0, false)
}

fn close(actual: f32, expected: f32) {
	assert!(
		(actual - expected).abs() < 0.001,
		"expected {expected}, got {actual}"
	);
}

fn resolve_at(classes: &str, width: f32, height: f32, dark: bool) -> (Style, NativeProps) {
	let mut style = Style::default();
	let mut props = NativeProps::default();
	Tailwind::parse(classes).unwrap().apply(
		&mut style,
		&mut props,
		&StyleContext {
			viewport: Size::new(width, height),
			dark,
			..StyleContext::default()
		},
	);
	(style, props)
}

#[test]
fn normalizes_whitespace_duplicates_and_empty_classes() {
	let classes = Tailwind::parse(" p-4\nflex  p-4\tflex-col ").unwrap();
	assert_eq!(classes.classes(), "flex flex-col p-4");
	assert_eq!(classes, Tailwind::parse("flex-col flex p-4").unwrap());
	assert_eq!(Tailwind::parse(" \n\t").unwrap(), Tailwind::default());
	assert_eq!(Tailwind::default().css(), "");
}

#[test]
fn shorthand_axis_and_edge_precedence_is_independent_of_class_order() {
	let classes = "p-8 px-4 pt-1 m-6 mx-auto -mt-2 gap-8 gap-x-2";
	let reversed = classes
		.split_whitespace()
		.rev()
		.collect::<Vec<_>>()
		.join(" ");
	let (style, props) = resolve(classes);
	assert_eq!((style.clone(), props), resolve(&reversed));
	assert_eq!(style.padding.top, Dimension::Points(4.0));
	assert_eq!(style.padding.left, Dimension::Points(16.0));
	assert_eq!(style.padding.bottom, Dimension::Points(32.0));
	assert_eq!(style.margin.left, Dimension::Auto);

	assert_eq!(style.margin.top, Dimension::Points(-8.0));
	assert_eq!(style.margin.bottom, Dimension::Points(24.0));
	assert_eq!(style.gap.left, Dimension::Points(8.0));
	assert_eq!(style.gap.top, Dimension::Points(32.0));
}

#[test]
fn relative_units_resolve_on_the_correct_axis_and_stay_relative_in_css() {
	let (style, _) = resolve("w-[50vw] h-[25vh] min-w-[2rem] max-w-[75%] basis-1/3 size-8");
	assert_eq!(style.width, Dimension::Points(400.0));
	assert_eq!(style.height, Dimension::Points(150.0));
	assert_eq!(style.min_width, Dimension::Points(32.0));
	assert_eq!(style.max_width, Dimension::Percent(0.75));
	assert_eq!(style.flex_basis, Dimension::Percent(1.0 / 3.0));
	let css = Tailwind::parse("w-[50vw] h-[25vh] min-w-[2rem] max-w-[75%]")
		.unwrap()
		.css();

	for declaration in [
		"width:50vw;",
		"height:25vh;",
		"min-width:2rem;",
		"max-width:75%;",
	] {
		assert!(css.contains(declaration), "missing {declaration} in {css}");
	}
}

#[test]
fn flex_and_position_utilities_match_their_typed_contract() {
	let (style, _) = resolve(
		"flex flex-row-reverse flex-wrap-reverse flex-2 grow-0 shrink-0 justify-between items-end \
		 self-center content-around absolute inset-4 inset-x-8 -top-2 box-content",
	);
	assert_eq!(style.display, Display::Flex);
	assert_eq!(style.flex_direction, FlexDirection::RowReverse);
	assert_eq!(style.flex_wrap, FlexWrap::WrapReverse);
	close(style.flex_grow, 0.0);
	close(style.flex_shrink, 0.0);
	assert_eq!(style.flex_basis, Dimension::Percent(0.0));
	assert_eq!(style.justify_content, JustifyContent::SpaceBetween);

	assert_eq!(style.align_items, Align::FlexEnd);
	assert_eq!(style.align_self, Align::Center);
	assert_eq!(style.align_content, Align::SpaceAround);
	assert_eq!(style.position, PositionType::Absolute);
	assert_eq!(style.inset.top, Dimension::Points(-8.0));
	assert_eq!(style.inset.left, Dimension::Points(32.0));
	assert_eq!(style.inset.bottom, Dimension::Points(16.0));
	assert_eq!(style.box_sizing, BoxSizing::ContentBox);

	close(resolve("flex-2 grow").0.flex_grow, 1.0);
}

#[test]
fn breakpoints_are_inclusive_at_minimum_and_exclusive_at_maximum() {
	let classes = "w-4 sm:w-8 md:w-12 lg:w-16 xl:w-20 2xl:w-24 max-md:h-8 md:max-xl:h-12 xl:h-16";

	for (width, expected_width, expected_height) in [
		(639.0, 16.0, 32.0),
		(640.0, 32.0, 32.0),
		(768.0, 48.0, 48.0),
		(1024.0, 64.0, 48.0),
		(1280.0, 80.0, 64.0),
		(1536.0, 96.0, 64.0),
	] {
		let (style, _) = resolve_at(classes, width, 600.0, false);
		assert_eq!(style.width, Dimension::Points(expected_width));
		assert_eq!(style.height, Dimension::Points(expected_height));
	}
}

#[test]
fn dark_variants_and_important_rules_share_native_and_css_precedence() {
	let classes = "p-4 dark:p-8 md:p-12 md:dark:pt-2 p-1!";
	assert_eq!(
		resolve_at(classes, 1000.0, 600.0, true).0.padding.top,
		Dimension::Points(4.0)
	);
	assert_eq!(
		resolve_at(classes, 1000.0, 600.0, false).0.padding.top,
		Dimension::Points(4.0)
	);
	assert_eq!(resolve("!p-8 pt-1").0.padding.top, Dimension::Points(32.0));
	let css = Tailwind::parse(classes).unwrap().css();
	assert!(css.contains("@media (prefers-color-scheme:dark)"));
	assert!(css.contains("@media (width>=48rem)"));
	assert!(css.contains("padding-top:0.25rem!important;"));
}

#[test]
fn active_rules_apply_only_while_held_and_outrank_other_conditions() {
	let classes = Tailwind::parse(
		"bg-blue-600 md:bg-blue-500 active:bg-blue-800 dark:active:bg-blue-900 opacity-90! \
		 active:opacity-50",
	)
	.unwrap();
	let apply = |active, dark| {
		let mut style = Style::default();
		let mut props = NativeProps::default();
		classes.apply(
			&mut style,
			&mut props,
			&StyleContext {
				viewport: Size::new(1000.0, 600.0),
				dark,
				active,
				..StyleContext::default()
			},
		);
		props
	};
	let background = |class: &str| resolve(class).1.background;
	assert_eq!(apply(false, false).background, background("bg-blue-500"));
	// Pressed rules beat wider breakpoints, as `:active`'s extra specificity
	// does in CSS, and dark pressed rules beat light ones.
	assert_eq!(apply(true, false).background, background("bg-blue-800"));
	assert_eq!(apply(true, true).background, background("bg-blue-900"));
	// Important rules still win over pressed ones.
	assert_eq!(apply(true, false).opacity, Some(0.9));

	let css = classes.css();
	assert!(css.contains(".active\\3a bg-blue-800:active:not([aria-disabled=true]){"));
	assert!(css.contains(
		"@media (prefers-color-scheme:dark){:where(:root:not([data-lk-appearance=light])) \
		 .dark\\3a active\\3a bg-blue-900:active"
	));
	assert!(
		css.find(".md\\3a bg-blue-500{").unwrap() < css.find("active\\3a bg-blue-800").unwrap(),
		"pressed rules follow responsive ones: {css}"
	);
	assert_eq!(
		Tailwind::parse("active:p-4 p-2").unwrap(),
		Tailwind::parse("p-2  active:p-4").unwrap()
	);
}

#[test]
fn viewport_and_appearance_changes_reuse_the_parsed_rules() {
	let classes = Tailwind::parse("w-[50vw] dark:bg-black md:rounded-lg").unwrap();
	let mut style = Style::default();
	let mut props = NativeProps::default();
	classes.apply(
		&mut style,
		&mut props,
		&StyleContext {
			viewport: Size::new(400.0, 600.0),
			dark: false,
			..StyleContext::default()
		},
	);
	assert_eq!(style.width, Dimension::Points(200.0));
	assert_eq!(props.background, None);
	let mut style = Style::default();
	let mut props = NativeProps::default();

	classes.apply(
		&mut style,
		&mut props,
		&StyleContext {
			viewport: Size::new(1000.0, 600.0),
			dark: true,
			..StyleContext::default()
		},
	);
	assert_eq!(style.width, Dimension::Points(500.0));
	assert_eq!(props.background, Some(Color::rgba(0, 0, 0, 255)));
	assert_eq!(props.corner_radius, Some(8.0));
}

#[test]
fn grid_declarations_preserve_unrelated_base_fields_and_use_minmax_zero_fr() {
	let mut style = Style {
		grid: Some(Box::new(GridStyle {
			auto_rows: TrackSizing::Points(50.0),
			..GridStyle::default()
		})),
		..Style::default()
	};
	let mut props = NativeProps::default();
	Tailwind::parse(
		"grid grid-cols-3 grid-rows-2 col-span-2 row-span-2 grid-flow-col-dense \
		 justify-items-center justify-self-end",
	)
	.unwrap()
	.apply(&mut style, &mut props, &StyleContext::default());
	let grid = style.grid.unwrap();
	assert_eq!(grid.auto_rows, TrackSizing::Points(50.0));
	assert_eq!(grid.auto_flow, GridAutoFlow::ColumnDense);
	assert_eq!(grid.justify_items, Align::Center);
	assert_eq!(grid.justify_self, Align::FlexEnd);

	assert_eq!(grid.column.end, GridLine::Span(2));
	assert_eq!(grid.row.end, GridLine::Span(2));
	assert_eq!(grid.template_columns.len(), 3);

	for track in &grid.template_columns {
		let TrackSizing::MinMax(bounds) = track else {
			panic!("Tailwind tracks must use minmax(0,1fr)")
		};
		assert_eq!(bounds.min, TrackSizing::Points(0.0));
		assert_eq!(bounds.max, TrackSizing::Fraction(1.0));
	}

	assert_eq!(grid.template_rows.len(), 2);
}

#[test]
fn arbitrary_grid_tracks_repeat_and_signed_lines_are_typed() {
	let (style, _) = resolve(
		"grid grid-cols-[100px_repeat(2,minmax(0,1fr))_25%] grid-rows-[auto_2rem] auto-rows-fr \
		 col-span-full col-start-2 -col-end-1 row-start-[-2]",
	);
	let grid = style.grid.unwrap();
	assert_eq!(grid.template_columns.len(), 4);
	assert_eq!(grid.template_columns[0], TrackSizing::Points(100.0));
	assert_eq!(grid.template_columns[3], TrackSizing::Percent(0.25));
	assert_eq!(
		grid.template_rows,
		vec![TrackSizing::Auto, TrackSizing::Points(32.0)]
	);
	assert_eq!(grid.column.start, GridLine::Line(2));
	assert_eq!(grid.column.end, GridLine::Line(-1));

	assert_eq!(grid.row.start, GridLine::Line(-2));
}

#[test]
fn compiled_utilities_drive_real_layout() {
	let mut yoga = Yoga::new();
	let root = yoga.create_node();
	let first = yoga.create_node();
	let second = yoga.create_node();
	yoga.set_style(root, resolve("flex-row w-64 h-16 p-4 gap-4").0);
	yoga.set_style(first, resolve("flex-1").0);
	yoga.set_style(second, resolve("w-8").0);
	yoga.insert_child(root, first, 0);

	yoga.insert_child(root, second, 1);
	yoga.calculate_layout(
		root,
		Size::new(
			AvailableSpace::Definite(800.0),
			AvailableSpace::Definite(600.0),
		),
	);
	close(yoga.layout(first).x, 16.0);
	close(yoga.layout(first).width, 176.0);
	close(yoga.layout(second).x, 208.0);
	close(yoga.layout(second).width, 32.0);
}

#[test]
fn grid_cols_gap_and_span_match_css_grid_geometry() {
	let mut yoga = Yoga::new();
	let root = yoga.create_node();
	yoga.set_style(
		root,
		resolve("grid grid-cols-3 grid-rows-2 w-[400px] h-[200px] p-4 gap-4").0,
	);
	let mut cells = Vec::new();

	for _ in 0..6 {
		let cell = yoga.create_node();
		yoga.set_style(cell, Style::default());
		yoga.insert_child(root, cell, cells.len());

		cells.push(cell);
	}

	yoga.calculate_layout(
		root,
		Size::new(
			AvailableSpace::Definite(400.0),
			AvailableSpace::Definite(200.0),
		),
	);
	// Matches Chrome with rem=16: padding 16, gap 16, three equal columns.
	close(yoga.layout(cells[0]).x, 16.0);
	close(yoga.layout(cells[0]).y, 16.0);
	close(yoga.layout(cells[0]).width, 112.0);
	close(yoga.layout(cells[0]).height, 76.0);
	close(yoga.layout(cells[1]).x, 144.0);
	close(yoga.layout(cells[2]).x, 272.0);
	close(yoga.layout(cells[3]).y, 108.0);

	let mut span = Yoga::new();
	let container = span.create_node();
	span.set_style(
		container,
		resolve("grid grid-cols-4 grid-rows-3 w-[400px] h-[240px] gap-2").0,
	);
	let wide = span.create_node();
	span.set_style(wide, resolve("col-span-2 row-span-2").0);
	span.insert_child(container, wide, 0);
	let start = span.create_node();
	span.set_style(start, resolve("col-start-3").0);

	span.insert_child(container, start, 1);
	span.calculate_layout(
		container,
		Size::new(
			AvailableSpace::Definite(400.0),
			AvailableSpace::Definite(240.0),
		),
	);
	close(span.layout(wide).width, 196.0);
	// Two of three 224 px rows plus a gap: Chrome sizes tracks in 1/64 px
	// layout units, so each row is 74 + 42/64 px rather than an exact third.
	close(span.layout(wide).height, 157.328_13);
	close(span.layout(start).x, 204.0);
}

#[test]
fn typography_colors_borders_and_opacity_resolve_for_native_and_web() {
	let (style, props) = resolve(
		"text-2xl font-semibold text-center text-[#1234] bg-blue-500/50 border-2 border-[#abc] \
		 rounded-xl opacity-[0.9]",
	);
	assert_eq!(props.font_size, Some(24.0));
	assert_eq!(props.font_weight, Some(FontWeight::Semibold));
	assert_eq!(props.text_align, Some(TextAlign::Center));
	assert_eq!(props.color, Some(Color::rgba(0x11, 0x22, 0x33, 0x44)));
	assert_eq!(props.background.unwrap().alpha(), 128);
	assert_eq!(props.border_width, Some(2.0));
	assert_eq!(props.border_color, Some(Color::rgba(0xaa, 0xbb, 0xcc, 255)));

	assert_eq!(props.corner_radius, Some(12.0));
	assert_eq!(props.opacity, Some(0.9));
	close(style.border.top, 2.0);
	assert!(
		Tailwind::parse("border-2")
			.unwrap()
			.css()
			.contains("border-width:2px;border-style:solid;")
	);
}

#[test]
fn border_defaults_follow_current_text_color_without_replacing_explicit_color() {
	let (_, props) = resolve("border text-red-500");
	assert_eq!(props.border_color, props.color);
	assert_eq!(
		resolve("border").1.border_color,
		Some(Color::rgba(0, 0, 0, 255))
	);
	let mut style = Style::default();
	let color = Color::rgba(1, 2, 3, 255);
	let mut props = NativeProps {
		rare: leptoskit_native::RareProps {
			border_color: Some(color),
			..leptoskit_native::RareProps::default()
		}
		.into(),
		..NativeProps::default()
	};
	Tailwind::parse("border-2")
		.unwrap()
		.apply(&mut style, &mut props, &StyleContext::default());
	assert_eq!(props.border_color, Some(color));
}

#[test]
fn color_opacity_modifiers_preserve_transparent_and_existing_alpha() {
	assert_eq!(
		resolve("bg-transparent/50").1.background,
		Some(Color::rgba(0, 0, 0, 0))
	);
	assert_eq!(
		resolve("bg-[#1234]/50").1.background,
		Some(Color::rgba(0x11, 0x22, 0x33, 0x22))
	);
}

#[test]
fn css_var_colors_emit_var_and_resolve_through_theme_or_fallback() {
	Theme::clear();
	let parsed =
		Tailwind::parse("bg-[var(--brand)] text-[var(--ink,#112233)] border-[var(--line,black)]")
			.expect("var colors parse");
	let css = parsed.css();
	assert!(css.contains("background-color:var(--brand);"), "{css}");
	assert!(css.contains("color:var(--ink,#112233ff);"), "{css}");
	assert!(css.contains("border-color:var(--line,#000000ff);"), "{css}");
	assert!(
		css.contains("--lk-border-color:var(--line,#000000ff);"),
		"{css}"
	);

	let (_, without_theme) = resolve("bg-[var(--brand)] text-[var(--ink,#112233)]");
	assert_eq!(without_theme.background, None);
	assert_eq!(
		without_theme.color,
		Some(Color::rgba(0x11, 0x22, 0x33, 0xff))
	);

	Theme::set_color("--brand", Color::rgba(0xaa, 0xbb, 0xcc, 0xff));
	let (_, with_theme) = resolve("bg-[var(--brand)]");
	assert_eq!(
		with_theme.background,
		Some(Color::rgba(0xaa, 0xbb, 0xcc, 0xff))
	);
	assert_eq!(Theme::css(), ":root{--brand:#aabbccff;}");
	Theme::clear();
}

#[test]
fn css_var_opacity_nested_fallback_and_length_tokens() {
	use leptoskit_native::ThemeLength;
	use leptoskit_yoga::Dimension;

	Theme::clear();
	let opacity = Tailwind::parse("bg-[var(--brand)]/50").expect("opacity on var");
	assert!(
		opacity
			.css()
			.contains("background-color:color-mix(in srgb,var(--brand) 50%,transparent);"),
		"{}",
		opacity.css()
	);
	Theme::set_color("--brand", Color::rgba(0xaa, 0xbb, 0xcc, 0xff));
	assert_eq!(
		resolve("bg-[var(--brand)]/50").1.background,
		Some(Color::rgba(0xaa, 0xbb, 0xcc, 0x80))
	);

	let nested = Tailwind::parse("bg-[var(--brand,var(--ink,#112233))]").expect("nested var");
	assert!(
		nested
			.css()
			.contains("background-color:var(--brand,var(--ink,#112233ff));"),
		"{}",
		nested.css()
	);
	Theme::clear();
	assert_eq!(
		resolve("bg-[var(--brand,var(--ink,#112233))]").1.background,
		Some(Color::rgba(0x11, 0x22, 0x33, 0xff))
	);

	Theme::set_length("gap", ThemeLength::Px(16.0));
	let length = Tailwind::parse("w-[var(--gap)] p-[var(--pad,8px)]").expect("length var");
	assert!(
		length.css().contains("width:var(--gap);"),
		"{}",
		length.css()
	);
	assert!(
		length.css().contains("padding-top:var(--pad,8px);"),
		"{}",
		length.css()
	);
	let (style, _) = resolve("w-[var(--gap)] p-[var(--pad,8px)]");
	assert_eq!(style.width, Dimension::Points(16.0));
	assert_eq!(style.padding.top, Dimension::Points(8.0));
	Theme::clear();
}

#[test]
fn full_default_palette_is_available_including_v43_neutrals() {
	for family in [
		"red", "orange", "amber", "yellow", "lime", "green", "emerald", "teal", "cyan", "sky",
		"blue", "indigo", "violet", "purple", "fuchsia", "pink", "rose", "slate", "gray", "zinc",
		"neutral", "stone", "mauve", "olive", "mist", "taupe",
	] {
		for shade in [50, 100, 200, 300, 400, 500, 600, 700, 800, 900, 950] {
			assert!(
				Tailwind::parse(&format!("bg-{family}-{shade}")).is_ok(),
				"missing {family}-{shade}"
			);
		}
	}
	assert_eq!(resolve("bg-red-500").1.background, Color::hex("#fb2c36"));
}

#[test]
fn css_escapes_leading_digits_variants_fractions_and_arbitrary_values() {
	let css = Tailwind::parse("2xl:w-1/2 md:bg-[#123] p-4!")
		.unwrap()
		.css_scoped("[data-lk-style=\"abc\"]");
	assert!(css.contains(":where([data-lk-style=\"abc\"]).\\32 xl\\3a w-1\\2f 2"));
	assert!(css.contains("md\\3a bg-\\5b \\23 123\\5d "));
	assert!(css.contains("p-4\\21 "));
	assert!(css.contains("@media (width>=96rem)"));
	assert!(css.contains("width:50%;"));
}

#[test]
fn unsupported_syntax_and_inactive_utilities_are_errors() {
	for utility in [
		"block",
		"contents",
		"inline-flex",
		"items-baseline",
		"font-heavy",
		"border-x-red-500",
		"hover:p-4",
		"hover:translate-x-1",
		"focus:bg-black",
		"group-hover:bg-black",
		"active:",
		"dark:md:made-up",
		"w-[calc(100%-1px)]",
		"bg-[url(https://example.com/a.png)]",
		"bg-[var(--brand,var(--mid,var(--deep)))]",
		"[color:red]",
		"md:max-sm:p-4",
		"p-[10px",
		"p-[[1px]]",
		"p-1]",
		"p-[</style>]",
		"dark:",
	] {
		let error = Tailwind::parse(utility).expect_err(utility);
		assert_eq!(error.class, utility);
		assert_ne!(error.reason, "");
		assert!(error.to_string().contains(utility));
	}
}

#[test]
fn invalid_numbers_ranges_units_and_grid_arguments_are_rejected() {
	for utility in [
		"p-[NaNpx]",
		"w-[infpx]",
		"h-[1e40px]",
		"p-[-1px]",
		"w-[-1%]",
		"-p-4",
		"gap-[-2rem]",
		"-gap-4",
		"-m-auto",
		"w-1/0",
		"w-[-1rem]",
		"opacity-101",
		"opacity-[-0.1]",
		"opacity-[NaN]",
		"bg-red-500/101",
		"bg-[#zzzzzz]",
		"rounded-[-1px]",
		"border-[-1px]",
		"text-[-1rem]",
		"grow-[-2]",
		"shrink-[NaN]",
		"grid-cols-0",
		"grid-cols-257",
		"grid-cols-[repeat(0,1fr)]",
		"grid-cols-[repeat(99999999,1fr)]",
		"grid-cols-[minmax(1fr,2fr)]",
		"grid-cols-[minmax(0,,1fr)]",
		"grid-cols-[minmax(0,)]",
		"grid-cols-[-1px]",
		"col-span-0",
		"col-start-0",
		"-col-start-10001",
		"aspect-0",
		"aspect-1/0",
	] {
		assert!(
			Tailwind::parse(utility).is_err(),
			"unexpectedly accepted {utility}"
		);
	}
}

#[test]
fn overflow_and_hidden_are_explicit_layout_declarations() {
	assert_eq!(resolve("overflow-hidden").0.overflow, Overflow::Hidden);
	assert_eq!(resolve("overflow-scroll").0.overflow, Overflow::Scroll);
	assert_eq!(resolve("overflow-visible").0.overflow, Overflow::Visible);
	assert_eq!(resolve("hidden").0.display, Display::None);
}

#[test]
fn active_display_and_overflow_classes_override_typed_visibility_flags() {
	for display in ["flex", "grid"] {
		let mut style = Style {
			display: Display::None,
			overflow: Overflow::Hidden,
			..Style::default()
		};
		let mut props = NativeProps {
			hidden: Some(true),
			clip: Some(true),
			..NativeProps::default()
		};
		Tailwind::parse(&format!("{display} overflow-visible"))
			.unwrap()
			.apply(&mut style, &mut props, &StyleContext::default());
		assert_eq!(props.hidden, Some(false));
		assert_eq!(props.clip, Some(false));
		assert_ne!(style.display, Display::None);
		assert_eq!(style.overflow, Overflow::Visible);
	}

	let (_, props) = resolve("hidden overflow-hidden");
	assert_eq!(props.hidden, Some(true));
	assert_eq!(props.clip, Some(true));
	assert_eq!(resolve("overflow-scroll").1.clip, Some(true));
}

#[test]
fn inactive_display_and_overflow_classes_retain_typed_visibility_flags() {
	let mut style = Style {
		display: Display::None,
		overflow: Overflow::Hidden,
		..Style::default()
	};
	let mut props = NativeProps {
		hidden: Some(true),
		clip: Some(true),
		..NativeProps::default()
	};
	Tailwind::parse("md:flex md:overflow-visible")
		.unwrap()
		.apply(
			&mut style,
			&mut props,
			&StyleContext {
				viewport: Size::new(400.0, 600.0),
				dark: false,
				..StyleContext::default()
			},
		);
	assert_eq!(props.hidden, Some(true));
	assert_eq!(props.clip, Some(true));
	assert_eq!(style.display, Display::None);
	assert_eq!(style.overflow, Overflow::Hidden);
}

#[test]
fn maximum_none_clears_typed_constraints_and_emits_valid_css() {
	let classes = Tailwind::parse("max-w-none max-h-none w-auto h-[auto] basis-auto").unwrap();
	let mut style = Style {
		max_width: Dimension::Points(300.0),
		max_height: Dimension::Points(200.0),
		..Style::default()
	};
	classes.apply(
		&mut style,
		&mut NativeProps::default(),
		&StyleContext::default(),
	);
	assert_eq!(style.max_width, Dimension::Auto);
	assert_eq!(style.max_height, Dimension::Auto);
	assert_eq!(style.width, Dimension::Auto);
	assert_eq!(style.height, Dimension::Auto);
	assert_eq!(style.flex_basis, Dimension::Auto);

	let css = classes.css();
	assert!(css.contains("max-width:none;"));
	assert!(css.contains("max-height:none;"));
	assert!(css.contains("width:auto;"));
	assert!(css.contains("height:auto;"));
	assert!(!css.contains("max-width:auto;"));
	assert!(!css.contains("max-height:auto;"));

	for utility in [
		"max-w-auto",
		"max-h-auto",
		"min-w-auto",
		"min-h-auto",
		"max-w-[auto]",
		"min-h-[auto]",
	] {
		assert!(
			Tailwind::parse(utility).is_err(),
			"unexpectedly accepted {utility}"
		);
	}
}

#[test]
fn numeric_bounds_cover_conversions_and_computed_fractions() {
	for utility in [
		"w-3e38/1",
		"w-[3e38vw]",
		"w-[3e38%]",
		"h-[3e38vh]",
		"w-1000000/0.00001",
		"p-1000001",
		"w-[1000001rem]",
		"aspect-[0.0000000001]",
		"aspect-[-1/-2]",
	] {
		assert!(
			Tailwind::parse(utility).is_err(),
			"unexpectedly accepted {utility}"
		);
	}

	let classes = Tailwind::parse("w-1000000/1 h-[1000000%] p-[1000000rem]").unwrap();
	let css = classes.css();
	assert!(css.contains("width:100000000%;"));
	assert!(css.contains("height:1000000%;"));
	assert!(!css.contains("inf"));
	assert!(!css.contains("NaN"));
}

#[test]
fn viewport_unit_resolution_stays_finite_at_extreme_runtime_inputs() {
	let classes = Tailwind::parse("w-[1000000vw] h-[1000000vh] -left-[1000000vw]").unwrap();
	let mut style = Style::default();
	classes.apply(
		&mut style,
		&mut NativeProps::default(),
		&StyleContext {
			viewport: Size::new(f32::MAX, f32::MAX),
			dark: false,
			..StyleContext::default()
		},
	);

	for dimension in [style.width, style.height, style.inset.left] {
		assert!(
			matches!(dimension, Dimension::Points(value) if value.is_finite() && value.abs() <= 1_000_000_000.0)
		);
	}

	for viewport in [f32::INFINITY, f32::NAN, -100.0] {
		let mut style = Style::default();
		classes.apply(
			&mut style,
			&mut NativeProps::default(),
			&StyleContext {
				viewport: Size::new(viewport, viewport),
				dark: false,
				..StyleContext::default()
			},
		);
		assert_eq!(style.width, Dimension::Points(0.0));
		assert_eq!(style.height, Dimension::Points(0.0));
		assert_eq!(style.inset.left, Dimension::Points(0.0));
	}
}

#[test]
fn safe_area_padding_resolves_host_insets_per_edge_and_emits_env_css() {
	let classes = Tailwind::parse("px-safe pt-safe-offset-6 pb-safe-offset-[30px] p-4").unwrap();
	let resolve_with = |safe_area| {
		let mut style = Style::default();
		classes.apply(
			&mut style,
			&mut NativeProps::default(),
			&StyleContext {
				safe_area,
				..StyleContext::default()
			},
		);
		style.padding
	};

	let padding = resolve_with(Rect::all_edges(47.0, 8.0, 34.0, 12.0));
	assert_eq!(padding.top, Dimension::Points(71.0));
	assert_eq!(padding.right, Dimension::Points(8.0));
	assert_eq!(padding.bottom, Dimension::Points(64.0));
	assert_eq!(padding.left, Dimension::Points(12.0));

	// A window without system UI keeps only the offsets.
	let padding = resolve_with(Rect::default());
	assert_eq!(padding.top, Dimension::Points(24.0));
	assert_eq!(padding.left, Dimension::Points(0.0));

	let padding = resolve_with(Rect::all_edges(f32::NAN, -5.0, f32::INFINITY, f32::MAX));
	assert_eq!(padding.top, Dimension::Points(24.0));
	assert_eq!(padding.right, Dimension::Points(0.0));
	assert_eq!(padding.bottom, Dimension::Points(30.0));
	assert_eq!(padding.left, Dimension::Points(1_000_000_000.0));

	let css = classes.css();
	assert!(css.contains("padding-left:env(safe-area-inset-left);"));
	assert!(css.contains("padding-right:env(safe-area-inset-right);"));
	assert!(css.contains("padding-top:calc(env(safe-area-inset-top) + 1.5rem);"));
	assert!(css.contains("padding-bottom:calc(env(safe-area-inset-bottom) + 30px);"));

	for utility in [
		"-pt-safe",
		"pt-safe-offset-[10%]",
		"pt-safe-offset-auto",
		"pt-safe-offset--1",
		"pt-safe-4",
		"mt-safe",
		"top-safe",
	] {
		assert!(
			Tailwind::parse(utility).is_err(),
			"`{utility}` should be rejected"
		);
	}
}

#[test]
fn edge_borders_and_italics_resolve_for_native() {
	let (style, props) = resolve("border-l-2 border-t italic");
	assert_eq!(props.border_width, None);
	let edges = props.border_widths.unwrap();
	assert_eq!(
		(edges.top, edges.right, edges.bottom, edges.left),
		(1.0, 0.0, 0.0, 2.0)
	);
	close(style.border.left, 2.0);
	close(style.border.right, 0.0);
	assert_eq!(props.italic, Some(true));
	assert_eq!(props.border_edges(), edges);

	// Per-edge widths need a stroke color the same way a uniform `border`
	// does, so backends that paint `border_edges` can see the ink.
	assert_eq!(props.border_color, Some(Color::rgba(0, 0, 0, 255)));

	assert!(props.is_custom_drawn());

	let (style, props) = resolve("border-x-[3px] border-y-4");
	let edges = props.border_widths.unwrap();
	assert_eq!(
		(edges.top, edges.right, edges.bottom, edges.left),
		(4.0, 3.0, 4.0, 3.0)
	);
	close(style.border.bottom, 4.0);

	// Edge utilities outrank the uniform width whatever the class order, as
	// in Tailwind's stylesheet.
	let edges = resolve("border-l-4 border-2").1.border_edges();
	assert_eq!((edges.top, edges.left), (2.0, 4.0));
	let edges = resolve("border border-l-4").1.border_edges();
	assert_eq!((edges.top, edges.left), (1.0, 4.0));

	assert_eq!(resolve("italic not-italic").1.italic, Some(false));
	assert!(Tailwind::parse("border-q-2").is_err());
	assert!(Tailwind::parse("border-l-[nope]").is_err());
}

#[test]
fn arbitrary_breakpoints_follow_the_viewport_natively() {
	assert_eq!(
		resolve_at("hidden min-[968px]:flex", 960.0, 600.0, false)
			.0
			.display,
		Display::None
	);
	assert_eq!(
		resolve_at("hidden min-[968px]:flex", 968.0, 600.0, false)
			.0
			.display,
		Display::Flex
	);
	assert_eq!(
		resolve_at("max-[968px]:hidden", 967.0, 600.0, false)
			.0
			.display,
		Display::None
	);
}

#[test]
fn transform_utilities_build_one_transform() {
	use leptoskit_native::animation::Offset;

	let (_, props) = resolve("translate-x-4 -translate-y-1/2 scale-95 rotate-45");
	let transform = props.transform.expect("a transform");
	assert_eq!(transform.translate_x, Offset::points(16.0));
	assert_eq!(transform.translate_y, Offset::percent(-50.0));
	close(transform.scale_x, 0.95);
	close(transform.scale_y, 0.95);
	close(transform.rotate, 45.0);

	let (_, props) = resolve("scale-x-50 -rotate-[0.25turn]");
	let transform = props.transform.expect("a transform");
	close(transform.scale_x, 0.5);
	close(transform.scale_y, 1.0);
	close(transform.rotate, -90.0);

	// A transform that moves nothing is no transform at all.
	let (_, props) = resolve("translate-none scale-none rotate-none");
	assert_eq!(props.transform, None);
}

#[test]
fn arbitrary_transform_values_and_single_axes() {
	use leptoskit_native::animation::Offset;

	let (_, props) = resolve("scale-y-[1.5] rotate-[17deg] translate-x-[10px]");
	let transform = props.transform.expect("a transform");
	close(transform.scale_x, 1.0);
	close(transform.scale_y, 1.5);
	close(transform.rotate, 17.0);
	assert_eq!(transform.translate_x, Offset::points(10.0));

	let (_, props) = resolve("scale-[115%] -scale-x-100");
	let transform = props.transform.expect("a transform");
	close(transform.scale_x, -1.0);
	close(transform.scale_y, 1.15);
}

#[test]
fn motion_utilities_reject_what_platforms_cannot_run() {
	for utility in [
		"translate-x-auto",
		"scale-[-1]",
		"rotate-[1rad]",
		"duration-[4min]",
		"duration-[90s]",
		"delay-[70000ms]",
		"ease-[steps(4)]",
		"ease-[cubic-bezier(0.1,0.2,0.3)]",
		"ease-[cubic-bezier(1.5,0,0.5,1)]",
		"ease-[cubic-bezier(0,0,x,1)]",
		"animate-wiggle",
		"transition-shadow",
	] {
		let error = Tailwind::parse(utility).expect_err(utility);
		assert_ne!(error.reason, "", "{utility}");
	}

	assert!(Tailwind::parse("-transition").is_err());
}

#[test]
fn every_named_transition_and_easing_resolves() {
	use leptoskit_native::animation::Curve;
	use leptoskit_native::animation::Easing;
	use leptoskit_native::animation::Properties;

	for (classes, properties, easing) in [
		(
			"transition-colors ease-linear",
			Properties::COLORS,
			Easing::Linear,
		),
		(
			"transition-transform ease-in-out",
			Properties::TRANSFORM,
			Easing::EASE_IN_OUT,
		),
		("transition-all ease-in", Properties::ALL, Easing::EASE_IN),
		(
			"transition ease-[cubic-bezier(0.95,0.05,0.795,0.035)]",
			Properties::ALL,
			Easing::CubicBezier([0.95, 0.05, 0.795, 0.035]),
		),
	] {
		let (_, props) = resolve(classes);
		let transition = props
			.animation
			.clone()
			.and_then(|animation| animation.transition)
			.expect(classes);
		assert_eq!(transition.properties, properties, "{classes}");
		assert_eq!(transition.curve, Curve::timing(150.0, easing), "{classes}");
	}

	let (_, props) = resolve("transition duration-[0.4s] delay-[25ms]");
	let transition = props
		.animation
		.clone()
		.and_then(|animation| animation.transition)
		.expect("a transition");
	assert_eq!(transition.curve, Curve::timing(400.0, Easing::EASE_IN_OUT));
	close(transition.delay_ms, 25.0);
}

#[test]
fn transition_utilities_combine_in_any_order() {
	use leptoskit_native::animation::Curve;
	use leptoskit_native::animation::Easing;
	use leptoskit_native::animation::Properties;

	for classes in [
		"transition-opacity duration-300 ease-out delay-75",
		"delay-75 ease-out duration-300 transition-opacity",
	] {
		let (_, props) = resolve(classes);
		let transition = props
			.animation
			.clone()
			.and_then(|animation| animation.transition)
			.expect("a transition");
		assert_eq!(transition.properties, Properties::OPACITY, "{classes}");
		assert_eq!(
			transition.curve,
			Curve::timing(300.0, Easing::EASE_OUT),
			"{classes}"
		);
		close(transition.delay_ms, 75.0);
	}

	let (_, props) = resolve("transition");
	let transition = props
		.animation
		.clone()
		.and_then(|animation| animation.transition);
	assert_eq!(
		transition.map(|transition| transition.curve),
		Some(Curve::DEFAULT)
	);

	// Timing without a transition animates nothing.
	let (_, props) = resolve("duration-300 ease-in");
	assert_eq!(props.animation, None);
	let (_, props) = resolve("transition-none duration-300");
	assert_eq!(props.animation, None);
}

#[test]
fn animate_presets_loop_on_the_platform() {
	use leptoskit_native::animation::Iterations;
	use leptoskit_native::animation::Keyframes;

	let (_, props) = resolve("animate-spin");
	let keyframes = props
		.animation
		.clone()
		.and_then(|animation| animation.keyframes)
		.expect("keyframes");
	assert_eq!(keyframes, Keyframes::spin());
	assert_eq!(keyframes.iterations, Iterations::Infinite);

	for (class, preset) in [
		("animate-ping", Keyframes::ping()),
		("animate-bounce", Keyframes::bounce()),
	] {
		let (_, props) = resolve(class);
		assert_eq!(
			props
				.animation
				.clone()
				.and_then(|animation| animation.keyframes),
			Some(preset),
			"{class}"
		);
	}

	let (_, props) = resolve_at("animate-pulse md:animate-none", 600.0, 800.0, false);
	assert!(
		props
			.animation
			.clone()
			.and_then(|animation| animation.keyframes)
			.is_some()
	);
	let (_, props) = resolve_at("animate-pulse md:animate-none", 1024.0, 768.0, false);
	assert_eq!(props.animation, None);
}

#[test]
fn starting_rules_become_an_entering_animation() {
	use leptoskit_native::animation::Curve;
	use leptoskit_native::animation::Easing;
	use leptoskit_native::animation::Offset;

	let (_, props) = resolve(
		"opacity-100 transition duration-500 ease-out starting:opacity-0 starting:translate-y-4",
	);
	assert_eq!(props.opacity, Some(1.0));
	assert_eq!(props.transform, None);
	let entering = props
		.animation
		.clone()
		.and_then(|animation| animation.entering)
		.expect("an entering animation");
	assert_eq!(entering.visual.opacity, Some(0.0));
	assert_eq!(
		entering
			.visual
			.transform
			.map(|transform| transform.translate_y),
		Some(Offset::points(16.0))
	);
	assert_eq!(entering.curve, Curve::timing(500.0, Easing::EASE_OUT));

	// Only what the transition animates enters.
	let (_, props) = resolve("transition-opacity starting:opacity-0 starting:scale-50");
	let entering = props
		.animation
		.clone()
		.and_then(|animation| animation.entering)
		.expect("an entering animation");
	assert_eq!(entering.visual.opacity, Some(0.0));
	assert_eq!(entering.visual.transform, None);

	// Without a transition, `starting:` does nothing, as in CSS.
	let (_, props) = resolve("starting:opacity-0");
	assert_eq!(props.opacity, None);
	assert_eq!(props.animation, None);

	// A starting look the transition does not animate enters at once.
	let (_, props) = resolve("transition-opacity starting:scale-50");
	assert_eq!(
		props
			.animation
			.clone()
			.and_then(|animation| animation.entering),
		None
	);
}

#[test]
fn flex_aspect_and_spacing_keywords_resolve() {
	let (style, _) = resolve("flex-auto");
	assert_eq!(style.flex_grow, 1.0);
	assert_eq!(style.flex_shrink, 1.0);
	assert_eq!(style.flex_basis, Dimension::Auto);

	let (style, _) = resolve("flex-initial");
	assert_eq!((style.flex_grow, style.flex_shrink), (0.0, 1.0));
	let (style, _) = resolve("flex-none");
	assert_eq!((style.flex_grow, style.flex_shrink), (0.0, 0.0));
	assert_eq!(resolve("grow").0.flex_grow, 1.0);
	assert_eq!(resolve("shrink").0.flex_shrink, 1.0);

	assert_eq!(resolve("aspect-auto").0.aspect_ratio, None);
	assert_eq!(resolve("aspect-square").0.aspect_ratio, Some(1.0));
	close(resolve("aspect-video").0.aspect_ratio.unwrap(), 16.0 / 9.0);
	close(resolve("aspect-[4/3]").0.aspect_ratio.unwrap(), 4.0 / 3.0);

	let (style, _) = resolve("pr-2 pb-3 pl-4");
	assert_eq!(
		(
			style.padding.right,
			style.padding.bottom,
			style.padding.left
		),
		(
			Dimension::Points(8.0),
			Dimension::Points(12.0),
			Dimension::Points(16.0)
		)
	);
	let (style, _) = resolve("my-2 mt-1 mr-3 mb-4 ml-5");
	assert_eq!(
		(
			style.margin.top,
			style.margin.right,
			style.margin.bottom,
			style.margin.left
		),
		(
			Dimension::Points(4.0),
			Dimension::Points(12.0),
			Dimension::Points(16.0),
			Dimension::Points(20.0)
		)
	);
	let (style, _) = resolve("right-2 bottom-3 left-4");
	assert_eq!(
		(style.inset.right, style.inset.bottom, style.inset.left),
		(
			Dimension::Points(8.0),
			Dimension::Points(12.0),
			Dimension::Points(16.0)
		)
	);
	let (style, _) = resolve("inset-x-2 inset-y-3");
	assert_eq!(
		(
			style.inset.left,
			style.inset.right,
			style.inset.top,
			style.inset.bottom
		),
		(
			Dimension::Points(8.0),
			Dimension::Points(8.0),
			Dimension::Points(12.0),
			Dimension::Points(12.0)
		)
	);

	assert_eq!(
		resolve("p-px").0.padding.top,
		Dimension::Points(1.0),
		"`px` alone is one pixel, not the x axis"
	);
}

#[test]
fn sizing_alignment_and_typography_utilities_resolve() {
	let (style, _) = resolve("w-screen h-screen");
	assert_eq!(style.width, Dimension::Points(800.0));
	assert_eq!(style.height, Dimension::Points(600.0));

	for (class, points) in [
		("max-w-3xs", 256.0),
		("max-w-2xs", 288.0),
		("max-w-xs", 320.0),
		("max-w-sm", 384.0),
		("max-w-md", 448.0),
		("max-w-lg", 512.0),
		("max-w-xl", 576.0),
		("max-w-2xl", 672.0),
		("max-w-3xl", 768.0),
		("max-w-4xl", 896.0),
		("max-w-5xl", 1024.0),
		("max-w-6xl", 1152.0),
		("max-w-7xl", 1280.0),
	] {
		assert_eq!(
			resolve(class).0.max_width,
			Dimension::Points(points),
			"{class}"
		);
	}

	let (style, _) = resolve("justify-items-center self-end content-between justify-self-stretch");
	let grid = style.grid.as_ref().expect("a grid");
	assert_eq!(grid.justify_items, Align::Center);
	assert_eq!(style.align_self, Align::FlexEnd);
	assert_eq!(style.align_content, Align::SpaceBetween);
	assert_eq!(grid.justify_self, Align::Stretch);
	assert_eq!(
		resolve("content-evenly").0.align_content,
		Align::SpaceEvenly
	);

	let (style, _) = resolve("place-items-center place-self-end");
	let grid = style.grid.as_ref().expect("a grid");
	assert_eq!(style.align_items, Align::Center);
	assert_eq!(grid.justify_items, Align::Center);
	assert_eq!(style.align_self, Align::FlexEnd);
	assert_eq!(grid.justify_self, Align::FlexEnd);

	for (class, size) in [
		("text-xs", 12.0),
		("text-sm", 14.0),
		("text-base", 16.0),
		("text-lg", 18.0),
		("text-xl", 20.0),
		("text-2xl", 24.0),
		("text-3xl", 30.0),
		("text-4xl", 36.0),
		("text-5xl", 48.0),
		("text-6xl", 60.0),
		("text-7xl", 72.0),
		("text-8xl", 96.0),
		("text-9xl", 128.0),
		("text-[14px]", 14.0),
	] {
		assert_eq!(resolve(class).1.font_size, Some(size), "{class}");
	}
}

#[test]
fn border_radius_and_placement_utilities_resolve() {
	for (class, radius) in [
		("rounded-none", 0.0),
		("rounded-xs", 2.0),
		("rounded-sm", 4.0),
		("rounded-md", 6.0),
		("rounded-lg", 8.0),
		("rounded-xl", 12.0),
		("rounded-2xl", 16.0),
		("rounded-3xl", 24.0),
		("rounded-4xl", 32.0),
		("rounded-full", 9999.0),
	] {
		assert_eq!(resolve(class).1.corner_radius, Some(radius), "{class}");
	}

	let edges = resolve("border-r border-b-2 border-l-4 border-x-8 border-y-[3px]")
		.1
		.border_edges();
	assert_eq!(
		(edges.top, edges.right, edges.bottom, edges.left),
		(3.0, 1.0, 2.0, 4.0),
		"single edges outrank the axis pairs"
	);

	let (style, _) = resolve("border-t");
	assert!(style.border.top > 0.0, "a bare edge utility is one pixel");

	assert_eq!(resolve("border-[3px]").1.border_width, Some(3.0));
	assert_eq!(resolve("opacity-[25%]").1.opacity, Some(0.25));
	assert!(
		resolve("bg-red-500/[25%]").1.background.is_some(),
		"an arbitrary color opacity modifier is valid"
	);
	assert_eq!(
		resolve("col-auto").0.grid.expect("grid style").column,
		leptoskit_yoga::GridPlacement::AUTO
	);
	assert_eq!(
		resolve("row-auto").0.grid.expect("grid style").row,
		leptoskit_yoga::GridPlacement::AUTO
	);
	assert_eq!(
		resolve("grid-cols-[repeat(2,minmax(0,1fr))]")
			.0
			.grid
			.expect("grid style")
			.template_columns
			.len(),
		2
	);
	assert_eq!(
		resolve("w-[var(--width,var(--fallback,2rem))]").0.width,
		Dimension::Points(32.0)
	);
	assert_eq!(
		resolve("rounded-[var(--radius,4px)]").1.corner_radius,
		Some(4.0)
	);

	assert_eq!(
		resolve("border-[length:var(--stroke,2px)]").1.border_width,
		Some(2.0)
	);
}

#[test]
fn malformed_values_report_their_reason() {
	for utility in [
		"p-[2em]",
		"p-[2vmin]",
		"bg-[var(--brand!)]",
		"-p-[var(--pad)]",
		"bg-[var(--brand]",
		"bg-[var(--a,var(--b,var(--c)))]",
		"bg-[var(nope)]",
		"bg-[var(--bad name)]",
		"w-[var(--a,var(--b,var(--c)))]",
		"justify-nope",
		"content-nope",
		"grid-flow-diagonal",
		"col-span-x",
		"col-under",
		"col-start-x",
		"grid-cols-[repeat(x,1fr)]",
		"grid-cols-[repeat(2,)]",
		"grid-cols-[]",
		"grid-cols-x",
		"grid-cols-[minmax(0,1fr,2fr)]",
		"grid-cols-[minmax(0,1fr,)]",
		"grid-cols-[repeat(2,1fr]",
	] {
		let error = Tailwind::parse(utility).expect_err(utility);
		assert!(
			!error.reason.is_empty(),
			"{utility} should name what is wrong"
		);
	}

	let too_many = format!("grid-cols-[{}]", "1fr ".repeat(257));
	assert!(Tailwind::parse(&too_many).is_err());
}

#[test]
fn theme_lengths_parse_and_install_without_losing_their_unit() {
	use std::collections::BTreeMap;

	use leptoskit_native::ThemeLength;

	for (text, css) in [
		("2px", "2px"),
		("1.5rem", "1.5rem"),
		("50%", "50%"),
		("10vw", "10vw"),
		("10vh", "10vh"),
	] {
		assert_eq!(ThemeLength::parse(text).unwrap().css(), css, "{text}");
	}

	for invalid in ["2em", "xrem", "NaNpx", "2000000px"] {
		assert!(ThemeLength::parse(invalid).is_err(), "{invalid}");
	}

	Theme::clear();
	let colors = BTreeMap::from([
		("transparent".to_owned(), "transparent".to_owned()),
		("ink".to_owned(), "#abc".to_owned()),
		("paper".to_owned(), "#abcd".to_owned()),
	]);
	let lengths = BTreeMap::from([("gap".to_owned(), "0.5rem".to_owned())]);
	Theme::install_maps(&colors, &lengths).expect("valid theme maps");
	let css = Theme::css();
	assert!(css.contains("--transparent:#00000000;"), "{css}");
	assert!(css.contains("--ink:#aabbccff;"), "{css}");
	assert!(css.contains("--paper:#aabbccdd;"), "{css}");

	assert!(css.contains("--gap:0.5rem;"), "{css}");
	assert_eq!(
		resolve("gap-[var(--gap)]").0.gap.top,
		Dimension::Points(8.0)
	);
	Theme::clear();

	let bad_color = BTreeMap::from([("brand".to_owned(), "mauve".to_owned())]);
	let error = Theme::install_maps(&bad_color, &BTreeMap::new()).unwrap_err();
	assert!(error.contains("theme.colors.brand"), "{error}");
	let bad_length = BTreeMap::from([("gap".to_owned(), "2em".to_owned())]);
	let error = Theme::install_maps(&BTreeMap::new(), &bad_length).unwrap_err();
	assert!(error.contains("theme.lengths.gap"), "{error}");
	Theme::clear();
}

#[test]
fn web_only_utilities_parse_everywhere_and_leave_native_unchanged() {
	// A family variable no installed font declares leaves the inherited
	// family, as a browser does for a `var()` that names nothing.
	let classes = "font-[var(--admin-font-note)] tabular-nums truncate tracking-wide \
	               cursor-pointer hover:bg-black hover:opacity-50";
	let (style, props) = resolve(classes);
	assert_eq!(style, Style::default());
	assert_eq!(props, NativeProps::default());

	// The stacks choose the system face, so they reset an inherited family.
	let system_font = NativeProps {
		rare: leptoskit_native::RareProps {
			font_family: Some(leptoskit_native::FontFamily::System),
			..leptoskit_native::RareProps::default()
		}
		.into(),
		..NativeProps::default()
	};
	for class in ["font-sans", "font-serif", "font-mono"] {
		let (style, props) = resolve(class);
		assert_eq!(style, Style::default());
		assert_eq!(props, system_font, "{class}");
	}

	// Held or not, dark or light, native hosts never hover.
	let mut style = Style::default();
	let mut props = NativeProps::default();
	Tailwind::parse("p-2 hover:bg-black active:p-8")
		.unwrap()
		.apply(
			&mut style,
			&mut props,
			&StyleContext {
				dark: true,
				active: true,
				..StyleContext::default()
			},
		);
	assert_eq!(style.padding.top, Dimension::Points(32.0));
	assert_eq!(props.background, None);
}

#[test]
fn rgb_and_rgba_colors_work_in_theme_and_arbitrary_utilities() {
	use std::collections::BTreeMap;

	Theme::clear();
	let colors = BTreeMap::from([
		("glow".to_owned(), "rgba(13, 148, 136, 0.35)".to_owned()),
		("accent".to_owned(), "rgb(13 148 136)".to_owned()),
		("tint".to_owned(), "rgb(100% 50% 0% / 50%)".to_owned()),
	]);
	Theme::install_maps(&colors, &BTreeMap::new()).expect("rgb/rgba theme colors");
	assert_eq!(Theme::color("glow"), Some(Color::rgba(13, 148, 136, 89)));
	assert_eq!(Theme::color("accent"), Some(Color::rgba(13, 148, 136, 255)));
	assert_eq!(Theme::color("tint"), Some(Color::rgba(255, 128, 0, 128)));

	// Arbitrary utilities support comma-separated and CSS Color 4 slash forms.
	let (_, props) =
		resolve("bg-[rgba(13,148,136,0.35)] text-[rgb(13_148_136)] border-[rgb(13_148_136_/_50%)]");
	assert_eq!(props.background, Some(Color::rgba(13, 148, 136, 89)));
	assert_eq!(props.color, Some(Color::rgba(13, 148, 136, 255)));
	assert_eq!(props.border_color, Some(Color::rgba(13, 148, 136, 128)));

	// Reject out-of-range channels and malformed rgb() syntax.
	assert!(Tailwind::parse("bg-[rgb(300,0,0)]").is_err());
	assert!(Tailwind::parse("bg-[rgba(10,20,30,1.5)]").is_err());
	assert!(Tailwind::parse("bg-[rgb(10,20/0.5)]").is_err());
	Theme::clear();
}

#[test]
fn focus_visible_variant_emits_web_css_and_is_noop_on_native() {
	let parsed = Tailwind::parse(
		"bg-slate-100 focus-visible:bg-teal-600 focus-visible:text-white focus-visible:border-teal-700",
	)
	.expect("focus-visible color utilities");
	let css = parsed.css();
	assert!(
		css.contains(":focus-visible:not([aria-disabled=true]){background-color:"),
		"{css}"
	);
	assert!(
		css.contains(":focus-visible:not([aria-disabled=true]){color:"),
		"{css}"
	);
	assert!(
		css.contains(":focus-visible:not([aria-disabled=true]){border-color:"),
		"{css}"
	);
	assert!(!css.contains("@media (hover:hover)"), "{css}");

	// Native hosts ignore focus-visible rules so they never overwrite base paint.
	let (_, props) = resolve("bg-white focus-visible:bg-black");
	assert_eq!(props.background, Some(Color::rgba(255, 255, 255, 255)));

	// Layout changes under focus-visible are rejected.
	assert!(Tailwind::parse("focus-visible:p-4").is_err());

	// `focus:` would show after a click too.
	let error = Tailwind::parse("bg-white focus:bg-sky-100").expect_err("not a variant");
	assert_eq!(error.class, "focus:bg-sky-100");
	assert!(
		error.to_string().ends_with("use `focus-visible`"),
		"{error}"
	);
}

#[test]
fn theme_colors_resolve_directly_and_custom_classes_can_pass_through() {
	Theme::clear();
	Theme::set_color("brand-700", Color::rgba(15, 118, 110, 255));
	Theme::set_color("mute", Color::rgba(100, 116, 139, 255));

	let parsed = Tailwind::parse("bg-brand-700 text-mute border-brand-700/50")
		.expect("named Theme colors work directly");
	let css = parsed.css();
	assert!(css.contains("background-color:var(--brand-700);"), "{css}");
	assert!(css.contains("color:var(--mute);"), "{css}");
	assert!(
		css.contains("border-color:color-mix(in srgb,var(--brand-700) 50%,transparent);"),
		"{css}"
	);

	let mut style = Style::default();
	let mut props = NativeProps::default();
	parsed.apply(&mut style, &mut props, &StyleContext::default());
	assert_eq!(props.background, Some(Color::rgba(15, 118, 110, 255)));
	assert_eq!(props.color, Some(Color::rgba(100, 116, 139, 255)));
	assert_eq!(props.border_color, Some(Color::rgba(15, 118, 110, 128)));

	// Unregistered custom @theme classes fail by default.
	assert!(Tailwind::parse("bg-surface-900 card-elevated").is_err());

	// Allow-list exact names and trailing-* prefixes.
	Theme::allow_classes(["card-elevated", "bg-surface-*"]);
	let allowed = Tailwind::parse("p-4 bg-surface-900 hover:bg-surface-800 card-elevated")
		.expect("allow-listed classes pass through");
	assert!(allowed.classes().contains("bg-surface-900"));
	assert!(allowed.classes().contains("hover:bg-surface-800"));
	assert!(allowed.classes().contains("card-elevated"));
	assert!(
		!allowed.css().contains("card-elevated"),
		"{}",
		allowed.css()
	);
	assert!(
		allowed.css().contains("padding-top:1rem;"),
		"{}",
		allowed.css()
	);

	// Global unknown-class passthrough mode preserves custom classes without panicking.
	Theme::clear();
	Theme::set_allow_unknown_classes(true);
	let passthrough =
		Tailwind::parse("p-2 bg-external-theme prose-custom").expect("unknown-class passthrough");
	assert!(passthrough.classes().contains("bg-external-theme"));
	assert!(passthrough.classes().contains("prose-custom"));
	assert!(
		!passthrough.css().contains("prose-custom"),
		"{}",
		passthrough.css()
	);

	Theme::clear();
	assert!(Tailwind::parse("prose-custom").is_err());
}

#[test]
fn sticky_fixed_overflow_axes_z_index_shadows_and_corner_radii() {
	let (style, props) = resolve(
		"sticky top-0 overflow-x-scroll overflow-y-hidden z-40 shadow-md rounded-tl-lg rounded-br-xl",
	);
	assert_eq!(style.position, PositionType::Sticky);
	assert_eq!(style.inset.top, Dimension::Points(0.0));
	assert_eq!(style.overflow_x, Some(Overflow::Scroll));
	assert_eq!(style.overflow_y, Some(Overflow::Hidden));
	assert_eq!(style.z_index, Some(40));
	assert_eq!(props.z_index, Some(40));
	let shadow = props.box_shadow.expect("shadow-md sets box_shadow");
	assert!(shadow.blur > 0.0 && shadow.offset_y > 0.0);
	let radii = props.corner_radii.expect("per-corner radii set");
	assert_eq!(radii.top_left, 8.0);
	assert_eq!(radii.top_right, 0.0);
	assert_eq!(radii.bottom_right, 12.0);
	assert_eq!(radii.bottom_left, 0.0);

	// Negative z-index, max bound, and out-of-range rejection.
	assert_eq!(resolve("-z-10").0.z_index, Some(-10));
	assert_eq!(resolve("z-[100000]").0.z_index, Some(100_000));
	assert!(Tailwind::parse("z-[999999]").is_err());
	assert_eq!(resolve("fixed").0.position, PositionType::Fixed);
	assert!(resolve("shadow-none").1.box_shadow.is_none());

	let css = Tailwind::parse("sticky overflow-x-scroll -z-10 shadow-md rounded-t-lg")
		.expect("valid utilities")
		.css();
	assert!(css.contains("position:sticky;"), "{css}");
	assert!(css.contains("overflow-x:scroll;"), "{css}");
	assert!(css.contains("z-index:-10;"), "{css}");
	assert!(css.contains("box-shadow:"), "{css}");
	assert!(css.contains("border-top-left-radius:0.5rem;"), "{css}");
	assert!(css.contains("border-top-right-radius:0.5rem;"), "{css}");
}

#[test]
fn semantic_theme_colors_and_nested_theme_scopes_are_isolated_and_safe() {
	use leptoskit_native::Appearance;
	use leptoskit_native::HeadlessBackend;
	use leptoskit_native::NativeSurface;
	use leptoskit_native::ThemeOverrides;
	use leptoskit_native::ThemeScope;
	use leptoskit_native::components::View;

	Theme::clear();
	let light_surface = Color::rgba(250, 250, 250, 255);
	let dark_surface = Color::rgba(15, 23, 42, 255);
	let scoped_accent = Color::rgba(220, 38, 38, 255);
	Theme::set_semantic_color("surface", light_surface, dark_surface);
	Theme::set_color("accent", Color::rgba(37, 99, 235, 255));

	// Native surface resolves light vs dark semantic color without remounting.
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	let build = || {
		View().class("bg-surface").child(ThemeScope(
			ThemeOverrides::new().color("accent", scoped_accent),
			View().class("bg-accent"),
		))
	};
	surface.set_root(&build());
	let root = surface.root().expect("root mounted");
	assert_eq!(surface.props(root).background, Some(light_surface));
	let scoped_child = surface.children(root)[0];
	let inner = surface.children(scoped_child)[0];
	assert_eq!(surface.props(inner).background, Some(scoped_accent));

	// Switch to Dark appearance: semantic token re-resolves dark color immediately
	// without rebuilding the element tree.
	surface.set_appearance(Appearance::Dark);
	assert_eq!(surface.props(root).background, Some(dark_surface));

	// Global token remained untouched outside ThemeScope.
	assert_eq!(
		Theme::color_for_mode("accent", false),
		Some(Color::rgba(37, 99, 235, 255))
	);

	// Security: CSS variable injection attempts are rejected.
	assert!(!leptoskit_native::tailwind::is_valid_css_var_name(
		"bad;color:red"
	));
	assert!(!leptoskit_native::tailwind::is_valid_css_var_value(
		"#fff; } body { display:none"
	));
	assert!(!leptoskit_native::tailwind::is_valid_css_var_value(
		"url(https://evil.example/x)"
	));
	let overrides = ThemeOverrides::new()
		.color("bad;name", scoped_accent)
		.color("good-token", scoped_accent);
	let vars = overrides.to_css_vars();
	assert!(!vars.contains_key("--bad;name"));
	assert!(vars.contains_key("--good-token"));

	Theme::clear();
}

#[test]
fn text_span_builders_enforce_safe_hrefs() {
	use leptoskit_native::TextSpan;

	let safe = TextSpan::new("Read docs")
		.font_size(14.0)
		.underline()
		.href("https://leptoskit.dev/docs");
	assert_eq!(safe.font_size, Some(14.0));
	assert_eq!(safe.underline, Some(true));
	assert_eq!(safe.href.as_deref(), Some("https://leptoskit.dev/docs"));

	let unsafe_js = TextSpan::new("Click").href("javascript:alert(1)");
	assert_eq!(unsafe_js.href, None, "javascript: scheme must be stripped");

	let unsafe_data = TextSpan::new("Data").href("data:text/html,<script>alert(1)</script>");
	assert_eq!(unsafe_data.href, None, "data: scheme must be stripped");
}

#[test]
fn words_for_screen_readers_only_are_out_of_sight_and_out_of_the_way() {
	let screen = View()
		.child(View().class("h-10"))
		.child(Status("3 suggestions").id("said").class("sr-only"))
		.child(View().id("next").class("h-10"));
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(200.0, 100.0);
	surface.set_root(&screen);

	let children = surface.children(surface.root().unwrap()).to_vec();
	let said = surface.frame(children[1]).unwrap();
	assert_eq!((said.width, said.height), (1.0, 1.0));
	assert_eq!(surface.frame(children[2]).unwrap().y, 40.0);
	let aria = surface.props(children[1]).aria();
	assert_eq!(aria.live_text.as_deref(), Some("3 suggestions"));
	assert!(!aria.is_hidden());

	let (style, _) = resolve_at("sr-only md:not-sr-only", 800.0, 600.0, false);
	assert_eq!(style.overflow, Overflow::Visible);
}
