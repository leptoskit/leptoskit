//! The row that changes a logo or a profile picture: on an organisation's
//! settings, a project's settings, and the account page. It shows the one
//! there is, with "Upload a picture" ("Change" once there's one) and
//! "Remove".
//!
//! Pressing the button opens the browser's own file chooser
//! ([`crate::picture_file`]); what's chosen is made into a small PNG and
//! sent. While it's read and sent the button says so, and what came of it
//! is said after the buttons, where a screen reader hears it. Focus comes
//! back to the button afterwards.

use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;
use leptoskit::rpc::FnError;
use leptoskit_cloud::account::OrganizationSummary;
use leptoskit_cloud::account::RemoveOrganizationPicture;
use leptoskit_cloud::account::SetOrganizationPicture;
use leptoskit_cloud::projects::RemoveProjectPicture;
use leptoskit_cloud::projects::SetProjectPicture;

use crate::components::Kind;
use crate::components::Subject;
use crate::components::avatar;
use crate::components::focus_ring;
use crate::components::notice;
use crate::components::plain_button;
use crate::components::problem;
use crate::console::Console;
use crate::console::pictures::Said;
use crate::picture_file::Picked;
use crate::style;

/// Whose picture a row changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Owner {
	/// An organisation's, by slug: a person's own for a personal one.
	Organization(String),
	/// A project's, by its organisation's slug and its own.
	Project {
		/// The organisation's slug.
		organization: String,
		/// The project's slug.
		project: String,
	},
}

/// How a row is named on its page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
	/// As a form's field is, over it.
	Field,
	/// As a card's heading, at level 2.
	Heading,
	/// Not at all: the section it's in is named for it.
	None,
}

/// A logo or picture row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PictureRow {
	/// Whose it is.
	pub owner: Owner,
	/// "Logo" or "Profile picture": the row's label, and what its
	/// sentences call it.
	pub title: &'static str,
	/// Its shape, and how a picked file is fitted.
	pub subject: Subject,
	/// The name whose first letter shows without a picture.
	pub name: String,
	/// The picture's address, if there is one.
	pub picture: Option<String>,
	/// How it's named.
	pub label: Label,
}

impl PictureRow {
	/// The row for `organization`'s logo, or a person's own picture for a
	/// personal one.
	#[must_use]
	pub fn organization(organization: &OrganizationSummary) -> Self {
		let (title, subject) = organization_picture(organization);
		Self {
			owner: Owner::Organization(organization.slug.clone()),
			title,
			subject,
			name: organization.name.clone(),
			picture: organization.picture.clone(),
			label: Label::Field,
		}
	}

	/// What tells this row from another, for what it said.
	fn key(&self) -> String {
		match &self.owner {
			Owner::Organization(slug) => format!("organization:{slug}"),
			Owner::Project {
				organization,
				project,
			} => format!("project:{organization}/{project}"),
		}
	}
}

/// What an organisation's picture is called, and its shape: a personal
/// organisation's is its person's "Profile picture", a circle; any other's
/// is its "Logo".
#[must_use]
pub fn organization_picture(organization: &OrganizationSummary) -> (&'static str, Subject) {
	if organization.personal {
		("Profile picture", Subject::Person)
	} else {
		("Logo", Subject::Logo)
	}
}

/// The row.
pub fn view(console: &Console, row: &PictureRow) -> Element {
	let pictures = console.pictures;
	let key = row.key();
	let reading = pictures
		.reading
		.with(|reading| reading.as_ref() == Some(&key));
	let removing = match &row.owner {
		Owner::Organization(_) => pictures.remove_organization.is_pending(),
		Owner::Project { .. } => pictures.remove_project.is_pending(),
	};
	let saving = !removing
		&& match &row.owner {
			Owner::Organization(_) => pictures.set_organization.is_pending(),
			Owner::Project { .. } => pictures.set_project.is_pending(),
		};
	let said = pictures
		.said
		.get()
		.filter(|(on, _)| *on == key)
		.map(|(_, said)| said);
	let title = row.title;
	let lower = title.to_lowercase();
	let has = row.picture.is_some();
	let described = format!("{title} of {}", row.name);

	let upload = {
		let row = row.clone();
		let key = key.clone();
		plain_button(
			Kind::Secondary,
			if has { "Change" } else { "Upload a picture" },
			if reading {
				Some("Reading the picture…")
			} else if saving {
				Some("Saving…")
			} else {
				None
			},
			move || {
				if pictures.busy() {
					return;
				}

				let row = row.clone();
				let chosen = key.clone();
				let key = key.clone();
				crate::picture_file::choose(
					row.subject,
					move || {
						pictures.said.set(None);
						pictures.reading.set(Some(chosen.clone()));
					},
					move |picked| {
						pictures.reading.set(None);
						match picked {
							Picked::Png(png) => send(pictures, &row, &key, png),
							Picked::Problem(problem) => {
								pictures
									.said
									.set(Some((key.clone(), Said::Problem(problem))));
								pictures.upload_focus.request();
							}
						}
					},
				);
			},
		)
		.aria_description(described.clone())
		.focus_on(pictures.upload_focus)
	};

	let remove = has.then(|| {
		let row = row.clone();
		let key = key.clone();
		plain_button(
			Kind::Quiet,
			"Remove",
			removing.then_some("Removing…"),
			move || {
				if !pictures.busy() {
					remove(pictures, &row, &key);
				}
			},
		)
		.aria_description(described)
	});

	// What's on its way, then what came of it, in the one place.
	let status = if reading {
		format!("Reading the {lower}…")
	} else if saving {
		format!("Saving the {lower}…")
	} else if removing {
		format!("Removing the {lower}…")
	} else if let Some(Said::Done(done)) = &said {
		done.clone()
	} else {
		String::new()
	};

	View()
		.class("flex-col gap-3 w-full")
		.test_id("picture-row")
		.children(match row.label {
			Label::Field => Some(Text(title).class(style::FIELD_LABEL_ABOVE)),
			Label::Heading => Some(Heading(2, title).class(style::CARD_TITLE)),
			Label::None => None,
		})
		.child(
			View()
				.class("flex-row flex-wrap items-center gap-4")
				.child(avatar(row.subject, &row.name, row.picture.as_deref(), 64))
				.child(
					View()
						.class("flex-row flex-wrap items-center gap-3")
						.child(focus_ring(
							console.focus,
							&format!("picture-upload-{key}"),
							upload,
						))
						.children(remove.map(|remove| {
							focus_ring(console.focus, &format!("picture-remove-{key}"), remove)
						})),
				),
		)
		.child(
			Text(match row.subject {
				Subject::Logo => {
					"A PNG, JPEG, WebP or SVG file. It's shown whole, on a square 256 pixels \
					 across."
				}
				Subject::Person => {
					"A PNG, JPEG or WebP photo. Its middle square is shown, 256 pixels across."
				}
			})
			.class(style::MUTED),
		)
		.child(notice(status))
		.children(said.and_then(|said| match said {
			Said::Problem(words) => Some(problem(words)),
			Said::Done(_) => None,
		}))
}

/// What a refusal says, in the row's words.
fn refused(error: &FnError) -> String {
	let message = crate::console::rpc_message(error);

	match message.strip_prefix("invalid_picture: ") {
		Some(why) => {
			let mut why = why.to_owned();
			if let Some(first) = why.get_mut(..1) {
				first.make_ascii_uppercase();
			}

			format!("That picture wasn't saved: {why}.")
		}
		None => crate::console::rpc_problem(error),
	}
}

/// Sends `png` as `row`'s new picture.
fn send(pictures: crate::console::pictures::Pictures, row: &PictureRow, key: &str, png: String) {
	let title = row.title;
	let done = {
		let key = key.to_owned();
		move || {
			pictures
				.said
				.set(Some((key.clone(), Said::Done(format!("{title} saved.")))));
			pictures.upload_focus.request();
		}
	};
	let failed = {
		let key = key.to_owned();
		move |error: &FnError| {
			pictures
				.said
				.set(Some((key.clone(), Said::Problem(refused(error)))));
			pictures.upload_focus.request();
		}
	};

	match &row.owner {
		Owner::Organization(organization) => pictures.set_organization.mutate_with(
			SetOrganizationPicture {
				organization: organization.clone(),
				png,
			},
			MutateCallbacks::new()
				.on_success(move |_| done())
				.on_error(move |args| failed(&args.error)),
		),
		Owner::Project {
			organization,
			project,
		} => pictures.set_project.mutate_with(
			SetProjectPicture {
				organization: organization.clone(),
				project: project.clone(),
				png,
			},
			MutateCallbacks::new()
				.on_success(move |_| done())
				.on_error(move |args| failed(&args.error)),
		),
	}
}

/// Takes `row`'s picture away.
fn remove(pictures: crate::console::pictures::Pictures, row: &PictureRow, key: &str) {
	let title = row.title;
	pictures.said.set(None);
	let done = {
		let key = key.to_owned();
		move || {
			pictures
				.said
				.set(Some((key.clone(), Said::Done(format!("{title} removed.")))));
			pictures.upload_focus.request();
		}
	};
	let failed = {
		let key = key.to_owned();
		move |error: &FnError| {
			pictures.said.set(Some((
				key.clone(),
				Said::Problem(crate::console::rpc_problem(error)),
			)));
			pictures.upload_focus.request();
		}
	};

	match &row.owner {
		Owner::Organization(organization) => pictures.remove_organization.mutate_with(
			RemoveOrganizationPicture {
				organization: organization.clone(),
			},
			MutateCallbacks::new()
				.on_success(move |_| done())
				.on_error(move |args| failed(&args.error)),
		),
		Owner::Project {
			organization,
			project,
		} => pictures.remove_project.mutate_with(
			RemoveProjectPicture {
				organization: organization.clone(),
				project: project.clone(),
			},
			MutateCallbacks::new()
				.on_success(move |_| done())
				.on_error(move |args| failed(&args.error)),
		),
	}
}
