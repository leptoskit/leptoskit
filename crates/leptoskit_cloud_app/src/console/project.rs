//! The project settings page's state: who works on the project on screen,
//! and moving it to another organisation.

use leptoskit::prelude::*;
use leptoskit::query::MutationHandle;
use leptoskit::query::QueryClient;
use leptoskit::query::QueryFilter;
use leptoskit::query::QueryHandle;
use leptoskit::query::QueryObserverOptions;
use leptoskit::query::SuccessArgs;
use leptoskit::query::use_mutation;
use leptoskit::query::use_query_with;
use leptoskit::rpc::FnError;
use leptoskit::rpc::client::Args;
use leptoskit::rpc::client::mutation_scope;
use leptoskit::rpc::client::query_scope;
use leptoskit_cloud::access::ProjectRole;
use leptoskit_cloud::account::InviteMember;
use leptoskit_cloud::account::PendingInvitation;
use leptoskit_cloud::account::RevokeInvitation;
use leptoskit_cloud::project_access::OrganizationAccess;
use leptoskit_cloud::project_access::ProjectAccess;
use leptoskit_cloud::project_access::ProjectPeople;
use leptoskit_cloud::project_access::ProjectPerson;
use leptoskit_cloud::project_access::RemoveProjectAccess;
use leptoskit_cloud::project_access::SetProjectAccess;
use leptoskit_cloud::projects;
use leptoskit_cloud::projects::ProjectDetail;
use leptoskit_cloud::projects::Projects;
use leptoskit_cloud::projects::TransferProject;
use leptoskit_cloud::projects::TransferredProject;
use uuid::Uuid;

use crate::routes::Navigation;
use crate::routes::Route;

/// What a row of the project's people is in the middle of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PersonEdit {
	/// Nothing.
	#[default]
	Idle,
	/// Choosing another role for someone, by their account.
	Changing(Uuid, ProjectRole),
	/// Asking whether to take back someone's role, by their account.
	Removing(Uuid),
	/// Asking whether to revoke an invitation.
	Revoking(Uuid),
}

/// The control in a row that focus goes back to once the row is idle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PersonControl {
	/// Someone's "Change role", by their account.
	Change(Uuid),
	/// Someone's bin, by their account.
	Remove(Uuid),
	/// An invitation's bin.
	Revoke(Uuid),
}

/// A project that has just moved, for the page it lands on to say so.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moved {
	/// The organisation it was in, by name.
	pub from: String,
	/// The slug of the one it's in now.
	pub organization: String,
	/// Its slug there.
	pub project: String,
	/// How many API tokens bound to it were revoked.
	pub revoked_tokens: u64,
	/// How many roles given on it were taken back.
	pub removed_roles: u64,
}

/// The settings page's reads, forms and actions
/// (`/<org>/<project>/settings`).
#[derive(Clone, Copy)]
pub struct ProjectSettings {
	/// Unsaved collection choices on this project.
	pub collection: RwSignal<Option<CollectionDraft>>,
	/// The owner’s explicit decision.
	pub save_collection:
		MutationHandle<projects::SetProjectCollection, projects::CollectionSettings, FnError>,
	/// Who can see the project, and who's invited to it.
	pub people: QueryHandle<ProjectPeople, FnError>,
	/// The project what's typed here belongs to, by its organisation's slug
	/// and its own: on any other, the forms start empty.
	pub about: RwSignal<Option<(String, String)>>,
	/// The address to give a role to, as typed.
	pub email: RwSignal<String>,
	/// The role to give.
	pub role: RwSignal<ProjectRole>,
	/// What's wrong with the address: found before it's sent, or the
	/// server's.
	pub email_problem: RwSignal<Option<String>>,
	/// Giving someone in the organisation a role.
	pub give: MutationHandle<SetProjectAccess, ProjectPerson, FnError>,
	/// The address of someone who isn't in the organisation yet, while the
	/// form asks whether to invite them.
	pub stranger: RwSignal<Option<String>>,
	/// Inviting them with a role on this project.
	pub invite: MutationHandle<InviteMember, PendingInvitation, FnError>,
	/// The row in the middle of something.
	pub edit: RwSignal<PersonEdit>,
	/// The control focus goes back to.
	pub back: RwSignal<Option<PersonControl>>,
	/// Giving someone in the list another role.
	pub change: MutationHandle<SetProjectAccess, ProjectPerson, FnError>,
	/// Taking someone's role back.
	pub remove: MutationHandle<RemoveProjectAccess, (), FnError>,
	/// Revoking an invitation.
	pub revoke: MutationHandle<RevokeInvitation, (), FnError>,
	/// What was last done to the project's people.
	pub notice: RwSignal<Option<String>>,
	/// The address field.
	pub email_focus: FocusRequest,
	/// The form's role choice.
	pub role_focus: FocusRequest,
	/// "Give role", which a refusal of the whole form comes back to.
	pub give_focus: FocusRequest,
	/// The question about inviting someone, as it opens.
	pub invite_focus: FocusRequest,
	/// What a row shows, as it opens, and the control it goes back to.
	pub row_focus: FocusRequest,
	/// The card's heading, once a row that had focus has gone.
	pub heading_focus: FocusRequest,
	/// Moving the project.
	pub transfer: TransferForm,
}

/// Moving the project to another organisation.
#[derive(Clone, Copy)]
pub struct TransferForm {
	/// The organisation it goes to, by slug.
	pub to: RwSignal<Option<String>>,
	/// Its slug there, as typed, or `None` while it keeps its own.
	pub slug: RwSignal<Option<String>>,
	/// Its slug, typed back.
	pub confirm: RwSignal<String>,
	/// Whether Move was pressed with something missing, so the form says
	/// what.
	pub tried: RwSignal<bool>,
	/// Moving it.
	pub send: MutationHandle<TransferProject, TransferredProject, FnError>,
	/// The choice of organisation.
	pub to_focus: FocusRequest,
	/// The slug field.
	pub slug_focus: FocusRequest,
	/// The confirmation.
	pub confirm_focus: FocusRequest,
	/// Move, which a refusal comes back to.
	pub send_focus: FocusRequest,
	/// Brings Move back into view once a refusal over it has pushed it down.
	pub refused: Reveal,
	/// The project that has just moved.
	pub moved: RwSignal<Option<Moved>>,
}

impl ProjectSettings {
	/// The state, with the people asked for on the settings page only. Its
	/// key comes from the route alone ([`Console::new`]), so they're asked for
	/// beside the project rather than after it. Someone who isn't its admin
	/// is refused once, on a page nothing links them to.
	///
	/// [`Console::new`]: crate::console::Console::new
	pub(super) fn new(navigation: &Navigation) -> Self {
		let navigation = navigation.clone();

		Self {
			collection: RwSignal::new(None),
			save_collection: use_mutation(mutation_scope::<projects::SetProjectCollection>()),
			people: use_query_with(
				query_scope::<ProjectAccess>(),
				move || match navigation.current() {
					Route::OrgProjectSettings(route) => Some(Args::new(ProjectAccess {
						organization: route.org,
						project: route.project,
					})),
					_ => None,
				},
				QueryObserverOptions::default(),
			),
			about: RwSignal::new(None),
			email: RwSignal::new(String::new()),
			role: RwSignal::new(ProjectRole::Developer),
			email_problem: RwSignal::new(None),
			give: use_mutation(mutation_scope::<SetProjectAccess>()),
			stranger: RwSignal::new(None),
			invite: use_mutation(mutation_scope::<InviteMember>()),
			edit: RwSignal::new(PersonEdit::Idle),
			back: RwSignal::new(None),
			change: use_mutation(mutation_scope::<SetProjectAccess>()),
			remove: use_mutation(mutation_scope::<RemoveProjectAccess>()),
			revoke: use_mutation(mutation_scope::<RevokeInvitation>()),
			notice: RwSignal::new(None),
			email_focus: FocusRequest::new(),
			role_focus: FocusRequest::new(),
			give_focus: FocusRequest::new(),
			invite_focus: FocusRequest::new(),
			row_focus: FocusRequest::new(),
			heading_focus: FocusRequest::new(),
			transfer: TransferForm {
				to: RwSignal::new(None),
				slug: RwSignal::new(None),
				confirm: RwSignal::new(String::new()),
				tried: RwSignal::new(false),
				send: use_mutation(mutation_scope::<TransferProject>()),
				to_focus: FocusRequest::new(),
				slug_focus: FocusRequest::new(),
				confirm_focus: FocusRequest::new(),
				send_focus: FocusRequest::new(),
				refused: Reveal::new(),
				moved: RwSignal::new(None),
			},
		}
	}

	/// Notes the project on screen, and on another than the last one empties
	/// the forms: an address or a confirmation typed for one project is never
	/// sent about another.
	pub fn visit(&self, organization: &str, project: &str) {
		let here = self.about.with_untracked(|about| {
			about
				.as_ref()
				.is_some_and(|(org, slug)| org == organization && slug == project)
		});

		if here {
			return;
		}

		self.about
			.set(Some((organization.to_owned(), project.to_owned())));
		self.collection.set(None);
		self.save_collection.reset();
		self.email.set(String::new());
		self.role.set(ProjectRole::Developer);
		self.email_problem.set(None);
		self.give.reset();
		self.stranger.set(None);
		self.invite.reset();
		self.edit.set(PersonEdit::Idle);

		self.back.set(None);
		self.change.reset();
		self.remove.reset();
		self.revoke.reset();
		self.notice.set(None);
		self.transfer.to.set(None);
		self.transfer.slug.set(None);
		self.transfer.confirm.set(String::new());
		self.transfer.tried.set(false);
		self.transfer.send.reset();
	}
}

/// Shows a change to a project's people at once, from what the server
/// answered, then asks for the list again without waiting for it. When it
/// was the person's own role (`own`), what they may do changed too.
pub fn people_changed(
	client: &QueryClient,
	organization: &str,
	project: &str,
	own: bool,
	change: impl FnOnce(&mut ProjectPeople),
) {
	client.update_query_data(
		&query_scope::<ProjectAccess>(),
		Args::new(ProjectAccess {
			organization: organization.to_owned(),
			project: project.to_owned(),
		}),
		|people| {
			people.map(|mut people: ProjectPeople| {
				change(&mut people);
				people
			})
		},
	);
	drop(client.invalidate_scope(&query_scope::<ProjectAccess>()));
	drop(client.invalidate_scope(&query_scope::<OrganizationAccess>()));

	if own {
		drop(client.invalidate_scope(&query_scope::<projects::Project>()));
		drop(client.invalidate_scope(&query_scope::<Projects>()));
	}
}

/// Brings the console up to date with a project that has moved: what it
/// holds under the old address is dropped, so nothing asks for it there
/// again and is told it's gone, the project's page, which `go` opens, has it
/// at the new one already, and both organisations' lists are asked for
/// again.
pub fn project_moved(
	client: &QueryClient,
	organization: &str,
	project: &str,
	moved: &TransferredProject,
	go: impl FnOnce(),
) {
	let old = Args::new(projects::Project {
		organization: organization.to_owned(),
		slug: project.to_owned(),
	});

	if let Some(detail) = client.get_query_data(&query_scope::<projects::Project>(), &old) {
		client.set_query_data(
			&query_scope::<projects::Project>(),
			Args::new(projects::Project {
				organization: moved.organization.clone(),
				slug: moved.project.slug.clone(),
			}),
			ProjectDetail {
				project: moved.project.clone(),
				collection: projects::CollectionSettings {
					retention_days: detail.collection.retention_days,
					revision: detail.collection.revision + 1,
					..Default::default()
				},
				..detail
			},
		);
	}

	// The page goes to the new address before the old one is dropped, so
	// nothing on screen is left without what it shows.
	go();

	let was_here = {
		let (org, slug) = (organization.to_owned(), project.to_owned());
		move |its_org: &str, its_slug: &str| its_org == org && its_slug == slug
	};
	let forget = [
		QueryFilter::keys_where(&query_scope::<projects::Project>(), {
			let was_here = was_here.clone();
			move |args: &Args<projects::Project>| {
				was_here(&args.get().organization, &args.get().slug)
			}
		}),
		QueryFilter::keys_where(&query_scope::<projects::EnvironmentStatus>(), {
			let was_here = was_here.clone();
			move |args: &Args<projects::EnvironmentStatus>| {
				was_here(&args.get().organization, &args.get().project)
			}
		}),
		QueryFilter::keys_where(
			&query_scope::<ProjectAccess>(),
			move |args: &Args<ProjectAccess>| {
				was_here(&args.get().organization, &args.get().project)
			},
		),
	];

	for filter in forget {
		client.cancel_queries(filter.clone());
		client.remove_queries(filter);
	}

	drop(client.invalidate_scope(&query_scope::<Projects>()));
	drop(client.invalidate_scope(&query_scope::<OrganizationAccess>()));
}

/// Keeps invalid input local and pins edits to the version the owner saw.
#[derive(Clone, Debug)]
pub struct CollectionDraft {
	pub project_id: Uuid,
	pub revision: i64,
	pub analytics: bool,
	pub crashes: bool,
	pub days: String,
}

impl ProjectSettings {
	/// A slug can be reused by another project at exactly the same revision.
	pub(crate) fn collection_draft(
		&self,
		project_id: Uuid,
		saved: projects::CollectionSettings,
	) -> CollectionDraft {
		self.collection
			.get()
			.filter(|draft| draft.project_id == project_id && draft.revision == saved.revision)
			.unwrap_or_else(|| CollectionDraft {
				project_id,
				revision: saved.revision,
				analytics: saved.pending || saved.analytics,
				crashes: saved.pending || saved.crashes,
				days: saved.retention_days.to_string(),
			})
	}
}

/// A late response can replace only the exact project version that was edited.
pub fn collection_saved(
	args: SuccessArgs<projects::CollectionSettings, projects::SetProjectCollection, ()>,
) {
	let sent = args.variables;
	args.client.update_query_data(
		&query_scope::<projects::Project>(),
		Args::new(projects::Project {
			organization: sent.organization,
			slug: sent.project,
		}),
		|detail| {
			let mut detail = detail?;

			if detail.project.id != sent.project_id || detail.collection.revision != sent.revision {
				return None;
			}

			detail.collection = args.data;
			Some(detail)
		},
	);
}
