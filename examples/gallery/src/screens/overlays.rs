//! Overlays, Popovers, Dialogs, Sheets, Callouts & Loading Feedback showcase.

use leptoskit::prelude::*;

use crate::ScreenState;

#[component]
fn OverlaysCard(state: &ScreenState) -> Element {
	let show_tip = state.is_on("overlay_tip");
	let completion =
		ProgressValue::new(state.volume() / 100.0).expect("volume stays within [0, 1]");

	View()
		.class("p-5 bg-white rounded-xl gap-4 border border-slate-200")
		.child(Heading(2, "Interactive Overlays").class("text-lg font-semibold"))
		.child(
			Text(
				"Open any overlay to inspect top-layer presentation, focus trapping, and dismiss handling.",
			)
			.class("text-sm text-slate-600"),
		)
		.child(
			View()
				.class("flex-row flex-wrap gap-3")
				.child(
					Button("Open AlertDialog")
						.class("px-4 py-2 rounded-lg bg-rose-600 text-white text-sm font-semibold")
						.on_press(state.toggle("overlay_dialog")),
				)
				.child(
					Button("Open Sheet")
						.class(
							"px-4 py-2 rounded-lg bg-indigo-600 text-white text-sm font-semibold",
						)
						.on_press(state.toggle("overlay_sheet")),
				)
				.child(
					Button(if show_tip {
						"Hide Tooltip"
					} else {
						"Show Tooltip"
					})
					.id("gallery-tip-trigger")
					.class(
						"px-4 py-2 rounded-lg border border-slate-300 bg-white text-sm font-medium",
					)
					.on_press(state.toggle("overlay_tip")),
				),
		)
		.child(
			Heading(3, "Progress & Skeletons").class("text-sm font-semibold text-slate-700 pt-2"),
		)
		.child(
			View()
				.class("gap-2")
				.child(
					View()
						.class("flex-row items-center gap-3")
						.child(ActivityIndicator(true).accessibility_label("Loading preview"))
						.child(Text("Syncing live components...").class("text-xs text-slate-600")),
				)
				.child(
					LinearProgressIndicator(Progress::Determinate(completion))
						.class("w-full")
						.accessibility_label("Upload progress"),
				)
				.child(
					LinearProgressIndicator(Progress::Indeterminate)
						.class("w-full")
						.accessibility_label("Background indexing"),
				),
		)
		.child(
			View()
				.class("flex-row items-center gap-3 p-3 rounded-lg bg-slate-50")
				.child(SkeletonCircle(36.0))
				.child(View().class("flex-1 min-w-0").child(SkeletonText(2))),
		)
}

#[component]
fn CalloutsCard() -> Element {
	View()
		.class("p-5 bg-white rounded-xl gap-3 border border-slate-200")
		.child(Heading(2, "Callouts & Live Regions").class("text-lg font-semibold"))
		.child(Callout(
			CalloutTone::Info,
			"Progressive enhancement",
			"Forms submit natively even before Wasm hydrates.",
		))
		.child(Callout(
			CalloutTone::Success,
			"Deployment healthy",
			"All 5 platform targets passed verification.",
		))
		.child(Callout(
			CalloutTone::Warning,
			"Approaching quota",
			"85% of monthly build minutes used.",
		))
		.child(Callout(
			CalloutTone::Danger,
			"Action required",
			"Rotate your signing key before the next OTA release.",
		))
		.child(Status("Live status region: ready").class("text-xs text-slate-600 pt-1"))
}

/// Interactive showcase of overlays and feedback components.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let show_dialog = state.is_on("overlay_dialog");
	let show_sheet = state.is_on("overlay_sheet");
	let show_tip = state.is_on("overlay_tip");

	let mut root = ScrollView()
		.class("w-full h-full bg-slate-100 text-slate-900")
		.child(
			View()
				.class("px-6 pb-3 bg-white pt-safe-offset-4 gap-1 border-b border-slate-200")
				.child(
					Text("02 / OVERLAYS & FEEDBACK").class("text-xs font-semibold text-indigo-600"),
				)
				.child(
					Heading(1, "Dialogs, Sheets & Status")
						.class("text-2xl font-bold text-slate-900"),
				)
				.child(
					Text(
						"Native top-layer dialogs and popovers on web; sheets and live regions everywhere.",
					)
					.class("text-sm text-slate-600"),
				),
		)
		.child(
			View()
				.class("p-6 gap-5 pb-safe-offset-4 grid grid-cols-1 lg:grid-cols-2")
				.child(OverlaysCard(state))
				.child(CalloutsCard()),
		);

	if show_tip {
		root = root.child(Tooltip(
			"gallery-tip-trigger",
			"Anchored via Popover + Placement::Above",
			true,
		));
	}

	if show_dialog {
		root = root.child(AlertDialog(
			"gallery-delete",
			"Delete preview environment?",
			"This removes the staging deployment and its ephemeral database.",
			"Delete environment",
			"Cancel",
			true,
			state.toggle("overlay_dialog"),
			state.toggle("overlay_dialog"),
		));
	}

	if show_sheet {
		root = root.child(Sheet(
			"gallery-inspector",
			"Component Inspector",
			SheetSide::Right,
			true,
			state.toggle("overlay_sheet"),
			View()
				.class("gap-3")
				.child(
					Text("Slide-over sheets compose over Modal so Escape, backdrop clicks, and screen readers work automatically.")
						.class("text-sm text-slate-600"),
				)
				.child(StatCard("Active primitives", "33", Some("100% cross-platform"))),
		));
	}

	root
}
