//! The user button: the signed-in person's picture, or their initials,
//! which opens a menu to manage their account or sign out.

#[cfg(test)]
mod tests;

use std::sync::Arc;

use leptoskit_auth::EmailInfo;
use leptoskit_auth::ErrorResponse;
use leptoskit_auth::PublicSession;
use leptoskit_auth::client::emails;
use leptoskit_auth::client::sign_out_mutation;
use leptoskit_auth::client::use_auth;
use leptoskit_native::Element;
use leptoskit_native::IntoView;
use leptoskit_native::Placement;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Image;
use leptoskit_native::components::Modal;
use leptoskit_native::components::Popover;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::ScrollView;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Effect;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;

use crate::Account;
use crate::Element as Part;
use crate::screens;
use crate::use_appearance;
use crate::use_messages;

/// The button's `id`, which the menu hangs from.
const BUTTON: &str = "lk-user-button";
/// The menu's `id`, which the button says it opens.
const MENU: &str = "lk-user-menu";

/// Runs when something is pressed.
type Press = Arc<dyn Fn() + Send + Sync>;

/// The user button, like Clerk's `<UserButton />`: the signed-in person's
/// picture, or their initials, which opens a menu with their name and
/// primary address, "Manage account", any entries the app adds, and "Sign
/// out". "Manage account" opens the [`Account`] page in a dialog, or runs
/// the app's own [`manage_account`](Self::manage_account), such as going to
/// a settings route.
///
/// It shows nothing while no one is signed in. Show one on a screen: the
/// menu hangs from the button by its `id`.
///
/// It reads the app's [`Appearance`](crate::Appearance) and
/// [`Messages`](crate::Messages), and needs [`provide`](crate::provide)
/// when the app starts.
///
/// ```ignore
/// use leptoskit::auth_ui::UserButton;
///
/// fn header(profile: &Profile) -> Element {
/// 	UserButton::new()
/// 		.name(profile.name.clone())
/// 		.picture(profile.picture.clone())
/// 		.item("Billing", move || navigate("/billing"))
/// 		.into_view()
/// }
/// ```
#[derive(Clone, Default)]
pub struct UserButton {
	name: Option<String>,
	picture: Option<String>,
	show_name: bool,
	account: Account,
	manage: Option<Press>,
	items: Vec<Item>,
	signed_out: Option<Press>,
}

/// An entry the app adds to the menu.
#[derive(Clone)]
enum Item {
	Action { label: String, press: Press },
	Link { label: String, href: String },
}

impl UserButton {
	/// The button, for whoever is signed in.
	#[must_use]
	pub fn new() -> Self {
		Self::default()
	}

	/// The person's name, shown at the top of the menu with their address
	/// under it, and made into the initials the button shows without a
	/// picture. Names live in the app's own tables, so the app gives it.
	/// Without one, the menu shows the address alone.
	#[must_use]
	pub fn name(mut self, name: impl Into<String>) -> Self {
		self.name = Some(name.into()).filter(|name| !name.trim().is_empty());
		self
	}

	/// The person's picture, by URL, shown in place of their initials.
	#[must_use]
	pub fn picture(mut self, url: impl Into<String>) -> Self {
		self.picture = Some(url.into()).filter(|url| !url.trim().is_empty());
		self
	}

	/// Whether the button shows the person's name, or their address without
	/// one, beside the picture. Off by default.
	#[must_use]
	pub const fn show_name(mut self, show: bool) -> Self {
		self.show_name = show;
		self
	}

	/// The account page "Manage account" opens in a dialog, with the app's
	/// own pages and profile details. [`Account::new`] by default.
	#[must_use]
	pub fn account(mut self, account: Account) -> Self {
		self.account = account;
		self
	}

	/// What "Manage account" does in place of opening the account page in a
	/// dialog, such as going to the app's settings route, where it shows
	/// [`Account`] itself. On a phone, a page of its own reads better than a
	/// dialog.
	#[must_use]
	pub fn manage_account(mut self, press: impl Fn() + Send + Sync + 'static) -> Self {
		self.manage = Some(Arc::new(press));
		self
	}

	/// Adds an entry to the menu, after "Manage account": `press` runs when
	/// it's chosen, once the menu closes. Use it for the app's own routes.
	#[must_use]
	pub fn item(
		mut self,
		label: impl Into<String>,
		press: impl Fn() + Send + Sync + 'static,
	) -> Self {
		self.items.push(Item::Action {
			label: label.into(),
			press: Arc::new(press),
		});
		self
	}

	/// Adds a link to the menu, after "Manage account", such as Help. It is
	/// a real link on the web; native apps open an absolute one in the
	/// browser with `leptoskit_native`'s `links` feature.
	#[must_use]
	pub fn link(mut self, label: impl Into<String>, href: impl Into<String>) -> Self {
		self.items.push(Item::Link {
			label: label.into(),
			href: href.into(),
		});
		self
	}

	/// Runs once "Sign out" has signed the person out, such as going to the
	/// home route. Everything that reads the session updates by itself.
	#[must_use]
	pub fn after_sign_out(mut self, press: impl Fn() + Send + Sync + 'static) -> Self {
		self.signed_out = Some(Arc::new(press));
		self
	}

	fn render(&self) -> Element {
		let state = screens::user_button();
		let root = View();

		if !matches!(state.session.data(), Some(Some(_))) {
			return root;
		}

		let email = state.primary_email();
		let who = self.name.clone().or_else(|| email.clone());

		root.child(self.button(state, who.clone()))
			.child(self.menu(state, who, email))
			.children(self.manage.is_none().then(|| self.dialog(state)))
	}

	/// The picture, and the name when it shows, that opens the menu.
	fn button(&self, state: UserButtonState, who: Option<String>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let open = state.open.get();
		let initials = initials(self.name.as_deref(), who.as_deref());
		let button = Pressable(messages.account_menu())
			.id(BUTTON)
			.aria_expanded(open)
			.aria_controls([MENU])
			.on_press(move || state.open.set(!state.open.get_untracked()))
			.class(appearance.class(Part::UserButton))
			.child(avatar(self.picture.as_deref(), initials));

		let button = match who.clone() {
			Some(who) => button.aria_description(who),
			None => button,
		};

		button.children(
			who.filter(|_| self.show_name)
				.map(|who| Text(who).aria_hidden(true)),
		)
	}

	/// The menu: who's signed in, "Manage account", the app's entries, and
	/// "Sign out".
	fn menu(&self, state: UserButtonState, who: Option<String>, email: Option<String>) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let open = state.open.get();
		let menu = Popover(BUTTON, open)
			.id(MENU)
			.placement(Placement::BelowEnd)
			.aria_label(messages.account_menu())
			.on_dismiss(move || state.open.set(false))
			.class(appearance.class(Part::Menu));

		if !open {
			return menu;
		}

		let initials = initials(self.name.as_deref(), who.as_deref());
		let details = self.name.as_ref().and(email);
		let header = View()
			.class(appearance.class(Part::MenuHeader))
			.child(avatar(self.picture.as_deref(), initials).aria_hidden(true))
			.child(
				View()
					.class(appearance.class(Part::RowText))
					.children(who.map(|who| Text(who).class(appearance.class(Part::MenuTitle))))
					.children(
						details.map(|email| Text(email).class(appearance.class(Part::MenuDetail))),
					),
			);
		let manage = self.manage.clone();
		let signing_out = state.sign_out.is_pending();
		let signed_out = self.signed_out.clone();

		menu.child(header)
			.child(menu_item(
				messages.manage_account(),
				false,
				true,
				move || {
					state.open.set(false);
					match &manage {
						Some(manage) => manage(),
						None => state.managing.set(true),
					}
				},
			))
			.children(self.items.iter().map(|item| {
				match item.clone() {
					Item::Action { label, press } => menu_item(label, false, true, move || {
						state.open.set(false);
						press();
					}),
					Item::Link { label, href } => Pressable(label.clone())
						.href(href)
						.on_press(move || state.open.set(false))
						.class(appearance.class(Part::MenuItem))
						.child(Text(label)),
				}
			}))
			.child(
				menu_item(
					if signing_out {
						messages.signing_out()
					} else {
						messages.sign_out()
					},
					true,
					!signing_out,
					move || state.sign_out(signed_out.clone()),
				)
				.aria_busy(signing_out),
			)
			.children(
				state.sign_out.error().map(|error| {
					Alert(messages.error(&error)).class(appearance.class(Part::Alert))
				}),
			)
	}

	/// The account page, in a dialog over the screen.
	fn dialog(&self, state: UserButtonState) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let managing = state.managing.get();
		let dialog = Modal(managing)
			.class(appearance.class(Part::Overlay))
			.aria_label(messages.account_title())
			.on_dismiss(move || state.managing.set(false));

		if !managing {
			return dialog;
		}

		dialog.child(
			View()
				.class(appearance.class(Part::Dialog))
				.child(
					Button(messages.close())
						.on_press(move || state.managing.set(false))
						.class(appearance.class(Part::DialogClose)),
				)
				.child(
					ScrollView()
						.class("w-full shrink")
						.child(self.account.render()),
				),
		)
	}
}

impl From<UserButton> for Element {
	fn from(button: UserButton) -> Self {
		button.render()
	}
}

impl IntoView for UserButton {
	fn into_view(self) -> Element {
		self.render()
	}
}

/// An entry in the menu.
fn menu_item(
	label: String,
	danger: bool,
	enabled: bool,
	press: impl Fn() + Send + Sync + 'static,
) -> Element {
	Button(label)
		.enabled(enabled)
		.on_press(press)
		.class(use_appearance().class(if danger {
			Part::MenuItemDanger
		} else {
			Part::MenuItem
		}))
}

/// The person's picture, or their initials.
fn avatar(picture: Option<&str>, initials: String) -> Element {
	let avatar = View().class(use_appearance().class(Part::Avatar));

	match picture {
		Some(picture) => avatar.child(Image(picture).class("h-full w-full")),
		None => avatar.child(Text(initials)),
	}
}

/// Up to two initials: the first and last words of the name, or the first
/// letter of the address.
pub(crate) fn initials(name: Option<&str>, who: Option<&str>) -> String {
	let first = |word: &str| word.chars().next().into_iter().flat_map(char::to_uppercase);

	match name.map(|name| name.split_whitespace().collect::<Vec<_>>()) {
		Some(words) if !words.is_empty() => {
			let mut initials: String = first(words[0]).collect();
			if words.len() > 1 {
				initials.extend(first(words[words.len() - 1]));
			}

			initials
		}

		_ => who.map(|who| first(who).collect()).unwrap_or_default(),
	}
}

/// The user button's state, made once under the app's root owner (see
/// [`screens`]) so its queries outlive any one render.
#[derive(Clone, Copy)]
pub(crate) struct UserButtonState {
	session: QueryHandle<Option<PublicSession>, ErrorResponse>,
	emails: QueryHandle<Vec<EmailInfo>, ErrorResponse>,
	sign_out: MutationHandle<(), (), ErrorResponse>,
	/// Whether the menu is open.
	open: RwSignal<bool>,
	/// Whether the account page is open in its dialog.
	managing: RwSignal<bool>,
}

impl UserButtonState {
	/// Made in the owner that holds the `QueryClient`. The addresses load
	/// only while someone is signed in.
	pub(crate) fn new() -> Self {
		let session = use_auth();
		let signed_in = move || matches!(session.data(), Some(Some(_)));
		let open = RwSignal::new(false);
		let managing = RwSignal::new(false);
		// Signed out some other way, such as deleting the account from the
		// dialog or signing out everywhere from another device: the menu and
		// the dialog close, so the next person doesn't find them open.
		Effect::new_isomorphic(move |_| {
			if matches!(session.data(), Some(None)) {
				open.set(false);
				managing.set(false);
			}
		});

		Self {
			session,
			emails: use_query_with(
				emails(),
				|| (),
				QueryObserverOptions::default().with_enabled(signed_in),
			),
			sign_out: use_mutation(sign_out_mutation()),
			open,
			managing,
		}
	}

	/// The address the account's mail goes to, once it's loaded.
	fn primary_email(&self) -> Option<String> {
		self.emails
			.data()?
			.into_iter()
			.find(|email| email.primary)
			.map(|email| email.email)
	}

	/// Signs out, then closes the menu and runs the app's `after`.
	fn sign_out(&self, after: Option<Press>) {
		if self.sign_out.is_pending() {
			return;
		}

		let this = *self;
		self.sign_out.mutate_with(
			(),
			MutateCallbacks::new().on_success(move |_| {
				this.open.set(false);
				this.managing.set(false);
				if let Some(after) = after {
					after();
				}
			}),
		);
	}
}
