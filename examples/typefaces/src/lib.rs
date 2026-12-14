#![allow(unsafe_code)] // Exported C names form the native runtime's entry points.

//! Typefaces: an app's own fonts, drawn on every platform.
//!
//! `leptoskit.toml` declares two families under `[theme.fonts]`: `hand`, a
//! static hand-drawn face, and `gentle`, a variable face that draws every
//! weight from 300 to 900. The page sets the same line in the system font
//! and in both families, so the three compare at a glance. A family set on a
//! view reaches every text inside it, buttons included, and `font-sans`
//! returns to the system font.
//!
//! ```
//! use leptoskit::prelude::*;
//!
//! let page = typefaces_example::Page();
//! assert!(!page.children.is_empty());
//! ```

use leptoskit::prelude::*;

/// The line every sample sets.
pub const LINE: &str = "Reap the dead market";

// Compare every specimen at the same size, including on narrow phones.
const SAMPLE_SIZE: &str = "text-xl min-[380px]:text-2xl sm:text-3xl";

/// The page: the line in the system font, then in each bundled family.
#[component]
pub fn Page() -> Element {
	// The backdrop is on a view: macOS draws no scroll view background.
	View().class("flex-1 bg-stone-50").child(
		ScrollView().class("flex-1").child(
			View()
				.class("flex-col gap-5 p-4 sm:p-8 w-full max-w-3xl mx-auto")
				.child(
					Heading(1, "Typefaces")
						.class("font-[var(--hand)] text-4xl sm:text-5xl text-stone-900"),
				)
				.child(
					Text("Compare the system font with a hand-drawn face and a variable family.")
						.class("text-base leading-6 text-stone-700"),
				)
				.child(
					View()
						.class("flex-col gap-2 pt-3 border-t border-stone-300")
						.child(
							Text("SYSTEM FONT")
								.class("text-xs tracking-wider font-bold text-teal-800"),
						)
						.child(Text(LINE).class(SAMPLE_SIZE).class("text-stone-900"))
						.child(
							Text(LINE)
								.class(SAMPLE_SIZE)
								.class("font-black text-stone-900"),
						),
				)
				.child(
					View()
						.class(
							"flex-col gap-2 pt-3 border-t border-stone-300 font-[var(--hand)] text-stone-900",
						)
						.child(
							Text("--HAND · SKRIBBLE NOTO SKETCH")
								.class("font-sans text-xs tracking-wider font-bold text-teal-800"),
						)
						.child(Text(LINE).class(SAMPLE_SIZE))
						.child(Button("A button takes the family too").class(
							"self-start px-3 py-2 rounded-lg bg-teal-900 text-white text-lg",
						)),
				)
				.child(
					View()
						.class(
							"flex-col gap-2 pt-3 border-t border-stone-300 font-[var(--gentle)] text-stone-900",
						)
						.child(
							Text("--GENTLE · SKRIBBLE GENTLE, 300 TO 900")
								.class("font-sans text-xs tracking-wider font-bold text-teal-800"),
						)
						.child(WeightSample("300", "font-light"))
						.child(WeightSample("400", "font-normal"))
						.child(WeightSample("900", "font-black")),
				),
		),
	)
}

/// Keep the weight labels in the system face so only the specimen varies.
#[component]
fn WeightSample(label: &'static str, weight: &'static str) -> Element {
	View()
		.class("flex-row items-center gap-2")
		.child(Text(LINE).class(SAMPLE_SIZE).class("flex-1").class(weight))
		.child(Text(label).class("font-sans text-sm tabular-nums text-stone-600"))
}

/// Mounts the page when the browser loads the Wasm module.
#[cfg(all(target_arch = "wasm32", feature = "web"))]
#[wasm_bindgen::prelude::wasm_bindgen(start)]
pub fn start() {
	leptoskit::web::mount_element_to_body(Page).forget();
}

/// Mounts the same page in the native Wasm runtime.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_main() {
	leptoskit::guest::mount(Page);
}

/// Forwards platform-neutral events to the shared tree's handlers.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_event(node: i64, kind: i32, ptr: i32, len: i32) -> i32 {
	leptoskit::guest::dispatch(node, kind, ptr, len)
}

/// Allocates the native runtime's event payload buffer.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_alloc(len: i32) -> i32 {
	leptoskit::guest::alloc(len)
}

/// Reports the native UI bridge ABI implemented by this app.
#[cfg(all(target_arch = "wasm32", feature = "native"))]
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_abi_version() -> i32 {
	leptoskit::guest::ABI_VERSION as i32
}
