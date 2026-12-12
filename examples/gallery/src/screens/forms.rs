//! Complete native Forms & Inputs showcase screen.

use leptoskit::prelude::*;

use super::components::ACTION;
use super::components::CARD;
use super::components::GRID;
use super::components::StudioFrame;
use super::components::StudioHeader;
use crate::ScreenState;

// Draw the frame around the control so native text fields get the same
// inset as browser inputs, even when the widget ignores its own padding.
#[component]
fn FieldBox(input: Element) -> Element {
	View()
		.class("w-full min-w-0 h-11 px-3 py-2 rounded-lg border border-slate-500 bg-white")
		.child(input.class("w-full min-w-0 h-full border-0 text-slate-900"))
}

#[component]
fn FieldLabel(id: &'static str, text: &'static str) -> Element {
	Text(text)
		.id(id)
		.class("text-sm font-semibold text-slate-800")
}

#[component]
fn TextAndPickersCard(state: &ScreenState) -> Element {
	let seats = state.draft_or("seats", "5");
	let region = state.draft_or("region", "us-east");
	let accent = state.draft_or("accent", "#2563eb");

	View()
		.class(CARD)
		.child(Heading(2, "Project settings").class("text-xl font-bold text-slate-900"))
		.child(
			View()
				.class("gap-1.5")
				.child(FieldLabel("lbl-name", "Project name (required)"))
				.child(FieldBox(
					TextInput()
						.id("field-name")
						.name("project_name")
						.required(true)
						.aria_labelled_by(["lbl-name"])
						.placeholder("e.g. Acme Portal")
						.value(state.draft("project_name"))
						.on_change(state.set_draft("project_name")),
				)),
		)
		.child(
			View()
				.class("gap-1.5")
				.child(FieldLabel("lbl-secret", "API token"))
				.child(FieldBox(
					PasswordInput()
						.id("field-secret")
						.name("api_token")
						.aria_labelled_by(["lbl-secret"])
						.placeholder("Enter a demo token")
						.autocomplete("new-password")
						.value(state.password())
						.on_change(state.set_password()),
				)),
		)
		.child(
			View()
				.class("gap-1.5")
				.child(
					View()
						.class("flex-row flex-wrap items-center gap-2 justify-between")
						.child(FieldLabel("lbl-region", "Deploy region (required)"))
						.child(Text(region.clone()).class("text-sm font-mono text-indigo-800")),
				)
				.child(
					Select()
						.id("field-region")
						.name("region")
						.required(true)
						.aria_labelled_by(["lbl-region"])
						.value(region)
						.option_item(
							SelectOption::new("us-east", "US East (Virginia)").group("Americas"),
						)
						.option_item(
							SelectOption::new("us-west", "US West (Oregon)").group("Americas"),
						)
						.option_item(
							SelectOption::new("eu-west", "EU West (Frankfurt)").group("Europe"),
						)
						.option_item(
							SelectOption::new("ap-south", "AP South (coming soon)")
								.group("Asia Pacific")
								.disabled(true),
						)
						.on_change(state.set_draft("region"))
						.class(
							"w-full min-w-0 h-11 px-3 rounded-lg border border-slate-500 bg-white text-slate-900",
						),
				),
		)
		.child(
			View()
				.class("flex-row flex-wrap gap-4")
				.child(
					View()
						.class("flex-1 min-w-32 gap-1.5")
						.child(FieldLabel("lbl-seats", "Seats (1–500)"))
						.child(FieldBox(
							NumberInput()
								.id("field-seats")
								.name("seats")
								.min("1")
								.max("500")
								.step("1")
								.aria_labelled_by(["lbl-seats"])
								.value(seats)
								.on_change(state.set_draft("seats")),
						)),
				)
				.child(
					View()
						.class("gap-1.5")
						.child(FieldLabel("lbl-color", "Accent color"))
						.child(
							View()
								.class("flex-row items-center gap-2 min-h-11")
								.child(
									ColorPicker()
										.id("field-color")
										.name("accent_color")
										.aria_labelled_by(["lbl-color"])
										.value(accent.clone())
										.with_props(|props| props.background = Color::hex(&accent))
										.on_change(state.set_draft("accent"))
										.class("w-12 h-11 rounded-lg border border-slate-500"),
								)
								.child(Text(accent).class("text-sm font-mono text-slate-700")),
						),
				),
		)
		.child(DateAndTimeRow(state))
}

#[component]
fn DateAndTimeRow(state: &ScreenState) -> Element {
	let launch_date = state.draft_or("launch_date", "2026-12-15");
	let launch_time = state.draft_or("launch_time", "09:30");

	View()
		.class("flex-row flex-wrap gap-4")
		.child(
			View()
				.class("flex-1 min-w-36 gap-1.5")
				.child(FieldLabel("lbl-date", "Launch date"))
				.child(FieldBox(
					DatePicker()
						.id("field-date")
						.name("launch_date")
						.min("2026-01-01")
						.aria_labelled_by(["lbl-date"])
						.value(launch_date)
						.on_change(state.set_draft("launch_date")),
				)),
		)
		.child(
			View()
				.class("flex-1 min-w-28 gap-1.5")
				.child(FieldLabel("lbl-time", "Launch time"))
				.child(FieldBox(
					TimePicker()
						.id("field-time")
						.name("launch_time")
						.aria_labelled_by(["lbl-time"])
						.value(launch_time)
						.on_change(state.set_draft("launch_time")),
				)),
		)
}

#[component]
fn RepoCheckboxes(state: &ScreenState) -> Element {
	let all_selected = state.is_on("repo_core") && state.is_on("repo_web");
	let some_selected = state.is_on("repo_core") || state.is_on("repo_web");
	let indeterminate = some_selected && !all_selected;

	View()
		.class("gap-1 p-3 bg-slate-50 rounded-lg")
		.child(Text("Repositories").class("text-sm font-semibold text-slate-800"))
		.child(
			View()
				.class("flex-row items-center gap-2 min-h-11")
				.child(
					Checkbox(all_selected)
						.class("size-6")
						.indeterminate(indeterminate)
						.accessibility_label("Select all repositories")
						.on_toggle(state.set_all_repos()),
				)
				.child(Text("Select all repositories").class("text-sm font-medium")),
		)
		.child(
			View()
				.class("flex-row flex-wrap gap-1 lg:gap-4 pl-6")
				.child(
					View()
						.class("flex-row items-center gap-2 min-h-11")
						.child(
							Checkbox(state.is_on("repo_core"))
								.class("size-6")
								.name("repositories[]")
								.value("leptoskit/core")
								.accessibility_label("leptoskit/core")
								.on_toggle(state.set_switch("repo_core")),
						)
						.child(Text("leptoskit/core").class("text-sm")),
				)
				.child(
					View()
						.class("flex-row items-center gap-2 min-h-11")
						.child(
							Checkbox(state.is_on("repo_web"))
								.class("size-6")
								.name("repositories[]")
								.value("leptoskit/web")
								.accessibility_label("leptoskit/web")
								.on_toggle(state.set_switch("repo_web")),
						)
						.child(Text("leptoskit/web").class("text-sm")),
				),
		)
}

#[component]
fn ChoicesAndFilesCard(state: &ScreenState) -> Element {
	let plan_group = RadioGroup::new("gallery-plan").expect("literal group name is valid");
	let seats = state.draft_or("seats", "5");
	let region = state.draft_or("region", "us-east");
	let uploaded = state.draft("attachment");
	let submissions = state.submissions();

	View()
		.class(CARD)
		.child(Heading(2, "Release details").class("text-xl font-bold text-slate-900"))
		.child(
			View()
				.class("gap-1.5")
				.child(FieldLabel("lbl-notes", "Release notes"))
				.child(
					View()
						.class(
							"w-full min-w-0 h-24 p-3 rounded-lg border border-slate-500 bg-white",
						)
						.child(
							TextArea()
								.id("field-notes")
								.name("notes")
								.aria_labelled_by(["lbl-notes"])
								.placeholder("Describe what ships in this release...")
								.value(state.draft("notes"))
								.on_change(state.set_draft("notes"))
								.class("w-full h-full border-0 text-slate-900"),
						),
				),
		)
		.child(
			View()
				.class("gap-1.5 p-3 bg-slate-50 rounded-lg border border-slate-300")
				.child(FieldLabel("lbl-file", "Bundle archive"))
				.child(
					FileInput()
						.id("field-file")
						.name("bundle")
						.accept(".wasm,.zip,.png")
						.aria_labelled_by(["lbl-file"])
						.value(uploaded.clone())
						.on_change(state.set_draft("attachment"))
						.class("min-w-0 w-full min-h-8"),
				)
				.child(
					Text(if uploaded.is_empty() {
						"No bundle selected · .wasm, .zip, .png".to_owned()
					} else {
						format!("Selected: {uploaded}")
					})
					.class("text-[13px] text-slate-700"),
				),
		)
		.child(RepoCheckboxes(state))
		.child(
			View()
				.class("gap-2")
				.child(Text("Billing tier").class("text-sm font-semibold text-slate-800"))
				.child(
					View()
						.class("flex-row flex-wrap gap-4 items-center")
						.child(
							View()
								.class("flex-row items-center gap-2 min-h-11")
								.child(
									Radio(plan_group.clone(), state.density() == 0)
										.class("size-6")
										.name("tier")
										.value("starter")
										.accessibility_label("Starter")
										.on_toggle(state.select_density(0)),
								)
								.child(Text("Starter").class("text-sm")),
						)
						.child(
							View()
								.class("flex-row items-center gap-2 min-h-11")
								.child(
									Radio(plan_group, state.density() == 1)
										.class("size-6")
										.name("tier")
										.value("pro")
										.accessibility_label("Pro")
										.on_toggle(state.select_density(1)),
								)
								.child(Text("Pro").class("text-sm")),
						),
				),
		)
		.child(
			View()
				.class(
					"flex-row flex-wrap items-center justify-between gap-3 pt-3 border-t border-slate-200",
				)
				.child(
					Status(if submissions == 0 {
						format!("Region: {region} · Seats: {seats}")
					} else {
						format!("Submitted {submissions}× ({region}, {seats} seats)")
					})
					.class("text-sm font-semibold text-indigo-800"),
				)
				.child(Button("Save project").submit().class(ACTION)),
		)
}

/// Interactive showcase of every native form & input primitive.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	StudioFrame(
		ScrollView()
			.class("w-full h-full")
			.child(StudioHeader(
				"01 / FORMS & INPUTS",
				"Native form controls",
				"Set up a release, then save the project to see the submission status.",
			))
			.child(
				Form()
					.action("/api/project")
					.method(FormMethod::Post)
					.enctype(FormEnctype::Multipart)
					.on_submit(state.record_submission())
					.class("w-full")
					.child(HiddenInput("workspace_id", "ws_leptoskit_demo"))
					.child(
						View()
							.class(GRID)
							.child(TextAndPickersCard(state))
							.child(ChoicesAndFilesCard(state)),
					),
			),
	)
}
