//! The organization page's General page: its name, short name and logo,
//! what sets it up (its verified domains, single sign-on, directory sync,
//! and its IT admin's setup link), leaving it, and deleting it.

use leptoskit_auth::ActiveOrganization;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Organization;
use leptoskit_auth::OrganizationInfo;
use leptoskit_auth::UpdateOrganization;
use leptoskit_auth::client::OrganizationChanges;
use leptoskit_auth::client::delete_organization;
use leptoskit_auth::client::leave_organization;
use leptoskit_auth::client::update_organization;
use leptoskit_db::Id;
use leptoskit_native::Capitalize;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::Keyboard;
use leptoskit_native::SubmitLabel;
use leptoskit_native::components::Button;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::use_mutation;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::With;
use leptoskit_reactive::WithUntracked;
use leptoskit_reactive::untrack;

use super::Then;
use super::logo;
use super::profile::AppLogo;
use crate::Element as Part;
use crate::Messages;
use crate::parts::FieldRefusal;
use crate::parts::field;
use crate::parts::form_problem;
use crate::parts::notice;
use crate::parts::on_enter;
use crate::parts::on_enter_in;
use crate::parts::pressed;
use crate::parts::problem;
use crate::parts::refuses;
use crate::parts::row;
use crate::parts::section;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// The permission that changes an organization's profile.
const UPDATE: &str = "organization:update";
/// The refusals of a name typed.
const NAME_REFUSALS: &[&str] = &["invalid_name"];
/// The refusals of a short name typed.
const SLUG_REFUSALS: &[&str] = &["slug_taken"];
/// The ids of what went wrong with the name and short name typed.
const NAME_PROBLEM_ID: &str = "organization-name-problem";
const SLUG_PROBLEM_ID: &str = "organization-slug-problem";

/// The General page's state.
#[derive(Clone, Copy)]
pub(super) struct GeneralState {
	proof: Proof,
	update: MutationHandle<OrganizationChanges, OrganizationInfo, ErrorResponse>,
	leave: MutationHandle<Id<Organization>, (), ErrorResponse>,
	delete: MutationHandle<Id<Organization>, (), ErrorResponse>,
	/// What's typed in each field, once it's been changed.
	name: RwSignal<Option<String>>,
	slug: RwSignal<Option<String>>,
	image: RwSignal<Option<String>>,
	saved: RwSignal<bool>,
	problem: RwSignal<Option<ErrorResponse>>,
	/// What's wrong with the short name typed, found before sending it.
	slug_unshaped: RwSignal<Option<String>>,
	/// Move focus back to a field whose value was refused.
	name_focus: FocusRequest,
	slug_focus: FocusRequest,
	/// Whether "Leave" asks to be sure.
	leaving: RwSignal<bool>,
	/// Focus on the button that leaves, as the question opens, and back on
	/// "Leave organization" as it closes.
	leave_focus: FocusRequest,
	leave_opener: FocusRequest,
	/// Focus on the name field, as the delete form opens, and back on
	/// "Delete organization" as it closes.
	delete_focus: FocusRequest,
	delete_opener: FocusRequest,
	/// Whether the form that deletes it is open, and what's typed there.
	deleting: RwSignal<bool>,
	typed: RwSignal<String>,
	/// Why leaving or deleting failed.
	refused: RwSignal<Option<ErrorResponse>>,
}

impl GeneralState {
	pub(super) fn new(proof: Proof) -> Self {
		Self {
			proof,
			update: use_mutation(update_organization()),
			leave: use_mutation(leave_organization()),
			delete: use_mutation(delete_organization()),
			name: RwSignal::new(None),
			slug: RwSignal::new(None),
			image: RwSignal::new(None),
			saved: RwSignal::new(false),
			problem: RwSignal::new(None),
			slug_unshaped: RwSignal::new(None),
			name_focus: FocusRequest::new(),
			slug_focus: FocusRequest::new(),
			leaving: RwSignal::new(false),
			leave_focus: FocusRequest::new(),
			leave_opener: FocusRequest::new(),
			delete_focus: FocusRequest::new(),
			delete_opener: FocusRequest::new(),
			deleting: RwSignal::new(false),
			typed: RwSignal::new(String::new()),
			refused: RwSignal::new(None),
		}
	}

	/// Forgets what was typed, for another organization.
	pub(super) fn reset(&self) {
		self.name.set(None);
		self.slug.set(None);
		self.image.set(None);
		self.saved.set(false);
		self.problem.set(None);
		self.slug_unshaped.set(None);
		self.leaving.set(false);
		self.deleting.set(false);

		self.typed.set(String::new());
		self.refused.set(None);
		self.update.reset();
	}

	/// The page's sections, with the `setup` ones after the profile; `left`
	/// runs once the person is out of it, and the app's own logo, if any,
	/// takes the place of the logo's address. An organization the app `kept`
	/// says why in place of offering to delete it, and one the person
	/// `stays` in says why in place of offering to leave it.
	pub(super) fn view(
		&self,
		organization: &ActiveOrganization,
		setup: impl IntoIterator<Item = Element>,
		left: Option<&Then>,
		app_logo: Option<&AppLogo>,
		kept: Option<&str>,
		stays: Option<&str>,
	) -> Vec<Element> {
		let messages = use_messages();
		let owner = organization.role == leptoskit_auth::OWNER_ROLE;

		[section(
			messages.organization_profile_title(),
			messages.organization_profile_description(),
			self.profile(organization, app_logo),
		)]
		.into_iter()
		.chain(setup)
		.chain([match stays {
			Some(why) => section(messages.leave_organization_title(), why.to_owned(), []),
			None => section(
				messages.leave_organization_title(),
				messages.leave_organization_description(&organization.name),
				[self.leaving(organization, left.cloned())],
			),
		}])
		.chain(owner.then(|| match kept {
			Some(why) => section(messages.delete_organization_title(), why.to_owned(), []),
			None => section(
				messages.delete_organization_title(),
				messages.delete_organization_description(),
				[self.deleting(organization, left)],
			),
		}))
		.collect()
	}

	/// The name, short name and logo: a form for those who may change
	/// them, and what they are for everyone else.
	fn profile(
		&self,
		organization: &ActiveOrganization,
		app_logo: Option<&AppLogo>,
	) -> Vec<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let image = organization.image_url.as_deref();

		if !organization.can(UPDATE) {
			return vec![
				View()
					.class(appearance.class(Part::MenuHeader))
					.child(
						app_logo
							.map_or_else(
								|| logo(image, &organization.name),
								|app_logo| (app_logo.mark)(organization),
							)
							.aria_hidden(true),
					)
					.child(row(
						organization.name.clone(),
						[],
						[organization.slug.clone()],
						[],
					)),
			];
		}

		let this = *self;
		let id = organization.id;
		let current = Current {
			name: organization.name.clone(),
			slug: organization.slug.clone(),
			image: organization.image_url.clone().unwrap_or_default(),
		};
		let saving = self.update.is_pending();
		// The app's words and rule for a short name, read while drawing,
		// where the screen's context is.
		let words = messages.clone();
		let save = move || this.save(id, &current, words.as_ref());
		// Enter in one field while another's refused moves focus there:
		// each says which it is ([`on_enter_in`]).
		let input = |label: String, value: String, signal: RwSignal<Option<String>>, refusal| {
			TextInput()
				.aria_label(label)
				.value(signal.get().unwrap_or(value))
				.on_change(move |text| signal.set(Some(text.to_owned())))
				.submit_label(SubmitLabel::Go)
				.on_key(on_enter_in(refusal, save.clone()))
				.class(appearance.class(Part::Input))
		};
		// What went wrong: a name or a short name refused is said under its
		// field, which is marked invalid; anything else, with the button.
		let refused = self.problem.get();

		let wrong_name = FieldRefusal::of(refused.as_ref(), NAME_REFUSALS, NAME_PROBLEM_ID);
		let wrong_slug = if let Some(words) = self.slug_unshaped.get() {
			FieldRefusal::saying(Some(words), SLUG_PROBLEM_ID)
		} else {
			FieldRefusal::of(refused.as_ref(), SLUG_REFUSALS, SLUG_PROBLEM_ID)
		};

		let no_refusal = FieldRefusal::saying(None, "");
		// The hint is the field's description, so it's heard on reaching
		// the field, not only when reading on. What went wrong goes right
		// under the field, above the hint: seen where the eye is, and read
		// in the order the field's description gives them.
		let hinted = |input: Element, hint: String, id: &'static str, wrong: &FieldRefusal| {
			View()
				.class(appearance.class(Part::Field))
				.child(wrong.mark(input, &[id]))
				.children(wrong.said())
				.child(Text(hint).id(id).class(appearance.class(Part::Hint)))
		};

		vec![
			View()
				.class(appearance.class(Part::Form))
				.child(
					field(
						messages.organization_name_label(),
						wrong_name.mark(
							input(
								messages.organization_name_label(),
								organization.name.clone(),
								self.name,
								NAME_PROBLEM_ID,
							)
							.aria_required(true)
							.autocomplete("organization")
							.focus_on(self.name_focus),
							&[],
						),
					)
					.children(wrong_name.said()),
				)
				.child(field(
					messages.organization_slug_label(),
					hinted(
						input(
							messages.organization_slug_label(),
							organization.slug.clone(),
							self.slug,
							SLUG_PROBLEM_ID,
						)
						.aria_required(true)
						.focus_on(self.slug_focus)
						.autocomplete("off")
						.capitalize(Capitalize::None)
						.autocorrect(false),
						messages.organization_slug_hint(),
						"organization-slug-hint",
						&wrong_slug,
					),
				))
				// The app's own way to change its logo, or its address.
				.children(match app_logo {
					Some(app_logo) => (app_logo.field)(organization),
					None => Some(field(
						messages.organization_logo_label(),
						hinted(
							input(
								messages.organization_logo_label(),
								organization.image_url.clone().unwrap_or_default(),
								self.image,
								"",
							)
							.keyboard(Keyboard::Url)
							.autocomplete("url"),
							messages.organization_logo_hint(),
							"organization-logo-hint",
							&no_refusal,
						),
					)),
				})
				.child(notice(
					self.saved.get().then(|| messages.organization_saved()),
				))
				.child(
					View().class(appearance.class(Part::RowActions)).child(
						Button(if saving {
							messages.working()
						} else {
							messages.save()
						})
						// Pressable while saving and with nothing changed, so
						// focus never lands on a control that then goes away;
						// `save` ignores a press it has nothing to do for.
						.aria_busy(saving)
						.on_press(pressed(save))
						.class(appearance.class(Part::PrimaryButton)),
					),
				)
				// After the button that it answers, so reading on from it
				// reaches the words.
				.children(form_problem(refused, &[NAME_REFUSALS, SLUG_REFUSALS])),
		]
	}

	/// What differs from `current`, if anything.
	fn changes(&self, current: &Current) -> Option<UpdateOrganization> {
		let edited = |signal: RwSignal<Option<String>>, was: &str| {
			signal
				.with(|typed| typed.as_deref().map(str::trim).map(str::to_owned))
				.filter(|typed| typed != was)
		};
		let changes = UpdateOrganization {
			name: edited(self.name, &current.name),
			slug: edited(self.slug, &current.slug),
			image_url: edited(self.image, &current.image),
		};

		(changes != UpdateOrganization::default()).then_some(changes)
	}

	/// Saves what changed.
	fn save(&self, organization: Id<Organization>, current: &Current, messages: &dyn Messages) {
		let Some(changes) = untrack(|| self.changes(current)) else {
			return;
		};

		if self.update.is_pending() {
			return;
		}

		let this = *self;
		self.saved.set(false);
		self.problem.set(None);
		// A short name that isn't one is said under its field before it's
		// sent; an empty one makes one from the name.
		let unshaped = changes
			.slug
			.as_deref()
			.filter(|slug| !slug.is_empty())
			.and_then(|slug| messages.organization_slug_problem(slug));
		let refuse = unshaped.is_some();
		self.slug_unshaped.set(unshaped);

		if refuse {
			self.slug_focus.request();

			return;
		}

		self.update.mutate_with(
			OrganizationChanges {
				organization,
				changes,
			},
			MutateCallbacks::new()
				.on_success(move |_| {
					this.name.set(None);
					this.slug.set(None);
					this.image.set(None);
					this.saved.set(true);
				})
				.on_error(move |args| {
					if refuses(Some(&args.error), NAME_REFUSALS) {
						this.name_focus.request();
					} else if refuses(Some(&args.error), SLUG_REFUSALS) {
						this.slug_focus.request();
					}

					this.problem.set(Some(args.error));
				}),
		);
	}

	/// "Leave organization", and then the button that does it.
	fn leaving(&self, organization: &ActiveOrganization, left: Option<Then>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let id = organization.id;
		let busy = self.leave.is_pending() || self.delete.is_pending();

		if !self.leaving.get() {
			// Pressable while busy, so focus stays on it; the press does
			// nothing then.
			return View().class(appearance.class(Part::RowActions)).child(
				Button(messages.leave_organization())
					.aria_busy(busy)
					.on_press(move || this.open(true))
					.focus_on(self.leave_opener)
					.class(appearance.class(Part::DangerButton)),
			);
		}

		let going = self.leave.is_pending();

		View()
			.class(appearance.class(Part::Form))
			.children(problem(self.refused.get()))
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(if going {
							messages.working()
						} else {
							messages.leave_organization_confirm(&organization.name)
						})
						.aria_busy(busy)
						.on_press(move || this.leave(id, left.clone()))
						.focus_on(self.leave_focus)
						.class(appearance.class(Part::DangerButton)),
					)
					.child(
						Button(messages.cancel())
							.aria_busy(going)
							.on_press(move || this.cancel())
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	/// "Delete organization", and then the form that does it once its name
	/// is typed.
	fn deleting(&self, organization: &ActiveOrganization, left: Option<&Then>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let id = organization.id;
		let busy = self.leave.is_pending() || self.delete.is_pending();

		if !self.deleting.get() {
			return View().class(appearance.class(Part::RowActions)).child(
				Button(messages.delete_organization())
					.aria_busy(busy)
					.on_press(move || this.open(false))
					.focus_on(self.delete_opener)
					.class(appearance.class(Part::DangerButton)),
			);
		}

		let typed = self.typed;
		let name = organization.name.clone();
		let prompt = messages.delete_organization_prompt(&name);
		let matches = typed.with(|typed| confirms(typed, &name));
		let deleting = self.delete.is_pending();
		let send = {
			let left = left.cloned();
			let name = name.clone();
			move || {
				if typed.with_untracked(|typed| confirms(typed, &name)) {
					this.delete(id, left.clone());
				}
			}
		};

		View()
			.class(appearance.class(Part::Form))
			.child(field(
				prompt.clone(),
				TextInput()
					.aria_label(prompt)
					.aria_required(true)
					.autocomplete("off")
					.placeholder(name)
					.value(typed.get())
					.on_change(move |text| typed.set(text.to_owned()))
					.submit_label(SubmitLabel::Go)
					.on_key(on_enter(send.clone()))
					.focus_on(self.delete_focus)
					.class(appearance.class(Part::Input)),
			))
			.children(problem(self.refused.get()))
			.child(
				View()
					.class(appearance.class(Part::RowActions))
					.child(
						Button(if deleting {
							messages.working()
						} else {
							messages.delete_organization_confirm()
						})
						.enabled(matches)
						.aria_busy(busy)
						.on_press(send)
						.class(appearance.class(Part::DangerButton)),
					)
					.child(
						Button(messages.cancel())
							.aria_busy(deleting)
							.on_press(move || this.cancel())
							.class(appearance.class(Part::LinkButton)),
					),
			)
	}

	/// Whether leaving or deleting is on its way.
	fn going(&self) -> bool {
		self.leave.is_pending() || self.delete.is_pending()
	}

	/// Opens the question that leaves (`leave`) or the form that deletes,
	/// with focus on what answers it.
	fn open(&self, leave: bool) {
		if untrack(|| self.going()) {
			return;
		}

		self.close();

		if leave {
			self.leaving.set(true);
			self.leave_focus.request();
		} else {
			self.deleting.set(true);
			self.delete_focus.request();
		}
	}

	/// Closes the open question or form, with focus back on its button.
	fn cancel(&self) {
		if untrack(|| self.going()) {
			return;
		}

		let leaving = self.leaving.get_untracked();
		self.close();

		if leaving {
			self.leave_opener.request();
		} else {
			self.delete_opener.request();
		}
	}

	/// Closes "Leave" and "Delete", keeping nothing typed.
	fn close(&self) {
		self.leaving.set(false);
		self.deleting.set(false);
		self.typed.set(String::new());
		self.refused.set(None);
	}

	/// Leaves the organization; `left` runs after.
	fn leave(&self, organization: Id<Organization>, left: Option<Then>) {
		if self.leave.is_pending() {
			return;
		}

		let this = *self;
		self.refused.set(None);
		self.leave.mutate_with(
			organization,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.close();
					if let Some(left) = left {
						left();
					}
				})
				.on_error(move |args| this.refused.set(Some(args.error))),
		);
	}

	/// Deletes the organization, once the person proves it's them if the
	/// server asks; `left` runs after.
	fn delete(&self, organization: Id<Organization>, left: Option<Then>) {
		if self.delete.is_pending() {
			return;
		}

		let this = *self;
		let again = left.clone();
		self.refused.set(None);
		self.delete.mutate_with(
			organization,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.close();
					if let Some(left) = left {
						left();
					}
				})
				.on_error(move |args| {
					if !this.proof.refused(&args.error, move || {
						this.delete(organization, again.clone());
					}) {
						this.refused.set(Some(args.error));
					}
				}),
		);
	}
}

/// An organization's profile as it is.
#[derive(Clone)]
struct Current {
	name: String,
	slug: String,
	/// Its logo's address, or empty.
	image: String,
}

/// Whether `typed` is the organization's name, without regard to case or
/// the spaces around it.
fn confirms(typed: &str, name: &str) -> bool {
	let typed = typed.trim();
	!typed.is_empty() && typed.to_lowercase() == name.trim().to_lowercase()
}
