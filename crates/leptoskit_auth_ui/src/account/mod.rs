//! The account page: everything a signed-in person manages about their
//! account, on a Profile page and a Security page, beside any pages the app
//! adds.

pub(crate) mod activity;
#[cfg(feature = "idp")]
mod apps;
mod connected;
mod delete;
#[cfg(feature = "idp")]
mod developers;
pub(crate) mod devices;
mod emails;
pub(crate) mod merge;
mod passkeys;
mod password;
#[cfg(test)]
mod tests;
mod two_step;
mod wallets;

use std::sync::Arc;

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::PublicSession;
use leptoskit_auth::client::mfa;
use leptoskit_auth::client::use_auth;
use leptoskit_native::Current;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::Role;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Status;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;

use self::activity::ActivityState;
#[cfg(feature = "idp")]
use self::apps::AppsState;
use self::connected::ConnectedState;
use self::delete::DeleteState;
#[cfg(feature = "idp")]
use self::developers::DevelopersState;
use self::devices::DevicesState;
use self::emails::EmailsState;
use self::merge::MergeState;
use self::passkeys::PasskeysState;
use self::password::PasswordState;
use self::two_step::TwoStepState;
use self::wallets::WalletsState;
use crate::Element as Part;
use crate::proof::Proof;
use crate::screens;
use crate::use_appearance;
use crate::use_messages;

/// The account page, like Clerk's `<UserProfile />`: a Profile page with
/// the person's email addresses, connected accounts and wallets, and
/// merging in another account of theirs, and a Security page with their
/// password, passkeys, authenticator app and backup codes, where they're
/// signed in, the apps they let use their account (with the `idp`
/// feature), what happened lately, and deleting the account. Changes that
/// need fresh proof ask for it ("Confirm it's you") and then go through.
///
/// It reads the app's [`Appearance`](crate::Appearance) and
/// [`Messages`](crate::Messages), and needs [`provide`](crate::provide)
/// when the app starts.
///
/// ```ignore
/// use leptoskit::auth_ui::Account;
///
/// fn settings() -> Element {
/// 	Account::new()
/// 		.page("Billing", billing)
/// 		.into_view()
/// }
/// ```
#[derive(Clone)]
pub struct Account {
	pages: Vec<AppPage>,
	details: Option<Render>,
	delete: bool,
	deleted: Option<Then>,
	/// Whether the Developers page lists the person's own apps.
	#[cfg(feature = "idp")]
	developers: bool,
}

/// Draws part of the page.
type Render = Arc<dyn Fn() -> Element + Send + Sync>;

/// What the app does after something happened.
pub(crate) type Then = Arc<dyn Fn() + Send + Sync>;

/// A page the app adds after Profile and Security.
#[derive(Clone)]
struct AppPage {
	label: String,
	render: Render,
}

impl Default for Account {
	fn default() -> Self {
		Self {
			pages: Vec::new(),
			details: None,
			delete: true,
			deleted: None,
			#[cfg(feature = "idp")]
			developers: false,
		}
	}
}

impl Account {
	/// The page with its Profile and Security pages.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// Adds a page of the app's own, such as "Billing", after Security.
	/// `render` draws it when it's chosen.
	#[must_use]
	pub fn page(
		mut self,
		label: impl Into<String>,
		render: impl Fn() -> Element + Send + Sync + 'static,
	) -> Self {
		self.pages.push(AppPage {
			label: label.into(),
			render: Arc::new(render),
		});
		self
	}

	/// Draws the app's own profile details, such as the person's name and
	/// picture, at the top of the Profile page. They live in the app's own
	/// tables, so the app reads and saves them.
	#[must_use]
	pub fn profile_details(mut self, render: impl Fn() -> Element + Send + Sync + 'static) -> Self {
		self.details = Some(Arc::new(render));
		self
	}

	/// Whether the Security page offers to delete the account. On by
	/// default; turn it off when the server's `[auth] account_deletion` is
	/// off.
	#[must_use]
	pub fn delete_account(mut self, on: bool) -> Self {
		self.delete = on;
		self
	}

	/// What happens once the person has deleted their account, such as
	/// going to a page that says goodbye or a fresh sign-in page. Without
	/// it, the session ends and the panel asks them to sign in, as the
	/// app's signed-out pages do.
	#[must_use]
	pub fn on_deleted(mut self, then: impl Fn() + Send + Sync + 'static) -> Self {
		self.deleted = Some(Arc::new(then));
		self
	}

	/// Adds a Developers page after Security, with the `idp` feature: the
	/// apps the person registered to sign people in with their account
	/// here, a new secret shown once, and a form that registers another.
	/// Turn it on when the server's `[auth.idp] developer_portal` is on.
	#[cfg(feature = "idp")]
	#[must_use]
	pub fn developer_apps(mut self) -> Self {
		self.developers = true;
		self
	}

	/// Whether there's a Developers page.
	#[cfg_attr(not(feature = "idp"), allow(clippy::unused_self))]
	fn developers(&self) -> bool {
		#[cfg(feature = "idp")]
		return self.developers;
		#[cfg(not(feature = "idp"))]
		false
	}

	pub(crate) fn render(&self) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let state = screens::account();
		let root = View().class(appearance.class(Part::Root));

		match state.session.data() {
			Some(Some(_)) => {}
			Some(None) => {
				return root
					.child(Status(messages.signed_out()).class(appearance.class(Part::Empty)));
			}
			None => {
				let session = state.session;
				return root.child(match state.session.error() {
					Some(error) => View()
						.class(appearance.class(Part::Form))
						.child(Alert(messages.error(&error)).class(appearance.class(Part::Alert)))
						.child(
							Button(messages.try_again())
								.on_press(move || drop(session.refetch()))
								.class(appearance.class(Part::SecondaryButton)),
						),
					None => Status(messages.loading()).class(appearance.class(Part::Loading)),
				});
			}
		}

		let developers = self.developers();
		let labels: Vec<String> = [messages.profile_page(), messages.security_page()]
			.into_iter()
			.chain(developers.then(|| messages.developers_page()))
			.chain(self.pages.iter().map(|page| page.label.clone()))
			.collect();
		let showing = state.showing.get().min(labels.len() - 1);
		let page = match showing {
			PROFILE => state.profile(self.details.as_ref()),
			SECURITY => state.security(self.delete, self.deleted.as_ref()),
			#[cfg(feature = "idp")]
			DEVELOPERS if developers => state.developers.view(),
			other => vec![(self.pages[other - 2 - usize::from(developers)].render)()],
		};

		root.child(
			View()
				.class(appearance.class(Part::Page))
				.child(state.sidebar(&labels, showing))
				.child(
					View()
						.class(appearance.class(Part::PageBody))
						// A region, not `main`: the app's own page holds the
						// panel, often in its `main` already, or in a dialog.
						.role(Role::Region)
						.aria_label(labels[showing].clone())
						.child(
							Heading(2, labels[showing].clone())
								.class(appearance.class(Part::Title)),
						)
						.children(page),
				),
		)
		.child(state.proof.view())
	}
}

impl From<Account> for Element {
	fn from(account: Account) -> Self {
		account.render()
	}
}

impl IntoView for Account {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// The Profile page's place in the navigation.
const PROFILE: usize = 0;
/// The Security page's place in the navigation.
const SECURITY: usize = 1;
/// The Developers page's place in the navigation, when there is one.
#[cfg(feature = "idp")]
const DEVELOPERS: usize = 2;

/// The account page's state, made once under the app's root owner (see
/// [`screens`]) so its queries outlive any one render.
#[derive(Clone, Copy)]
pub(crate) struct AccountState {
	session: QueryHandle<Option<PublicSession>, ErrorResponse>,
	proof: Proof,
	emails: EmailsState,
	merge: MergeState,
	pub(super) connected: ConnectedState,
	wallets: WalletsState,
	password: PasswordState,
	passkeys: PasskeysState,
	two_step: TwoStepState,
	devices: DevicesState,
	#[cfg(feature = "idp")]
	apps: AppsState,
	#[cfg(feature = "idp")]
	developers: DevelopersState,
	activity: ActivityState,
	delete: DeleteState,
	showing: RwSignal<usize>,
}

impl AccountState {
	/// Made in the owner that holds the `QueryClient`. Each page's queries
	/// run only while someone is signed in and the page is shown.
	pub(crate) fn new() -> Self {
		let session = use_auth();
		let showing = RwSignal::new(PROFILE);
		let signed_in = move || matches!(session.data(), Some(Some(_)));
		let on = move |page: usize| move || signed_in() && showing.get() == page;
		let mfa = use_query_with(
			mfa(),
			|| (),
			QueryObserverOptions::default().with_enabled(signed_in),
		);
		let proof = Proof::new(mfa);
		// Backup codes a new second factor brought, shown once.
		let codes = RwSignal::new(None);
		let emails = EmailsState::new(proof, on(PROFILE));

		Self {
			session,
			proof,
			emails,
			merge: MergeState::new(proof, on(PROFILE)),
			connected: ConnectedState::new(proof, &emails, on(PROFILE)),
			wallets: WalletsState::new(proof, on(PROFILE)),
			password: PasswordState::new(proof, mfa, on(SECURITY)),
			passkeys: PasskeysState::new(proof, codes, on(SECURITY)),
			two_step: TwoStepState::new(proof, mfa, codes),
			devices: DevicesState::new(proof, on(SECURITY)),
			#[cfg(feature = "idp")]
			apps: AppsState::new(on(SECURITY)),
			#[cfg(feature = "idp")]
			developers: DevelopersState::new(on(DEVELOPERS)),
			activity: ActivityState::new(on(SECURITY)),
			delete: DeleteState::new(proof),
			showing,
		}
	}

	/// The title and the navigation between pages.
	fn sidebar(&self, labels: &[String], showing: usize) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let title = messages.account_title();
		let navigation = View()
			.class(appearance.class(Part::Navigation))
			.role(Role::Navigation)
			.aria_label(title.clone())
			.children(labels.iter().enumerate().map(|(index, label)| {
				let pages = self.showing;
				let current = index == showing;

				Button(label.clone())
					.aria_current(if current {
						Current::Page
					} else {
						Current::False
					})
					.on_press(move || pages.set(index))
					.class(appearance.class(if current {
						Part::NavigationItemActive
					} else {
						Part::NavigationItem
					}))
			}));

		View()
			.class(appearance.class(Part::Sidebar))
			.child(
				View()
					.class(appearance.class(Part::SidebarHeader))
					.child(Heading(1, title).class(appearance.class(Part::Title)))
					.child(
						Text(messages.account_subtitle()).class(appearance.class(Part::Subtitle)),
					),
			)
			.child(navigation)
	}

	/// Profile's sections, in order.
	fn profile(&self, details: Option<&Render>) -> Vec<Element> {
		self.merge
			.view()
			.into_iter()
			.chain(details.map(|details| details()))
			.chain([self.emails.view()])
			.chain(self.connected.view())
			.chain(self.wallets.view())
			.collect()
	}

	/// Security's sections, in order.
	fn security(&self, delete: bool, deleted: Option<&Then>) -> Vec<Element> {
		// The apps that use the account, where other apps may.
		#[cfg(feature = "idp")]
		let apps = Some(self.apps.view());
		#[cfg(not(feature = "idp"))]
		let apps = None;

		self.password
			.view()
			.into_iter()
			.chain([
				self.passkeys.view(),
				self.two_step.view(),
				self.devices.view(),
			])
			.chain(apps)
			.chain([self.activity.view()])
			.chain(delete.then(|| self.delete.view(deleted.cloned())))
			.collect()
	}
}
