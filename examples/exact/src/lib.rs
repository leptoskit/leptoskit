//! Exact's example apps, rebuilt with leptoskit.
//!
//! Each screen is one function. `cargo run -p exact_examples -- <name>` prints
//! what a screen reader would read. `leptoskit dev` in this directory serves
//! the same screens in the browser.

mod catalog;
mod frame;
mod screens;

pub use catalog::EXAMPLES;
pub use catalog::Example;
pub use catalog::find;
pub use catalog::screen_in_query;

/// Mounts the picker when the browser loads the Wasm client.
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	let named = web_sys_screen();
	leptoskit::web::mount_element_to_body(move || match named {
		Some(example) => (example.render)(),
		None => picker(),
	})
	.forget();
}

/// The screen named by `?screen=`, when the page has one.
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
fn web_sys_screen() -> Option<&'static Example> {
	web_sys::window()
		.and_then(|window| window.location().search().ok())
		.and_then(|query| screen_in_query(&query))
}

/// The picker of every example, and the one that is open.
#[cfg(all(target_arch = "wasm32", feature = "csr"))]
fn picker() -> leptoskit::prelude::Element {
	use leptoskit::prelude::*;

	let selected = remember(|| 0_usize);
	let index = selected.get();
	let example = &EXAMPLES[index];
	let count = EXAMPLES.len();
	let options = EXAMPLES
		.iter()
		.map(|item| SelectOption::new(item.name, item.title));
	let entries = EXAMPLES.iter().enumerate().map(|(item, entry)| {
		let active = index == item;
		let colors = if active {
			"bg-indigo-700 text-white font-bold"
		} else {
			"text-slate-700"
		};

		Button(entry.title)
			.class(format!(
				"min-h-11 rounded-lg px-3 text-start text-sm {colors}"
			))
			.aria_pressed(active)
			.on_press(move || selected.set(item))
	});
	let step = "size-11 rounded-lg bg-indigo-700 text-xl font-bold text-white";
	let navigation = View()
		.id("exact-navigation")
		.class("gap-3")
		.child(
			View()
				.class("flex-row items-center justify-between")
				.child(Text("Exact examples").class("text-xl font-bold text-slate-900"))
				.child(Text(format!("{:02} / {count}", index + 1)).class("font-mono text-sm text-slate-600")),
		)
		.child(
			View()
				.id("exact-stepper")
				.class("flex-row gap-2 items-center")
				.child(
					Button("←")
						.aria_label("Previous example")
						.class(step)
						.on_press(move || selected.set((index + count - 1) % count)),
				)
				.child(
					Select()
						.aria_label("Choose example")
						.class("flex-1 min-w-0 h-11 px-3 rounded-lg border border-slate-300 bg-white text-base font-semibold text-slate-900")
						.options(options)
						.value(example.name)
						.on_change(move |name| {
							if let Some(item) = EXAMPLES.iter().position(|item| item.name == name) {
								selected.set(item);
							}
						}),
				)
				.child(
					Button("→")
						.aria_label("Next example")
						.class(step)
						.on_press(move || selected.set((index + 1) % count)),
				),
		)
		.child(
			ScrollView()
				.id("exact-index")
				.class("flex-1 gap-1 p-2 bg-white rounded-xl")
				.children(entries.collect::<Fragment>()),
		);

	View()
		.id("exact-picker")
		.class("w-full max-w-[390px] gap-3")
		.child(navigation)
		.child((example.render)().key(example.name))
}
