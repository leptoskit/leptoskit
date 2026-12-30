//! Where toasts go on a page, and what they leave of it.
#![allow(clippy::float_cmp)]

use std::sync::Arc;
use std::time::Duration;
use std::time::Instant;

use leptoskit_native::Element;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeSurface;
use leptoskit_native::aria::Live;
use leptoskit_native::components::View;
use leptoskit_native::components::toast::TOAST_SIZE;
use leptoskit_native::components::toast::ToastAction;
use leptoskit_native::components::toast::ToastOptions;
use leptoskit_native::components::toast::ToastPosition;
use leptoskit_native::components::toast::ToastViewport;
use leptoskit_native::components::toast::Toaster;
use leptoskit_yoga::Layout;
use leptoskit_yoga::NodeId;

const HEIGHT: f32 = 600.0;
const POSITIONS: [ToastPosition; 6] = [
	ToastPosition::TopLeft,
	ToastPosition::TopCenter,
	ToastPosition::TopRight,
	ToastPosition::BottomLeft,
	ToastPosition::BottomCenter,
	ToastPosition::BottomRight,
];

/// A toaster whose toast has opened.
fn opened(position: ToastPosition, title: &str, options: ToastOptions) -> Toaster {
	let mut toaster = Toaster::new();
	toaster.set_position(position);
	toaster.success(title, options);
	let now = Instant::now();
	toaster.poll(now);
	toaster.poll(now + Duration::from_secs(1));

	toaster
}

/// A page of this width with the toasts on it. `class` lays out the page.
fn page(toaster: &Toaster, width: f32, class: &str) -> NativeSurface<HeadlessBackend> {
	let toasts = ToastViewport(toaster.state(), Arc::new(|_| {}), Arc::new(|_, _| {}));
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(width, HEIGHT);
	surface.set_root(&View().class(class).child(toasts));

	surface
}

/// The place that holds the toasts, and what is in it after its two regions
/// for screen readers.
fn viewport(surface: &NativeSurface<HeadlessBackend>) -> (Layout, Vec<NodeId>) {
	let root = surface.root().expect("a page");
	let viewport = surface.children(root)[0];

	(
		surface.layout(viewport),
		surface.children(viewport)[2..].to_vec(),
	)
}

#[test]
fn without_a_toast_nothing_of_the_page_is_covered() {
	for position in POSITIONS {
		let mut toaster = Toaster::new();
		toaster.set_position(position);
		let surface = page(&toaster, 800.0, "w-full h-full");
		let (place, toasts) = viewport(&surface);

		assert!(toasts.is_empty());
		// TalkBack passes over a live region that is nowhere on the screen.
		assert_eq!((place.width, place.height), (1.0, 1.0), "{position:?}");
	}
}

#[test]
fn a_toast_covers_only_the_edge_it_is_at() {
	let action = ToastAction::new("Undo", || None);
	let long = ToastOptions::new()
		.description("It is still in the folder for deleted notes")
		.action(action);
	let title = "Your note about the harbour was deleted";

	for position in POSITIONS {
		let toaster = opened(position, title, long.clone());

		for (width, class) in [
			(320.0, "w-full h-full"),
			(800.0, "w-full h-full"),
			(800.0, "w-full h-full flex-row"),
		] {
			let surface = page(&toaster, width, class);
			let (place, toasts) = viewport(&surface);
			let slot = surface.layout(toasts[0]);
			let pill = surface.layout(surface.children(toasts[0])[0]);
			let left = place.x + slot.x + pill.x;
			let right = width - left - pill.width;
			let edge = if position.is_top() {
				place.y
			} else {
				HEIGHT - place.y - place.height
			};
			let context = format!("{position:?} on {width}, {class}: {left} and {right}");

			assert!((edge - 16.0).abs() < 0.1, "{context}");
			assert!(left > 15.9 && right > 15.9, "{context}");
			assert_eq!(place.height, pill.height, "{context}");
			assert!(place.height < 200.0 && place.width <= 600.0, "{context}");

			match position {
				ToastPosition::TopLeft | ToastPosition::BottomLeft => assert_eq!(left, 16.0),
				ToastPosition::TopRight | ToastPosition::BottomRight => {
					assert!((right - 16.0).abs() < 0.1, "{context}");
				}
				ToastPosition::TopCenter | ToastPosition::BottomCenter => {
					assert!((left - right).abs() < 0.1, "{context}");
				}
			}
		}
	}
}

#[test]
fn an_older_toast_peeks_out_from_behind_the_newest() {
	for position in [ToastPosition::TopCenter, ToastPosition::BottomRight] {
		let mut state = opened(position, "Saved", ToastOptions::new())
			.state()
			.clone();
		let mut newer = Toaster::new();
		newer.info("Sent", ToastOptions::new().id("newer"));
		state.toasts.extend(newer.state().toasts.iter().cloned());
		let toasts = ToastViewport(&state, Arc::new(|_| {}), Arc::new(|_, _| {}));
		let mut surface = NativeSurface::new(HeadlessBackend::new());
		surface.set_viewport(800.0, HEIGHT);
		surface.set_root(&View().class("w-full h-full").child(toasts));
		let (place, toasts) = viewport(&surface);
		let (older, newest) = (surface.layout(toasts[0]), surface.layout(toasts[1]));
		let offset = if position.is_top() {
			older.y
		} else {
			place.height - older.y - older.height
		};

		assert_eq!(offset, 10.0, "{position:?}");
		assert_eq!((newest.y, newest.height), (0.0, TOAST_SIZE), "{position:?}");
	}
}

#[test]
fn the_progress_bar_is_as_long_as_the_progress() {
	let toaster = opened(
		ToastPosition::TopLeft,
		"Uploading",
		ToastOptions::new().progress(0.4),
	);
	let surface = page(&toaster, 800.0, "w-full h-full");
	let pill = surface.children(viewport(&surface).1[0])[0];
	let track = *surface.children(pill).last().expect("a progress bar");
	let bar = surface.children(track)[0];

	assert_eq!(surface.layout(track).width, surface.layout(pill).width);
	assert!((surface.layout(bar).width - surface.layout(pill).width * 0.4).abs() < 0.1);
}

#[test]
fn a_toast_is_said_once() {
	fn live(element: &Element, found: &mut Vec<Live>) {
		let live_here = element.props.aria().effective_live(element.kind);

		if live_here != Live::Off {
			found.push(live_here);
		}

		for child in &element.children {
			live(child, found);
		}
	}

	let toaster = opened(ToastPosition::TopCenter, "Saved", ToastOptions::new());
	let mut found = Vec::new();
	live(
		&ToastViewport(toaster.state(), Arc::new(|_| {}), Arc::new(|_, _| {})),
		&mut found,
	);

	assert_eq!(found, [Live::Polite, Live::Assertive]);
}
