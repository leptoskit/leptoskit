//! Edit exceptions independently of the catalogue and of plan grants.

use std::fmt::Display;
use std::str::FromStr;
use std::sync::Arc;

use leptoskit::native::Keyboard;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit_cloud::operator::Ceiling;
use leptoskit_cloud::operator::LimitOverrides;
use leptoskit_cloud::operator::OrganizationLimitSummary;
use leptoskit_cloud::operator::SetOrganizationLimits;
use leptoskit_cloud::operator::SetPriceCatalogue;
use leptoskit_cloud::pricing::Catalogue;
use serde_json::Value;

use super::text_input;
use crate::components::Kind;
use crate::components::button;
use crate::components::field;
use crate::components::field_with_buttons;
use crate::components::notice;
use crate::components::problem;
use crate::console::Console;
use crate::console::LimitDraft;
use crate::console::Load;
use crate::console::rpc_problem;
use crate::style;

fn typed<T: Display>(limit: Ceiling<T>) -> String {
	match limit {
		Ceiling::Inherit => String::new(),
		Ceiling::Unlimited => "unlimited".to_owned(),
		Ceiling::Set(value) => value.to_string(),
	}
}

fn parse<T: FromStr>(text: &str, label: &str) -> Result<Ceiling<T>, String> {
	match text.trim() {
		"" => Ok(Ceiling::Inherit),
		value if value.eq_ignore_ascii_case("unlimited") => Ok(Ceiling::Unlimited),
		value => value
			.parse()
			.map(Ceiling::Set)
			.map_err(|_| format!("Check the value for {label}.")),
	}
}

impl LimitDraft {
	fn new(original: OrganizationLimitSummary, values: LimitOverrides) -> Self {
		Self {
			original,
			projects: typed(values.projects),
			organizations: typed(values.organizations),
			domains: typed(values.custom_domains),
			size: typed(values.max_size),
			replicas: typed(values.max_replicas),
			sleep: values
				.require_sleep
				.map(|value| value.to_string())
				.unwrap_or_default(),
		}
	}

	fn changes(&self) -> Result<SetOrganizationLimits, String> {
		let overrides = LimitOverrides {
			projects: parse(&self.projects, "projects")?,
			organizations: parse(&self.organizations, "organisations")?,
			custom_domains: parse(&self.domains, "custom domains")?,
			max_size: parse(&self.size, "process size")?,
			max_replicas: parse(&self.replicas, "replicas")?,
			require_sleep: match self.sleep.trim() {
				"" => None,
				"true" => Some(true),
				"false" => Some(false),
				_ => return Err("Enter true or false for sleep, or leave it blank.".to_owned()),
			},
		};
		Ok(SetOrganizationLimits {
			id: self.original.id,
			previous: self.original.overrides,
			overrides,
		})
	}
}

/// The slug field and the button that looks its organisation up.
fn limit_lookup(console: &Console, saving: bool) -> Element {
	let state = console.operator;
	let lookup = move || {
		let slug = state.limit_slug.get_untracked().trim().to_owned();
		if !saving && !slug.is_empty() {
			state.limit_draft.set(None);
			state.save_limits.reset();
			if state.lookup.get_untracked().as_ref() == Some(&slug) {
				drop(state.limits.refetch());
			} else {
				state.lookup.set(Some(slug));
			}
		}
	};

	field_with_buttons(
		field(
			"operator-limit-slug",
			"Organisation slug",
			text_input(
				console,
				&state.limit_slug.get(),
				Keyboard::Text,
				!saving,
				move |text| {
					state.limit_slug.set(text.to_owned());
					state.lookup.set(None);
					state.limit_draft.set(None);
					state.save_limits.reset();
				},
				Arc::new(lookup),
			)
			.placeholder("acme"),
			None,
		),
		[button(Kind::Secondary, "Look up limits", None, lookup).enabled(!saving)],
	)
}

pub(super) fn limits(console: &Console) -> Vec<Element> {
	let state = console.operator;
	let saving = state.save_limits.is_pending();
	let mut body = vec![
		Text(
			"Use a personal organisation’s slug to change one account. Its plan and billing stay the same.",
		)
		.class(style::SECONDARY),
		limit_lookup(console, saving),
	];
	let Some(slug) = state.lookup.get() else {
		return body;
	};
	let summary = match Load::of(&state.limits, rpc_problem) {
		Load::Ready(summary) if summary.organization == slug => summary,
		Load::Failed(error) => {
			body.push(problem(error));
			return body;
		}
		_ => {
			body.push(notice("Loading limits…"));
			return body;
		}
	};
	let current = summary.effective;
	let draft = state
		.limit_draft
		.get()
		.unwrap_or_else(|| LimitDraft::new(summary.clone(), summary.overrides));
	body.push(
		Heading(
			3,
			format!("{} · {}", draft.original.organization, draft.original.plan),
		)
		.class(style::LABEL),
	);
	body.push(Text("Leave a field blank to follow the plan. Enter unlimited to remove a ceiling. The current limits appear as hints.").class(style::SECONDARY));
	let update = {
		let draft = draft.clone();
		move |change: fn(&mut LimitDraft, &str), value: &str| {
			state.save_limits.reset();
			state
				.limit_draft
				.update(|form| change(form.get_or_insert_with(|| draft.clone()), value));
		}
	};
	let unlimited = update.clone();
	let input =
		|key: &str, label: &str, value: &str, hint: String, change: fn(&mut LimitDraft, &str)| {
			let update = update.clone();
			field(
				&format!("operator-limit-{key}"),
				label,
				text_input(
					console,
					value,
					Keyboard::Text,
					!saving,
					move |value| update(change, value),
					Arc::new(|| {}),
				)
				.placeholder(hint),
				None,
			)
		};
	body.push(field_with_buttons(
		input(
			"projects",
			"Projects",
			&draft.projects,
			hint(current.projects),
			|d, v| v.clone_into(&mut d.projects),
		),
		[
			button(Kind::Secondary, "Unlimited projects", None, move || {
				unlimited(|d, v| v.clone_into(&mut d.projects), "unlimited");
			})
			.enabled(!saving),
		],
	));
	if draft.original.personal {
		body.push(input(
			"organizations",
			"Unpaid organisations",
			&draft.organizations,
			hint(current.organizations),
			|d, v| v.clone_into(&mut d.organizations),
		));
	}
	body.push(input(
		"domains",
		"Custom domains",
		&draft.domains,
		hint(current.custom_domains),
		|d, v| v.clone_into(&mut d.domains),
	));
	body.push(input(
		"size",
		"Largest process (xs, s, m, l, xl)",
		&draft.size,
		hint(current.max_size),
		|d, v| v.clone_into(&mut d.size),
	));
	body.push(input(
		"replicas",
		"Replicas per process",
		&draft.replicas,
		hint(current.max_replicas),
		|d, v| v.clone_into(&mut d.replicas),
	));
	body.push(input(
		"sleep",
		"Require sleep (true or false)",
		&draft.sleep,
		current.require_sleep.to_string(),
		|d, v| v.clone_into(&mut d.sleep),
	));
	body.extend(limit_actions(console, draft, saving));
	body
}

/// What is wrong with the draft, the buttons that save or clear it, and how
/// the last save went.
fn limit_actions(console: &Console, draft: LimitDraft, saving: bool) -> Vec<Element> {
	let state = console.operator;
	let mut body = Vec::new();
	let changes = draft.changes();
	if let Err(error) = &changes {
		body.push(problem(error));
	}
	let valid = changes.is_ok();
	body.push(
		View()
			.class("flex-row flex-wrap gap-2")
			.child(
				button(
					Kind::Primary,
					"Save limits",
					saving.then_some("Saving…"),
					move || {
						if let Ok(args) = &changes {
							state.save_limits.mutate_with(
								args.clone(),
								MutateCallbacks::new().on_success(move |_| {
									state.limit_draft.set(None);
								}),
							);
						}
					},
				)
				.enabled(valid && !saving),
			)
			.child(
				button(Kind::Quiet, "Clear overrides", None, move || {
					let cleared =
						LimitDraft::new(draft.original.clone(), LimitOverrides::default());
					state.save_limits.reset();
					state.limit_draft.set(Some(cleared));
				})
				.enabled(!saving),
			),
	);
	if let Some(error) = state.save_limits.error() {
		body.push(problem(rpc_problem(&error)));
	} else if let Some(saved) = state.save_limits.data() {
		body.push(notice(format!("Saved limits for {}.", saved.organization)));
	}
	body
}

fn hint<T: Display>(value: Option<T>) -> String {
	value.map_or_else(|| "unlimited".to_owned(), |value| value.to_string())
}

pub(super) fn catalogue(console: &Console) -> Vec<Element> {
	let state = console.operator;
	let current = match Load::of(&state.catalogue, rpc_problem) {
		Load::Ready(value) if value.json.is_some() => value,
		Load::Ready(_) => {
			return vec![
				Text("Configure a deployment catalogue to enable pricing.").class(style::SECONDARY),
			];
		}
		Load::Loading => return vec![notice("Loading prices…")],
		Load::Failed(error) => return vec![problem(error)],
	};
	let mut body = vec![
		Text(if current.revision.is_some() {
			"This cloud uses a saved catalogue. Restoring defaults uses the deployment file again."
		} else {
			"This cloud uses the deployment catalogue. Saving changes here replaces it for everyone."
		})
		.class(style::SECONDARY),
	];
	if let Some(draft) = state.catalogue_draft.get() {
		let busy = state.save_catalogue.is_pending();
		let reset = draft.json.is_none();
		if let Some(json) = draft.json {
			body.push(Text("Prices use minor units. Changes affect all accounts, including usage estimates for this month. Update payment provider prices separately.").class(style::SECONDARY));
			body.extend(editor(console, &json, busy));
		} else {
			body.push(Text("Replace all saved plans and prices with the deployment defaults? Organisation overrides will stay in place.").class(style::SECONDARY));
		}
		body.push(
			View()
				.class("flex-row flex-wrap gap-2")
				.child(button(
					Kind::Primary,
					if reset {
						"Confirm restore"
					} else {
						"Save catalogue"
					},
					busy.then_some("Saving…"),
					move || {
						if let Some(draft) = state.catalogue_draft.get_untracked() {
							state.save_catalogue.mutate_with(
								SetPriceCatalogue {
									revision: draft.revision,
									json: draft.json,
								},
								MutateCallbacks::new()
									.on_success(move |_| state.catalogue_draft.set(None)),
							);
						}
					},
				))
				.child(
					button(Kind::Quiet, "Cancel", None, move || {
						state.save_catalogue.reset();
						state.catalogue_draft.set(None);
					})
					.enabled(!busy),
				),
		);
	} else {
		let revision = current.revision;
		body.push(
			View()
				.class("flex-row flex-wrap gap-2")
				.child(button(Kind::Secondary, "Edit catalogue", None, move || {
					state.save_catalogue.reset();
					state.editing_plan.set(Some(0));
					state.catalogue_draft.set(Some(current.clone()));
				}))
				.children(revision.map(|revision| {
					button(Kind::Quiet, "Restore defaults", None, move || {
						state.save_catalogue.reset();
						state.catalogue_draft.set(Some(
							leptoskit_cloud::operator::CatalogueSettings {
								revision: Some(revision),
								json: None,
							},
						));
					})
				})),
		);
	}
	if let Some(error) = state.save_catalogue.error() {
		body.push(problem(rpc_problem(&error)));
	} else if state.save_catalogue.data().is_some() {
		body.push(notice("Catalogue updated."));
	}
	body
}

/// Both editors work on the same revision and draft. Only offer the form for
/// validated JSON, so switching views cannot discard a partial manual edit.
fn editor(console: &Console, json: &str, busy: bool) -> Vec<Element> {
	let state = console.operator;
	let mut body = Vec::new();
	let selected = state.editing_plan.get();
	let mut tabs = View().class("flex-row flex-wrap gap-2");
	if let Ok(catalogue) = serde_json::from_str::<Catalogue>(json) {
		for (index, plan) in catalogue.plans().iter().enumerate() {
			let kind = if Some(index) == selected {
				Kind::Primary
			} else {
				Kind::Secondary
			};
			tabs = tabs.child(
				button(kind, plan.name.clone(), None, move || {
					state.editing_plan.set(Some(index));
				})
				.enabled(!busy),
			);
		}
	} else if selected.is_none() {
		body.push(problem(
			"Check the catalogue before switching back to the plan editor.",
		));
	}
	body.push(
		tabs.child(
			button(Kind::Quiet, "Edit JSON", None, move || {
				state.editing_plan.set(None);
			})
			.enabled(!busy),
		),
	);
	if let Some(index) = selected {
		body.extend(plan_fields(console, json, index, busy));
	} else {
		body.push(field(
			"operator-prices",
			"Price catalogue (JSON)",
			TextArea()
				.class(style::MONO)
				.class("h-96")
				.value(json)
				.enabled(!busy)
				.on_change(move |text: &str| {
					state.save_catalogue.reset();
					state.catalogue_draft.update(|draft| {
						if let Some(draft) = draft {
							draft.json = Some(text.to_owned());
						}
					});
				}),
			None,
		));
	}
	body
}

fn plan_fields(console: &Console, json: &str, index: usize, busy: bool) -> Vec<Element> {
	let state = console.operator;
	let Ok(value) = serde_json::from_str::<Value>(json) else {
		return vec![problem("Check the catalogue JSON.")];
	};
	let plan = &value["plans"][index];
	let mut body = vec![Text("Leave a limit blank for unlimited. A blank monthly price means pricing by agreement. Edit JSON to change meter rates, allowances or the starting plan.").class(style::SECONDARY)];
	for (key, label) in [
		("name", "Plan name"),
		("monthly", "Monthly price"),
		("included_usage", "Included usage"),
		("spend_cap", "Spend cap"),
		("projects", "Project limit"),
		("custom_domains", "Domain limit"),
		("organizations", "Unpaid organisation limit"),
		("max_size", "Largest process (xs, s, m, l, xl)"),
		("max_replicas", "Replicas per process"),
		("require_sleep", "Require sleep (true or false)"),
	] {
		let limit = !matches!(key, "name" | "monthly" | "included_usage" | "spend_cap");
		if key == "organizations"
			&& plan["id"]
				!= value["starting_plan"]
					.as_str()
					.unwrap_or(Catalogue::LEGACY_START)
		{
			continue;
		}
		let field_value = if limit {
			&plan["limits"][key]
		} else {
			&plan[key]
		};
		let text = match field_value {
			Value::Null => String::new(),
			Value::String(text) => text.clone(),
			value => value.to_string(),
		};
		body.push(field(
			&format!("operator-plan-{key}"),
			label,
			text_input(
				console,
				&text,
				Keyboard::Text,
				!busy,
				move |text| {
					state.save_catalogue.reset();
					state.catalogue_draft.update(|draft| {
						let Some(json) = draft.as_mut().and_then(|draft| draft.json.as_mut())
						else {
							return;
						};
						let Ok(mut catalogue) = serde_json::from_str::<Value>(json) else {
							return;
						};
						let plan = &mut catalogue["plans"][index];
						let section = if limit { &mut plan["limits"] } else { plan };
						let raw = || Value::String(text.to_owned());
						section[key] = match key {
							"name" => raw(),
							"require_sleep" => {
								text.parse::<bool>().map_or_else(|_| raw(), Value::Bool)
							}
							"included_usage" if text.is_empty() => raw(),
							_ if text.is_empty() => Value::Null,
							"max_size" => raw(),
							_ => text.parse::<u64>().map_or_else(|_| raw(), Value::from),
						};
						if let Ok(updated) = serde_json::to_string_pretty(&catalogue) {
							*json = updated;
						}
					});
				},
				Arc::new(|| {}),
			),
			None,
		));
	}
	body
}
