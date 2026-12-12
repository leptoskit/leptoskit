//! Overlays, Popovers, Dialogs, Sheets, Callouts & Loading Feedback showcase.

use leptoskit::prelude::*;

use super::components::ACTION;
use super::components::CARD;
use super::components::GRID;
use super::components::StudioFrame;
use super::components::StudioHeader;
use crate::ScreenState;

#[component]
fn OverlaysCard(state: &ScreenState) -> Element {
	let show_tip = state.is_on("overlay_tip");
	let completion =
		ProgressValue::new(state.volume() / 100.0).expect("volume stays within [0, 1]");

	View()
		.class(CARD)
		.child(Heading(2, "Interactive overlays").class("text-xl font-bold text-slate-900"))
		.child(
			Text(
				"The dialog asks for confirmation. The sheet opens an inspector on the right.",
			)
			.class("text-sm text-slate-600"),
		)
		.child(
			View()
				.class("flex-row flex-wrap gap-3")
				.child(
					Button("Open AlertDialog")
						.class("min-h-11 px-4 py-3 rounded-lg border border-rose-700 bg-rose-50 text-rose-800 text-sm font-semibold")
						.on_press(state.toggle("overlay_dialog")),
				)
				.child(
					Button("Open Sheet")
						.class(ACTION)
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
						"min-h-11 px-4 py-3 rounded-lg border border-slate-500 bg-white text-slate-900 text-sm font-semibold",
					)
					.on_press(state.toggle("overlay_tip")),
				),
		)
		.child(
			Heading(3, "Loading states").class("text-lg font-bold text-slate-900 pt-4 border-t border-slate-200"),
		)
		.child(
			View()
				.class("gap-3")
				.child(
					View()
						.class("flex-row items-center gap-3")
						.child(ActivityIndicator(true).accessibility_label("Loading preview"))
						.child(Text("Syncing components…").class("flex-1 min-w-0 text-sm text-slate-700")),
				)
				.child(
					View()
						.class("flex-row justify-between items-center gap-2")
						.child(Text("Upload progress").class("text-sm font-semibold text-slate-700"))
						.child(Text(format!("{:.0}%", state.volume())).class("text-sm font-bold text-indigo-700")),
				)
				.child(
					LinearProgressIndicator(Progress::Determinate(completion))
						.class("w-full")
						.accessibility_label("Upload progress"),
				)
				.child(Text("Background indexing").class("text-sm font-semibold text-slate-700"))
				.child(
					LinearProgressIndicator(Progress::Indeterminate)
						.class("w-full")
						.accessibility_label("Background indexing"),
				),
		)
		.child(
			View()
				.class("flex-row items-center gap-3 p-4 rounded-lg bg-slate-50")
				.child(SkeletonCircle(36.0))
				.child(View().class("flex-1 min-w-0").child(SkeletonText(2))),
		)
}

#[component]
fn CalloutsCard() -> Element {
	View()
		.class(CARD)
		.child(Heading(2, "Callouts & live regions").class("text-xl font-bold text-slate-900"))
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
		.child(
			Status("Live status region: ready").class("text-sm font-semibold text-teal-800 pt-1"),
		)
}

/// Interactive showcase of overlays and feedback components.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	let show_dialog = state.is_on("overlay_dialog");
	let show_sheet = state.is_on("overlay_sheet");
	let show_tip = state.is_on("overlay_tip");

	let mut root = ScrollView()
		.class("w-full h-full")
		.child(StudioHeader(
			"02 / OVERLAYS & FEEDBACK",
			"Dialogs, sheets & status",
			"Try a dialog, open the inspector or show a hint beside its trigger.",
		))
		.child(
			View()
				.class(GRID)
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

	StudioFrame(root)
}
