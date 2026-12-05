//! Complete native Forms & Inputs showcase screen.

use leptoskit::prelude::*;

use crate::ScreenState;

#[component]
fn FieldLabel(id: &'static str, text: &'static str) -> Element {
	Text(text)
		.id(id)
		.class("text-xs font-semibold text-slate-600")
}

#[component]
fn TextAndPickersCard(state: &ScreenState) -> Element {
	let seats = state.draft_or("seats", "5");
	let region = state.draft_or("region", "us-east");
	let accent = state.draft_or("accent", "#2563eb");

	View()
		.class("p-5 bg-white rounded-xl gap-4 border border-slate-200")
		.child(Heading(2, "Text, Numeric & Pickers").class("text-lg font-semibold"))
		.child(
			View()
				.class("gap-1.5")
				.child(FieldLabel("lbl-name", "Project name (required)"))
				.child(
					TextInput()
						.id("field-name")
						.name("project_name")
						.required(true)
						.aria_labelled_by(["lbl-name"])
						.placeholder("e.g. Acme Portal")
						.value(state.draft("project_name"))
						.on_change(state.set_draft("project_name"))
						.class("w-full h-10 px-3 rounded-lg border border-slate-300 bg-white"),
				),
		)
		.child(
			View()
				.class("gap-1.5")
				.child(FieldLabel("lbl-secret", "API token"))
				.child(
					PasswordInput()
						.id("field-secret")
						.name("api_token")
						.aria_labelled_by(["lbl-secret"])
						.placeholder("Paste secret token")
						.autocomplete("new-password")
						.value(state.password())
						.on_change(state.set_password())
						.class("w-full h-10 px-3 rounded-lg border border-slate-300 bg-white"),
				),
		)
		.child(
			View()
				.class("gap-1.5")
				.child(FieldLabel(
					"lbl-region",
					"Deploy region (Select with optgroups)",
				))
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
						.class("w-full h-10 px-3 rounded-lg border border-slate-300 bg-white"),
				),
		)
		.child(
			View()
				.class("flex-row flex-wrap gap-4")
				.child(
					View()
						.class("flex-1 min-w-32 gap-1.5")
						.child(FieldLabel("lbl-seats", "Seats (NumberInput)"))
						.child(
							NumberInput()
								.id("field-seats")
								.name("seats")
								.min("1")
								.max("500")
								.step("1")
								.aria_labelled_by(["lbl-seats"])
								.value(seats)
								.on_change(state.set_draft("seats"))
								.class(
									"w-full h-10 px-3 rounded-lg border border-slate-300 bg-white",
								),
						),
				)
				.child(
					View()
						.class("gap-1.5")
						.child(FieldLabel("lbl-color", "Accent color"))
						.child(
							View()
								.class("flex-row items-center gap-2")
								.child(
									ColorPicker()
										.id("field-color")
										.name("accent_color")
										.aria_labelled_by(["lbl-color"])
										.value(accent.clone())
										.on_change(state.set_draft("accent"))
										.class("w-12 h-10 rounded border border-slate-300"),
								)
								.child(Text(accent).class("text-xs font-mono text-slate-600")),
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
				.child(
					DatePicker()
						.id("field-date")
						.name("launch_date")
						.min("2026-01-01")
						.aria_labelled_by(["lbl-date"])
						.value(launch_date)
						.on_change(state.set_draft("launch_date"))
						.class("w-full h-10 px-3 rounded-lg border border-slate-300 bg-white"),
				),
		)
		.child(
			View()
				.class("flex-1 min-w-28 gap-1.5")
				.child(FieldLabel("lbl-time", "Launch time"))
				.child(
					TimePicker()
						.id("field-time")
						.name("launch_time")
						.aria_labelled_by(["lbl-time"])
						.value(launch_time)
						.on_change(state.set_draft("launch_time"))
						.class("w-full h-10 px-3 rounded-lg border border-slate-300 bg-white"),
				),
		)
}

#[component]
fn RepoCheckboxes(state: &ScreenState) -> Element {
	let all_selected = state.is_on("repo_core") && state.is_on("repo_web");
	let some_selected = state.is_on("repo_core") || state.is_on("repo_web");
	let indeterminate = some_selected && !all_selected;

	View()
		.class("gap-2")
		.child(
			Text("Repositories (indeterminate Checkbox)")
				.class("text-xs font-semibold text-slate-600"),
		)
		.child(
			View()
				.class("flex-row items-center gap-2")
				.child(
					Checkbox(all_selected)
						.indeterminate(indeterminate)
						.accessibility_label("Select all repositories")
						.on_toggle(state.set_all_repos()),
				)
				.child(Text("Select all repositories").class("text-sm font-medium")),
		)
		.child(
			View()
				.class("flex-row flex-wrap gap-4 pl-6")
				.child(
					View()
						.class("flex-row items-center gap-2")
						.child(
							Checkbox(state.is_on("repo_core"))
								.name("repositories[]")
								.value("leptoskit/core")
								.accessibility_label("leptoskit/core")
								.on_toggle(state.set_switch("repo_core")),
						)
						.child(Text("leptoskit/core").class("text-sm")),
				)
				.child(
					View()
						.class("flex-row items-center gap-2")
						.child(
							Checkbox(state.is_on("repo_web"))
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
		.class("p-5 bg-white rounded-xl gap-4 border border-slate-200")
		.child(Heading(2, "Multi-line, Files & Choice Controls").class("text-lg font-semibold"))
		.child(
			View()
				.class("gap-1.5")
				.child(FieldLabel("lbl-notes", "Release notes (TextArea)"))
				.child(
					TextArea()
						.id("field-notes")
						.name("notes")
						.aria_labelled_by(["lbl-notes"])
						.placeholder("Describe what ships in this release...")
						.value(state.draft("notes"))
						.on_change(state.set_draft("notes"))
						.class("w-full min-h-24 p-3 rounded-lg border border-slate-300 bg-white"),
				),
		)
		.child(
			View()
				.class("gap-1.5")
				.child(FieldLabel("lbl-file", "Bundle archive (FileInput)"))
				.child(
					FileInput()
						.id("field-file")
						.name("bundle")
						.accept(".wasm,.zip,.png")
						.aria_labelled_by(["lbl-file"])
						.value(uploaded.clone())
						.on_change(state.set_draft("attachment"))
						.class("w-full"),
				)
				.child(
					Text(if uploaded.is_empty() {
						"Accepts .wasm, .zip, .png".to_owned()
					} else {
						format!("Selected: {uploaded}")
					})
					.class("text-xs text-slate-500"),
				),
		)
		.child(RepoCheckboxes(state))
		.child(
			View()
				.class("gap-2")
				.child(
					Text("Billing tier (Radio group)")
						.class("text-xs font-semibold text-slate-600"),
				)
				.child(
					View()
						.class("flex-row flex-wrap gap-4 items-center")
						.child(
							View()
								.class("flex-row items-center gap-2")
								.child(
									Radio(plan_group.clone(), state.density() == 0)
										.name("tier")
										.value("starter")
										.accessibility_label("Starter")
										.on_toggle(state.select_density(0)),
								)
								.child(Text("Starter").class("text-sm")),
						)
						.child(
							View()
								.class("flex-row items-center gap-2")
								.child(
									Radio(plan_group, state.density() == 1)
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
					"flex-row flex-wrap items-center justify-between gap-3 pt-2 border-t border-slate-200",
				)
				.child(
					Status(if submissions == 0 {
						format!("Region: {region} · Seats: {seats}")
					} else {
						format!("Submitted {submissions}× ({region}, {seats} seats)")
					})
					.class("text-xs font-medium text-indigo-700"),
				)
				.child(
					Button("Save project").submit().class(
						"px-4 py-2 rounded-lg bg-indigo-600 text-white text-sm font-semibold",
					),
				),
		)
}

/// Interactive showcase of every native form & input primitive.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	ScrollView()
		.class("w-full h-full bg-slate-100 text-slate-900")
		.child(
			View()
				.class("px-6 pb-3 bg-white pt-safe-offset-4 gap-1 border-b border-slate-200")
				.child(Text("01 / FORMS & INPUTS").class("text-xs font-semibold text-indigo-600"))
				.child(
					Heading(1, "Native Form Controls").class("text-2xl font-bold text-slate-900"),
				)
				.child(
					Text(
						"Real HTML form elements on web; native controls across desktop, mobile, and terminal.",
					)
					.class("text-sm text-slate-500"),
				),
		)
		.child(
			Form()
				.action("/api/project")
				.method(FormMethod::Post)
				.enctype(FormEnctype::Multipart)
				.on_submit(state.record_submission())
				.class("p-6 gap-5 pb-safe-offset-4")
				.child(HiddenInput("workspace_id", "ws_leptoskit_demo"))
				.child(
					View()
						.class("grid grid-cols-1 lg:grid-cols-2 gap-5")
						.child(TextAndPickersCard(state))
						.child(ChoicesAndFilesCard(state)),
				),
		)
}
