//! The rendered window over the real headless renderer: only the intersecting
//! items exist in the tree, scrolling swaps them, and each item is placed
//! and sized where the window math says it is.
//!
//! Frames come from explicit Tailwind bounds and dyadic sizes, so equality
//! asserts them directly.
#![allow(clippy::float_cmp)]

use std::sync::Arc;
use std::sync::RwLock;

use leptoskit_native::Element;
use leptoskit_native::Mutation;
use leptoskit_native::Role;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_testing::Finder;
use leptoskit_testing::TestError;
use leptoskit_testing::WidgetTester;
use leptoskit_virtual::Axis;
use leptoskit_virtual::Estimate;
use leptoskit_virtual::MemoVirtualList;
use leptoskit_virtual::VirtualList;
use leptoskit_virtual::VirtualOptions;
use leptoskit_virtual::Virtualizer;
use leptoskit_yoga::Direction;

/// A list screen whose scroll offset lives in shared state, the way a screen
/// owns the loop: the list reports offsets, the next build reads them.
fn screen(
	options: VirtualOptions,
	viewport: f64,
	axis: Axis,
	label: &'static str,
	class: &'static str,
) -> (Arc<RwLock<f64>>, impl FnMut() -> Element + 'static) {
	list_screen(false, options, viewport, axis, label, class)
}

/// [`screen`] built with [`VirtualList`], or with [`MemoVirtualList`] when
/// `memo` is set, its items depending on nothing but their index.
fn list_screen(
	memo: bool,
	options: VirtualOptions,
	viewport: f64,
	axis: Axis,
	label: &'static str,
	class: &'static str,
) -> (Arc<RwLock<f64>>, impl FnMut() -> Element + 'static) {
	let offset = Arc::new(RwLock::new(0.0_f64));
	let render = {
		let offset = Arc::clone(&offset);
		move || {
			let mut virtualizer = Virtualizer::new(options.clone());
			virtualizer.set_viewport(viewport);
			virtualizer.scroll_to(*offset.read().expect("uncontended"));
			let on_scroll = {
				let offset = Arc::clone(&offset);
				move |next| *offset.write().expect("uncontended") = next
			};
			// The item fills its slot, so its frame is the slot's.
			let item = |index: usize| {
				View()
					.class("flex-1")
					.aria_label(format!("{label} {index}"))
					.child(Text(format!("{label} {index}")))
			};
			let list = if memo {
				MemoVirtualList(
					&virtualizer,
					axis,
					on_scroll,
					|virtual_item| virtual_item.index,
					|virtual_item| item(virtual_item.index),
				)
			} else {
				VirtualList(&virtualizer, axis, on_scroll, |virtual_item| {
					item(virtual_item.index)
				})
			};

			list.expect("the estimate is valid")
				.aria_label(label)
				.class(class)
		}
	};
	(offset, render)
}

/// The indexes of the `label` items committed to the surface, in index
/// order.
///
/// The headless tester dispatches scroll events without moving content, so a
/// deep window is committed but off-screen; this reads the committed tree
/// rather than what is visible.
fn committed(tester: &WidgetTester, label: &str) -> Vec<usize> {
	let surface = tester.surface();
	let prefix = format!("{label} ");
	let mut pending: Vec<_> = surface.root().into_iter().collect();
	let mut indexes = Vec::new();

	while let Some(id) = pending.pop() {
		let index = surface
			.props(id)
			.text
			.as_deref()
			.and_then(|text| text.strip_prefix(&prefix))
			.and_then(|index| index.parse::<usize>().ok());
		indexes.extend(index);
		pending.extend(surface.children(id).iter().copied());
	}

	indexes.sort_unstable();
	indexes
}

#[test]
fn a_scroll_container_renders_only_the_window() -> Result<(), TestError> {
	let (_, render) = screen(
		VirtualOptions::fixed(10_000, 56.0),
		644.0,
		Axis::Vertical,
		"Contact",
		"w-[390px] h-[644px]",
	);
	let mut tester = WidgetTester::new(render, 390.0, 844.0)?;

	// The mount renders the first window, not ten thousand rows.
	assert_eq!(committed(&tester, "Contact"), (0..12).collect::<Vec<_>>());

	// Scrolling deep into the list swaps the window wholesale.
	tester.scroll(&Finder::label("Contact"), 0.0, 280_000.0)?;
	assert_eq!(
		committed(&tester, "Contact"),
		(5_000..5_012).collect::<Vec<_>>()
	);

	// The list itself stays one viewport-sized committed container.
	let list = tester.find(&Finder::label("Contact"))?;
	assert_eq!(list.frame.height, 644.0);
	assert_eq!(list.frame.width, 390.0);
	Ok(())
}

/// The list's rows in committed order: each row's widget, by its debug name,
/// and the index of the item it shows.
fn rows(tester: &WidgetTester, label: &str) -> Vec<(String, usize)> {
	let surface = tester.surface();
	let prefix = format!("{label} ");
	let mut rows = Vec::new();
	let mut pending: Vec<_> = surface.root().into_iter().collect();

	while let Some(id) = pending.pop() {
		if surface.props(id).aria().role == Some(Role::ListItem) {
			let mut inside: Vec<_> = surface.children(id).to_vec();

			while let Some(child) = inside.pop() {
				let index = surface
					.props(child)
					.text
					.as_deref()
					.and_then(|text| text.strip_prefix(&prefix))
					.and_then(|index| index.parse::<usize>().ok());

				if let Some(index) = index {
					rows.push((format!("{id:?}"), index));
				}

				inside.extend(surface.children(child).iter().copied());
			}
		} else {
			pending.extend(surface.children(id).iter().rev().copied());
		}
	}

	rows
}

#[test]
fn scrolling_recycles_rows_instead_of_creating_them() -> Result<(), TestError> {
	let (_, render) = screen(
		VirtualOptions::fixed(10_000, 56.0),
		644.0,
		Axis::Vertical,
		"Contact",
		"w-[390px] h-[644px]",
	);
	let mut tester = WidgetTester::new(render, 390.0, 844.0)?;
	let before = rows(&tester, "Contact");
	let mut widgets: Vec<_> = before.iter().map(|(widget, _)| widget.clone()).collect();
	widgets.sort();
	let created = |tester: &WidgetTester| {
		tester
			.surface()
			.backend()
			.log()
			.iter()
			.filter(|mutation| matches!(mutation, Mutation::Create { .. }))
			.count()
	};
	let mounted = created(&tester);

	// Two rows scroll out of the top and two in at the bottom: the rows that
	// stayed keep their widgets, and the arrivals take over the leavers'.
	tester.scroll(&Finder::label("Contact"), 0.0, 112.0)?;
	let after = rows(&tester, "Contact");
	assert_eq!(
		after.iter().map(|&(_, index)| index).collect::<Vec<_>>(),
		(2..14).collect::<Vec<_>>()
	);

	for (widget, index) in &before[2..] {
		assert!(
			after.contains(&(widget.clone(), *index)),
			"row {index} kept its widget"
		);
	}

	// A jump replaces every row, still on the same widgets.
	tester.scroll(&Finder::label("Contact"), 0.0, 280_000.0)?;
	let mut jumped: Vec<_> = rows(&tester, "Contact")
		.into_iter()
		.map(|(widget, _)| widget)
		.collect();
	jumped.sort();
	assert_eq!(jumped, widgets);
	assert_eq!(created(&tester), mounted, "scrolling created no widget");
	Ok(())
}

#[test]
fn vertical_items_are_sized_to_their_estimate_and_span_the_width() -> Result<(), TestError> {
	// Every third row is twice as tall, so a row's frame must come from its
	// own size, not from what its content happens to measure.
	let options = VirtualOptions {
		estimate: Estimate::PerItem(Arc::new(
			|index| if index.is_multiple_of(3) { 64.0 } else { 32.0 },
		)),
		..VirtualOptions::fixed(300, 0.0)
	};
	let (_, render) = screen(options, 256.0, Axis::Vertical, "Row", "w-[200px] h-[256px]");
	let tester = WidgetTester::new(render, 390.0, 844.0)?;

	let first = tester.find(&Finder::label("Row 0"))?;
	let second = tester.find(&Finder::label("Row 1"))?;
	let fourth = tester.find(&Finder::label("Row 3"))?;
	assert_eq!(first.frame.height, 64.0);
	assert_eq!(second.frame.height, 32.0);
	assert_eq!(second.frame.y - first.frame.y, 64.0);
	assert_eq!(fourth.frame.y - first.frame.y, 128.0);
	assert_eq!(first.frame.width, 200.0, "rows stretch across the list");

	Ok(())
}

#[test]
fn a_horizontal_list_places_cards_along_x_and_fills_the_height() -> Result<(), TestError> {
	let (_, render) = screen(
		VirtualOptions::fixed(1_000, 60.0),
		300.0,
		Axis::Horizontal,
		"Card",
		"w-[300px] h-[120px]",
	);
	let mut tester = WidgetTester::new(render, 390.0, 844.0)?;

	// The first five cards fill the 300-unit strip, each 60 wide and as tall
	// as the strip: placed at the top, not pinned to the bottom edge.
	assert_eq!(committed(&tester, "Card"), (0..5).collect::<Vec<_>>());
	let deck = tester.find(&Finder::label("Card"))?;
	let first = tester.find(&Finder::label("Card 0"))?;
	let second = tester.find(&Finder::label("Card 1"))?;
	assert_eq!(first.frame.width, 60.0);
	assert_eq!(first.frame.height, 120.0);
	assert_eq!(first.frame.y, deck.frame.y);
	assert_eq!(second.frame.x - first.frame.x, 60.0);

	// Horizontal scrolling feeds the x offset back: the window moves.
	tester.scroll(&Finder::label("Card"), 6_000.0, 0.0)?;
	assert_eq!(committed(&tester, "Card"), (100..105).collect::<Vec<_>>());
	Ok(())
}

#[test]
fn a_list_that_shrank_under_its_offset_still_shows_its_end() -> Result<(), TestError> {
	let count = Arc::new(RwLock::new(10_000_usize));
	let offset = Arc::new(RwLock::new(0.0_f64));
	let render = {
		let count = Arc::clone(&count);
		let offset = Arc::clone(&offset);
		move || {
			let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(10_000, 50.0));
			virtualizer.set_count(*count.read().expect("uncontended"));
			virtualizer.set_viewport(200.0);
			virtualizer.scroll_to(*offset.read().expect("uncontended"));
			VirtualList(
				&virtualizer,
				Axis::Vertical,
				|_| (),
				|item| Text(format!("Row {}", item.index)),
			)
			.expect("a fixed estimate is valid")
			.class("w-[200px] h-[200px]")
		}
	};
	let mut tester = WidgetTester::new(render, 390.0, 844.0)?;

	// Deep in the list, then the data shrinks to twenty rows before the
	// container reports a new offset: the last viewport still renders.
	*offset.write().expect("uncontended") = 400_000.0;
	*count.write().expect("uncontended") = 20;
	tester.pump();
	assert_eq!(committed(&tester, "Row"), (16..20).collect::<Vec<_>>());
	Ok(())
}

#[test]
fn every_item_is_a_listitem_that_knows_its_place_in_the_whole_list() {
	let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(10_000, 50.0));
	virtualizer.set_viewport(100.0);
	virtualizer.scroll_to(200_000.0);

	let list = VirtualList(
		&virtualizer,
		Axis::Vertical,
		|_| (),
		|item| View().child(Text(format!("Row {}", item.index))),
	)
	.expect("a fixed estimate is valid");

	assert_eq!(list.props.aria().role, Some(Role::List));
	let content = &list.children[0];
	assert_eq!(
		content.props.aria().role,
		None,
		"the content is plain layout"
	);
	let positions: Vec<_> = content
		.children
		.iter()
		.map(|item| {
			let aria = item.props.aria();
			(aria.role, aria.pos_in_set, aria.set_size)
		})
		.collect();
	assert_eq!(
		positions,
		[
			(Some(Role::ListItem), Some(4_001), Some(10_000)),
			(Some(Role::ListItem), Some(4_002), Some(10_000)),
		]
	);
}

#[test]
fn an_empty_list_renders_an_empty_list() {
	let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(0, 50.0));
	virtualizer.set_viewport(400.0);
	let list = VirtualList(&virtualizer, Axis::Vertical, |_| (), |_| View())
		.expect("a fixed estimate is valid");
	assert!(list.children[0].children.is_empty());
}

#[test]
fn an_invalid_estimate_fails_the_list_instead_of_rendering_a_gap() {
	let options = VirtualOptions {
		estimate: Estimate::PerItem(Arc::new(|index| if index == 2 { -1.0 } else { 40.0 })),
		..VirtualOptions::fixed(10, 0.0)
	};
	let mut virtualizer = Virtualizer::new(options);
	virtualizer.set_viewport(400.0);
	let error = VirtualList(&virtualizer, Axis::Vertical, |_| (), |_| View()).unwrap_err();
	assert_eq!(error.index, 2);
}

#[test]
fn a_named_list_keeps_its_items_reachable() -> Result<(), TestError> {
	// Naming the list must not fold its items into one element, the way a
	// named plain container is.
	let (_, render) = screen(
		VirtualOptions::fixed(100, 40.0),
		200.0,
		Axis::Vertical,
		"Contact",
		"w-[200px] h-[200px]",
	);
	let tester = WidgetTester::new(render, 390.0, 844.0)?;
	tester.find(&Finder::aria_role(Role::List, "Contact"))?;
	let semantics = tester.semantics();
	assert!(semantics.contains("list \"Contact\""), "{semantics}");
	assert!(semantics.contains("listitem"), "{semantics}");
	assert!(semantics.contains("\"Contact 0\""), "{semantics}");
	Ok(())
}

#[test]
fn a_memo_list_shows_and_sends_what_a_plain_list_does() -> Result<(), TestError> {
	let tester = |memo| {
		let (_, render) = list_screen(
			memo,
			VirtualOptions::fixed(10_000, 56.0),
			644.0,
			Axis::Vertical,
			"Contact",
			"w-[390px] h-[644px]",
		);
		WidgetTester::new(render, 390.0, 844.0)
	};
	let mut plain = tester(false)?;
	let mut memo = tester(true)?;

	// The mount, a scroll that swaps two rows, one within a row that keeps
	// the window, and a jump that replaces it: every frame, the same rows in
	// the same places, sent with the same mutations.
	for delta in [0.0, 112.0, 10.0, 280_000.0] {
		if delta > 0.0 {
			plain.scroll(&Finder::label("Contact"), 0.0, delta)?;
			memo.scroll(&Finder::label("Contact"), 0.0, delta)?;
		}

		assert_eq!(committed(&memo, "Contact"), committed(&plain, "Contact"));
		assert_eq!(memo.tree(), plain.tree());
		assert_eq!(memo.semantics(), plain.semantics());
		assert_eq!(
			memo.surface().backend().log(),
			plain.surface().backend().log()
		);
	}

	Ok(())
}

#[test]
fn a_memo_list_places_its_items_like_a_plain_list() {
	let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(10_000, 50.0));
	virtualizer.set_viewport(100.0);
	virtualizer.scroll_to(200_000.0);
	let item = |index: usize| View().child(Text(format!("Row {index}")));

	let plain = VirtualList(
		&virtualizer,
		Axis::Horizontal,
		|_| (),
		|virtual_item| item(virtual_item.index),
	)
	.expect("a fixed estimate is valid");
	let memo = MemoVirtualList(
		&virtualizer,
		Axis::Horizontal,
		|_| (),
		|virtual_item| virtual_item.index,
		|virtual_item| item(virtual_item.index),
	)
	.expect("a fixed estimate is valid");

	assert_eq!(memo.kind, plain.kind);
	assert_eq!(memo.props.aria().role, Some(Role::List));
	let (memo_content, plain_content) = (&memo.children[0], &plain.children[0]);
	assert_eq!(memo_content.style, plain_content.style);
	assert_eq!(memo_content.children.len(), plain_content.children.len());

	for (memo_row, plain_row) in memo_content.children.iter().zip(&plain_content.children) {
		assert_eq!(memo_row.style, plain_row.style);
		assert_eq!(memo_row.props.aria(), plain_row.props.aria());
	}
}

#[test]
fn dynamic_virtual_list_reports_measured_heights_via_on_layout() -> Result<(), TestError> {
	use std::sync::Mutex;

	use leptoskit_virtual::DynamicVirtualList;

	let measured = Arc::new(Mutex::new(Vec::<(usize, f64)>::new()));
	let measured_cb = Arc::clone(&measured);
	let render = move || {
		let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(20, 40.0));
		virtualizer.set_viewport(120.0);
		let cb = Arc::clone(&measured_cb);
		DynamicVirtualList(
			&virtualizer,
			Axis::Vertical,
			|_| (),
			move |index, size| cb.lock().expect("uncontended").push((index, size)),
			|item| {
				// Row 0 is actually 84px tall (estimate 40px), Row 1 is 40px (matches estimate),
				// Row 2 is 64px tall (estimate 40px).
				let height = match item.index {
					0 => "h-[84px]",
					2 => "h-[64px]",
					_ => "h-[40px]",
				};

				View()
					.class(height)
					.child(Text(format!("Dynamic {}", item.index)))
			},
		)
		.expect("valid estimate")
		.class("w-[300px] h-[120px]")
	};

	let _tester = WidgetTester::new(render, 300.0, 200.0)?;
	let reported = measured.lock().expect("uncontended").clone();
	assert!(
		reported.contains(&(0, 84.0)),
		"expected row 0 measured at 84.0, got {reported:?}"
	);
	assert!(
		reported.contains(&(2, 64.0)),
		"expected row 2 measured at 64.0, got {reported:?}"
	);
	assert!(
		!reported.iter().any(|&(idx, _)| idx == 1),
		"row 1 matched its 40px estimate and should not re-report: {reported:?}"
	);
	Ok(())
}

#[test]
fn virtual_grid_materializes_only_visible_cells_of_one_million_cell_grid() {
	use std::time::Instant;

	use leptoskit_virtual::VirtualGrid;

	let mut rows = Virtualizer::new(VirtualOptions::fixed(10_000, 40.0));
	rows.set_viewport(600.0);
	rows.scroll_to(200_000.0); // row 5,000..5,015

	let mut cols = Virtualizer::new(VirtualOptions::fixed(100, 120.0));
	cols.set_viewport(720.0);
	cols.scroll_to(2_400.0); // col 20..26

	let start = Instant::now();
	let grid = VirtualGrid(
		&rows,
		&cols,
		|_, _| (),
		|cell| Text(format!("R{}C{}", cell.row.index, cell.column.index)),
	)
	.expect("valid fixed estimates");
	let elapsed = start.elapsed();

	assert_eq!(grid.props.aria().role, Some(Role::Grid));
	assert_eq!(
		grid.props
			.aria()
			.extra
			.get("aria-rowcount")
			.map(String::as_str),
		Some("10000")
	);
	assert_eq!(
		grid.props
			.aria()
			.extra
			.get("aria-colcount")
			.map(String::as_str),
		Some("100")
	);
	let content = &grid.children[0];
	assert_eq!(content.children.len(), 15, "only 15 rows out of 10,000");
	let total_cells: usize = content.children.iter().map(|r| r.children.len()).sum();
	assert_eq!(total_cells, 15 * 6, "only 90 cells out of 1,000,000");
	assert_eq!(
		content.children[0].children[0].children[0]
			.props
			.text
			.as_deref(),
		Some("R5000C20")
	);

	assert!(
		elapsed.as_millis() < 100,
		"1M-cell VirtualGrid viewport build took {elapsed:?}"
	);
}

/// The labelled strip of `count` cards, 60 wide each, read from the right.
fn right_to_left_cards(
	build: impl Fn(&Virtualizer, Arc<RwLock<f64>>) -> Element + 'static,
) -> impl Fn() -> Element + 'static {
	let offset = Arc::new(RwLock::new(0.0_f64));

	move || {
		let mut virtualizer = Virtualizer::new(VirtualOptions::fixed(1_000, 60.0));
		virtualizer.set_viewport(300.0);
		virtualizer.scroll_to(*offset.read().expect("uncontended"));

		View()
			.direction(Direction::Rtl)
			.class("w-[300px] h-[120px]")
			.child(build(&virtualizer, Arc::clone(&offset)).aria_label("Cards"))
	}
}

#[test]
fn a_sideways_list_starts_at_the_right_in_a_right_to_left_language() -> Result<(), TestError> {
	let render = right_to_left_cards(|virtualizer, offset| {
		VirtualList(
			virtualizer,
			Axis::Horizontal,
			move |next| *offset.write().expect("uncontended") = next,
			|item| Text(format!("Card {}", item.index)),
		)
		.expect("a fixed estimate is valid")
	});
	let mut tester = WidgetTester::new(render, 390.0, 844.0)?;
	let strip = tester.find(&Finder::label("Cards"))?;
	let first = tester.find(&Finder::text("Card 0"))?;
	let second = tester.find(&Finder::text("Card 1"))?;

	assert_eq!(first.frame.x + first.frame.width, strip.frame.x + 300.0);
	assert_eq!(first.frame.x - second.frame.x, 60.0);

	tester.scroll(&Finder::label("Cards"), 6_000.0, 0.0)?;
	assert_eq!(committed(&tester, "Card"), (100..105).collect::<Vec<_>>());

	Ok(())
}

#[test]
fn a_measured_sideways_list_reports_widths_in_either_direction() -> Result<(), TestError> {
	use std::sync::Mutex;

	use leptoskit_virtual::DynamicVirtualList;

	let measured = Arc::new(Mutex::new(Vec::<(usize, f64)>::new()));
	let report = Arc::clone(&measured);
	let render = right_to_left_cards(move |virtualizer, _| {
		let report = Arc::clone(&report);
		DynamicVirtualList(
			virtualizer,
			Axis::Horizontal,
			|_| (),
			move |index, width| report.lock().expect("uncontended").push((index, width)),
			|item| {
				let width = if item.index == 0 {
					"w-[90px] h-[40px]"
				} else {
					"w-[60px] h-[40px]"
				};

				View()
					.class(width)
					.aria_label(format!("Card {}", item.index))
			},
		)
		.expect("a fixed estimate is valid")
	});
	let tester = WidgetTester::new(render, 390.0, 844.0)?;
	let strip = tester.find(&Finder::label("Cards"))?;
	let first = tester.find(&Finder::label("Card 0"))?;

	assert_eq!(first.frame.x + first.frame.width, strip.frame.x + 300.0);
	assert_eq!(first.frame.width, 90.0);
	assert_eq!(*measured.lock().expect("uncontended"), [(0, 90.0)]);

	Ok(())
}
