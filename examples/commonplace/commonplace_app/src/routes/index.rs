//! `/`: the library. Every project, and a form to start a new one.

use leptoskit::prelude::*;
use leptoskit_router::Route;

use crate::routes::Navigation;
use crate::routes::Project;
use crate::store::Load;
use crate::store::Store;
use crate::ui;

/// Names the route `Library` instead of `Index`.
#[derive(Route, Clone, Debug, PartialEq)]
pub struct Library;

#[component]
pub fn Page(navigation: &Navigation) -> Element {
	let store = Store::current();
	let library = store.with(|state| state.library.clone());
	let (title, question, busy) = store.with(|state| {
		(
			state.new_project.title.clone(),
			state.new_project.question.clone().unwrap_or_default(),
			state.busy,
		)
	});

	let projects = match library {
		Load::Idle | Load::Loading => ui::Loading::builder().what("your projects").build(),
		Load::Failed(message) => ui::Problem::builder().message(&message).build(),

		Load::Ready(projects) if projects.is_empty() => {
			Text("No projects yet. Start one, then clip quotes into it from anything you read.")
				.class(ui::QUIET)
		}

		Load::Ready(projects) => View().class("gap-3").children(
			projects
				.into_iter()
				.map(|summary| {
					let counts = format!("{} sources · {} clips", summary.sources, summary.clips);
					navigation
						.link(
							Project {
								project: summary.project.id,
							},
							summary.project.title.clone(),
						)
						.child(
							ui::PanelCard::builder()
								.build()
								.child(Text(summary.project.title).class(
									"text-lg font-semibold text-amber-800 dark:text-amber-300",
								))
								.children(
									summary
										.project
										.question
										.map(|question| Text(question).class("leading-relaxed")),
								)
								.child(Text(counts).class(ui::QUIET)),
						)
				})
				.collect::<Fragment>(),
		),
	};

	let navigation = navigation.clone();
	let list = View()
		.class("gap-4 min-w-0 lg:flex-1")
		.child(ui::Title::builder().text("Your projects").build())
		.children(crate::browser::SAFARI.map(|steps| {
			ui::PanelCard::builder()
				.build()
				.child(Text(steps).class(ui::QUIET))
		}))
		.child(projects);

	View()
		.class("gap-5 lg:flex-row lg:items-start lg:gap-8")
		.child(list)
		.child(
			ui::PanelCard::builder()
				.build()
				.class("lg:w-96")
				.child(ui::Section::builder().text("Start a project").build())
				.child(
					ui::Field::builder()
						.label("Title")
						.value(&title)
						.placeholder("Urban heat islands")
						.on_change(|value| {
							Store::current()
								.new_project()
								.update(|form| form.title = value.to_owned())
						})
						.build(),
				)
				.child(
					ui::Field::builder()
						.label("Question")
						.value(&question)
						.placeholder("Why are cities hotter than the country around them?")
						.on_change(|value| {
							Store::current()
								.new_project()
								.update(|form| form.question = Some(value.to_owned()));
						})
						.build(),
				)
				.child(
					ui::Primary::builder()
						.label("Create project")
						.enabled(!busy)
						.on_press(move || {
							let navigation = navigation.clone();
							Store::current().create_project(move |project| {
								navigation.navigate(Project { project })
							});
						})
						.build(),
				),
		)
}
