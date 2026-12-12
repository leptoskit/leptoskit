//! The counter example: a native interface built with the leptoskit renderer,
//! run headless, and shipped as a code push release.
//!
//! This is the whole stack in one binary: the element tree, the yoga layout,
//! the mutation diffing, and the release pipeline over the wasm bundle the
//! shell would otherwise carry.

use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::sync::atomic::Ordering;

use leptoskit::prelude::Button;
use leptoskit::prelude::Props;
use leptoskit::prelude::Text;
use leptoskit::prelude::View;
use leptoskit::prelude::component;
use leptoskit_native::Element;
use leptoskit_native::EventOutcome;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEventSlot;
use leptoskit_native::NativeSurface;
use leptoskit_native::Role;

/// Props for [`Counter`].
#[derive(Props)]
struct CounterProps {
	count: u32,
	presses: Arc<AtomicU32>,
}

/// Builds the counter interface for a count.
#[component(props)]
fn Counter(props: CounterProps) -> Element {
	let presses = props.presses;
	View()
		.class("min-h-screen items-center justify-center gap-6 bg-teal-50 p-safe-offset-5")
		.child(
			Text(format!("Count: {}", props.count))
				.role(Role::Status)
				.class("text-4xl sm:text-5xl font-bold tabular-nums text-center text-teal-950"),
		)
		.child(
			Button("Increment")
				.class(
					"w-full max-w-xs min-h-14 rounded-full bg-teal-800 px-5 py-3 text-lg \
					 font-semibold text-white active:bg-teal-950",
				)
				.on(NativeEventSlot::Press, move |_| {
					presses.fetch_add(1, Ordering::SeqCst);
					EventOutcome::Handled
				}),
		)
}

fn main() {
	let presses = Arc::new(AtomicU32::new(0));
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(390.0, 844.0);

	for count in 0..3 {
		surface.set_root(&Counter(
			CounterProps::builder()
				.count(count)
				.presses(Arc::clone(&presses))
				.build(),
		));
	}

	let root = surface.root().expect("root committed");
	println!("root frame: {:?}", surface.frame(root));
	println!(
		"mutations after two rebuilds: {}",
		surface.backend().log().len()
	);

	// Press the button: the headless surface dispatches like a platform shell.
	let button = surface.children(root)[1];
	surface.dispatch_event(button, &leptoskit_native::NativeEvent::Press);
	println!("presses after dispatch: {}", presses.load(Ordering::SeqCst));

	// Ship it: pack this example's own source into a code push release.
	if let Some(temp) = std::env::temp_dir().to_str() {
		let store_root = format!("{temp}/leptoskit_counter_example_releases");
		let scratch = format!("{temp}/leptoskit_counter_example_bundle");
		// Start from an empty store so every run publishes the same first
		// release.
		let _ = std::fs::remove_dir_all(&store_root);
		let _ = std::fs::remove_dir_all(&scratch);
		std::fs::create_dir_all(format!("{scratch}/assets")).expect("scratch dir");
		std::fs::write(
			format!("{scratch}/app.wasm"),
			b"\0asm the compiled interface bundle",
		)
		.expect("write bundle");

		match leptoskit_codepush::ReleaseStore::open(&store_root) {
			Ok(store) => {
				// A fixed demo key; real releases load the publisher key from a
				// secret file, as `leptoskit codepush release` does.
				let signer = leptoskit_codepush::ReleaseSigningKey::from_seed(&[0x42; 32]);
				match store.ingest_directory(
					&signer,
					"counter",
					"production",
					&semver::Version::new(0, 1, 0),
					1,
					scratch.as_ref(),
					false,
				) {
					Ok(ingested) => {
						println!(
							"released counter 0.1.0+1: {} files, {:.1} KiB container",
							ingested.record.manifest.files.len(),
							ingested.record.container.len() as f64 / 1024.0
						);
					}
					Err(error) => println!("release failed: {error}"),
				}
			}
			Err(error) => println!("store failed: {error}"),
		}
	}
}
