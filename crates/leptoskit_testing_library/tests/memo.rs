//! The browser renderer keeps a memoized element it already shows instead
//! of building it again, and builds it when what it shows would change.

#![cfg(target_arch = "wasm32")]

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit_native::Element;
use leptoskit_native::components::Button;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_reactive::Get as _;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set as _;
use leptoskit_testing_library::Queries as _;
use leptoskit_testing_library::TestError;
use leptoskit_testing_library::render;
use wasm_bindgen_test::wasm_bindgen_test;
use wasm_bindgen_test::wasm_bindgen_test_configure;

wasm_bindgen_test_configure!(run_in_browser);

/// A counter of how often a memoized element was built.
fn builds() -> (Arc<AtomicUsize>, impl Fn() -> usize) {
	let count = Arc::new(AtomicUsize::new(0));
	let read = Arc::clone(&count);
	(count, move || read.load(Ordering::SeqCst))
}

#[wasm_bindgen_test]
async fn a_shown_memo_is_kept_while_the_screen_around_it_changes() -> Result<(), TestError> {
	let count = RwSignal::new(0_u32);
	let (built, builds) = builds();
	let screen = render(move || {
		let built = Arc::clone(&built);
		View()
			.child(Text(format!("Count {}", count.get())))
			.child(Element::memo("row", move || {
				built.fetch_add(1, Ordering::SeqCst);
				View().child(Text("Row")).child(Button("Open"))
			}))
	});
	screen.get_by_text("Row")?;
	assert_eq!(builds(), 1);

	count.set(1);
	screen.pump().await;
	screen.get_by_text("Count 1")?;
	screen.get_by_text("Row")?;
	assert_eq!(builds(), 1, "the row was kept, not built again");

	count.set(2);
	screen.pump().await;
	screen.get_by_text("Count 2")?;
	screen.get_by_text("Row")?;
	assert_eq!(builds(), 1);
	Ok(())
}

#[wasm_bindgen_test]
async fn a_memo_whose_dependencies_change_is_built_again() -> Result<(), TestError> {
	let name = RwSignal::new("Mars");
	let screen = render(move || {
		let name = name.get();
		View().child(Element::memo(name, move || Text(format!("Hello {name}"))))
	});
	screen.get_by_text("Hello Mars")?;

	name.set("Venus");
	screen.pump().await;
	screen.get_by_text("Hello Venus")?;
	assert!(screen.query_by_text("Hello Mars")?.is_none());
	Ok(())
}

#[wasm_bindgen_test]
async fn a_kept_memo_follows_a_parent_that_disables_it() -> Result<(), TestError> {
	let enabled = RwSignal::new(true);
	let (built, builds) = builds();
	let screen = render(move || {
		let built = Arc::clone(&built);
		View()
			.enabled(enabled.get())
			.child(Element::memo("button", move || {
				built.fetch_add(1, Ordering::SeqCst);
				Button("Send")
			}))
	});
	let button = screen.get_by_text("Send")?;
	assert!(!button.has_attribute("disabled"));

	enabled.set(false);
	screen.pump().await;
	let button = screen.get_by_text("Send")?;
	assert!(
		button.has_attribute("disabled") || button.get_attribute("aria-disabled").is_some(),
		"{}",
		screen.container().outer_html()
	);
	assert_eq!(builds(), 2, "a disabled parent changes what the memo shows");
	Ok(())
}

#[wasm_bindgen_test]
async fn rows_kept_in_a_reordered_list_keep_their_content() -> Result<(), TestError> {
	let order = RwSignal::new(vec![1_u32, 2, 3]);
	let (built, builds) = builds();
	let screen = render(move || {
		let built = Arc::clone(&built);
		View().children(order.get().into_iter().map(move |id| {
			let built = Arc::clone(&built);
			Element::memo(id, move || {
				built.fetch_add(1, Ordering::SeqCst);
				Text(format!("Item {id}"))
			})
			.key(id)
		}))
	});
	assert_eq!(builds(), 3);

	order.set(vec![3, 1, 2, 4]);
	screen.pump().await;
	let texts: Vec<String> = ["Item 3", "Item 1", "Item 2", "Item 4"]
		.into_iter()
		.map(|text| {
			screen
				.get_by_text(text)
				.map(|element| element.text_content().unwrap_or_default())
		})
		.collect::<Result<_, _>>()?;
	assert_eq!(texts.len(), 4);
	let shown = screen.container().text_content().unwrap_or_default();
	assert_eq!(shown, "Item 3Item 1Item 2Item 4");
	assert_eq!(builds(), 4, "only the new row was built");
	Ok(())
}
