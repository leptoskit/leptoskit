//! `/account`: how you sign in and where you're signed in
//! (`docs/agents/cloud-design.md` §14.5). The top bar's switch sets how the
//! console looks.

use leptoskit::auth::Device;
use leptoskit::auth::IdentityInfo;
use leptoskit::auth::PasskeyInfo;
use leptoskit::auth::ProviderInfo;
use leptoskit::auth::RenamePasskey;
use leptoskit::auth::StartProvider;
use leptoskit::native::Role;
use leptoskit::prelude::*;
use leptoskit::query::MutateCallbacks;

use super::username::Username;
use crate::components::ICON_BIN;
use crate::components::ICON_PENCIL;
use crate::components::IconTone;
use crate::components::Kind;
use crate::components::RowQuestion;
use crate::components::Tone;
use crate::components::field;
use crate::components::field_with_buttons;
use crate::components::focus_ring;
use crate::components::icon_button;
use crate::components::notice;
use crate::components::plain_button;
use crate::components::problem;
use crate::components::status_word;
use crate::console::Console;
use crate::console::Load;
use crate::console::PasskeyControl;
use crate::console::PasskeyEdit;
use crate::console::auth_problem;
use crate::routes::Navigation;
use crate::style;

/// A date as the console writes it: `18 Nov 2026`, in UTC, so the server's
/// page and the browser's agree.
#[must_use]
pub fn date(at: &leptoskit::db::Timestamp) -> String {
	at.format("%-d %b %Y").to_string()
}

/// Everything the account page shows.
#[derive(Clone, Debug, PartialEq)]
pub struct AccountPage {
	/// The address the account signs in with.
	pub email: Option<String>,
	/// The username, and its field.
	pub username: Option<Username>,
	/// The providers the server set up.
	pub providers: Vec<ProviderInfo>,
	/// The providers connected to the account.
	pub identities: Load<Vec<IdentityInfo>>,
	/// Its passkeys.
	pub passkeys: Load<Vec<PasskeyInfo>>,
	/// Where it's signed in.
	pub devices: Load<Vec<Device>>,
	/// Whether this browser can add a passkey.
	pub can_add_passkey: bool,
	/// The last action's error.
	pub problem: Option<String>,
	/// Whether signing out is running.
	pub signing_out: bool,
}

impl AccountPage {
	/// The page the console's state calls for.
	#[must_use]
	pub fn read(console: &Console) -> Self {
		let account = console.account;
		let email = match console.me() {
			Load::Ready(me) => me.email,
			_ => None,
		};

		Self {
			email,
			username: Username::read(console),
			providers: console.providers.data().unwrap_or_default(),
			identities: Load::of(&account.identities, auth_problem),
			passkeys: Load::of(&account.passkeys, auth_problem),
			devices: Load::of(&account.devices, auth_problem),
			can_add_passkey: console.mounted.get() && cfg!(target_arch = "wasm32"),
			// A typed passkey name is checked before anything is sent, so its
			// problem is the newest.
			problem: account.passkey_problem.get().or_else(|| {
				account
					.add_passkey
					.error()
					.or_else(|| account.rename_passkey.error())
					.or_else(|| account.remove_passkey.error())
					.or_else(|| account.revoke_device.error())
					.or_else(|| account.link_provider.error())
					.or_else(|| account.sign_out.error())
					.map(|error| auth_problem(&error))
			}),
			signing_out: account.sign_out.is_pending(),
		}
	}
}

/// `/account`.
pub fn page(navigation: &Navigation) -> Element {
	let console = Console::get();
	view(&console, navigation, &AccountPage::read(&console))
}

/// The page.
pub fn view(console: &Console, navigation: &Navigation, page: &AccountPage) -> Element {
	let console = *console;
	let account = console.account;
	let sign_out = {
		let navigation = navigation.clone();
		move || {
			let navigation = navigation.clone();
			account.sign_out.mutate_with(
				(),
				MutateCallbacks::new().on_success(move |_| leave(&navigation)),
			);
		}
	};

	View()
		.class("flex-col gap-6 w-full max-w-[720px]")
		.test_id("account")
		.child(Heading(1, "Account").class(style::PAGE_TITLE))
		.children(page.problem.as_ref().map(|text| problem(text.clone())))
		.child(card(
			"You",
			[Text(
				page.email
					.clone()
					.unwrap_or_else(|| "No email address on this account.".to_owned()),
			)
			.class(style::BODY)]
			.into_iter()
			.chain(
				page.username
					.as_ref()
					.map(|username| super::username::view(&console, username)),
			),
		))
		.child(card("Sign-in methods", sign_in_methods(&console, page)))
		.child(card("Signed in on", devices(&console, &page.devices)))
		.child(focus_ring(
			console.focus,
			"account-sign-out",
			plain_button(
				Kind::Danger,
				"Sign out",
				page.signing_out.then_some("Signing out…"),
				sign_out,
			),
		))
}

/// After signing out: a fresh page in the browser, so nothing one account
/// loaded is still in memory for the next, or the sign-in sheet elsewhere.
pub(crate) fn leave(navigation: &Navigation) {
	#[cfg(all(target_arch = "wasm32", feature = "hydrate"))]
	{
		let _ = navigation;

		if let Some(window) = web_sys::window() {
			let _ = window.location().assign("/sign-in");
		}
	}

	#[cfg(not(all(target_arch = "wasm32", feature = "hydrate")))]
	if let Some(route) = crate::console::route_of("/sign-in") {
		navigation.navigate(route);
	}
}

fn card(title: &str, body: impl IntoIterator<Item = Element>) -> Element {
	View()
		.class(style::CARD)
		.role(Role::Region)
		.accessibility_label(title)
		.child(Heading(2, title).class(style::CARD_TITLE))
		.children(body)
}

fn sign_in_methods(console: &Console, page: &AccountPage) -> Vec<Element> {
	let console = *console;
	let account = console.account;
	let mut rows = vec![method_row(
		"Email codes",
		page.email.clone(),
		Some(status_word(Tone::Good, "On")),
	)];

	match &page.identities {
		Load::Loading => rows.push(super::loading("Loading sign-in methods", &["h-11 w-full"])),
		Load::Failed(error) => {
			let identities = account.identities;
			rows.push(super::load_failed(
				"your sign-in methods",
				error,
				move || {
					drop(identities.refetch());
				},
			));
		}
		Load::Ready(identities) => {
			for provider in &page.providers {
				let linked = identities
					.iter()
					.find(|identity| identity.provider == provider.id);
				let action = if linked.is_some() {
					status_word(Tone::Good, "Linked")
				} else {
					let id = provider.id.clone();
					focus_ring(
						console.focus,
						&format!("account-link-{}", provider.id),
						plain_button(
							Kind::Secondary,
							format!("Link {}", provider.name),
							account.link_provider.is_pending().then_some("Opening…"),
							move || {
								account.link_provider.mutate(StartProvider {
									provider: id.clone(),
									redirect_to: Some("/account".to_owned()),
									prompt: None,
								});
							},
						),
					)
				};
				let detail = linked
					.and_then(|identity| identity.email.clone().or_else(|| identity.name.clone()));
				rows.push(method_row(&provider.name, detail, Some(action)));
			}
		}
	}

	rows.push(View().class(style::RULE_ACROSS).aria_hidden(true));
	rows.push(Heading(3, "Passkeys").class(style::LABEL));
	rows.extend(passkeys(&console, page));
	rows
}

/// The most characters a passkey's name may have: the server's limit
/// (`leptoskit_auth`'s `RenamePasskey`).
pub const PASSKEY_NAME_LENGTH: usize = 100;

/// A typed passkey name as the server keeps it, trimmed, or what's wrong
/// with it, by the server's rules: 1 to [`PASSKEY_NAME_LENGTH`] characters.
///
/// # Errors
///
/// The sentence the page shows for an empty or overlong name.
pub fn passkey_name(typed: &str) -> Result<String, String> {
	let name = typed.trim();

	if name.is_empty() {
		return Err("Give the passkey a name.".to_owned());
	}

	if name.chars().count() > PASSKEY_NAME_LENGTH {
		return Err(format!(
			"A passkey's name can be at most {PASSKEY_NAME_LENGTH} characters."
		));
	}

	Ok(name.to_owned())
}

/// The name a new passkey starts with: the one the server would give it,
/// after the browser it's added in, such as "Passkey on Firefox on macOS".
fn default_passkey_name(devices: &Load<Vec<Device>>) -> String {
	match devices {
		Load::Ready(devices) => {
			devices.iter().find(|device| device.current).map_or_else(
				|| "Passkey".to_owned(),
				|device| format!("Passkey on {}", device.session.device),
			)
		}
		_ => "Passkey".to_owned(),
	}
}

/// Moves the passkey list to `edit`, clearing what was wrong with the last
/// one, and moves keyboard focus into what it shows, or back to `back` when
/// it closes.
fn edit_passkeys(console: &Console, edit: PasskeyEdit, back: Option<PasskeyControl>) {
	let account = console.account;
	account.passkey_problem.set(None);

	if back.is_some() {
		account.passkey_return.set(back);
	}

	account.passkey_edit.set(edit);
	account.passkey_focus.request();
}

/// Whether focus goes back to `control` once the list is idle.
fn returns_to(
	console: &Console,
	edit: &PasskeyEdit,
	control: PasskeyControl,
) -> Option<FocusRequest> {
	let account = console.account;
	(*edit == PasskeyEdit::Idle && account.passkey_return.get() == Some(control))
		.then_some(account.passkey_focus)
}

/// The passkeys part of the sign-in methods: the list, each passkey's rename
/// and remove buttons (or its rename field, or the question before removing
/// it), and adding one, which asks for its name first.
fn passkeys(console: &Console, page: &AccountPage) -> Vec<Element> {
	let account = console.account;
	let edit = account.passkey_edit.get();
	let mut rows = Vec::new();

	match &page.passkeys {
		Load::Loading => rows.push(super::loading("Loading passkeys", &["h-11 w-full"])),
		Load::Failed(error) => {
			let passkeys = account.passkeys;
			rows.push(super::load_failed("your passkeys", error, move || {
				drop(passkeys.refetch());
			}));
		}
		Load::Ready(passkeys) if passkeys.is_empty() => {
			rows.push(
				Text(
					"No passkeys yet. A passkey signs you in with your fingerprint, face or \
					 screen lock.",
				)
				.class(style::SECONDARY),
			);
		}
		Load::Ready(passkeys) => {
			let opened = *console;
			rows.push(
				View()
					.class("flex-col gap-2")
					.role(Role::List)
					.accessibility_label("Passkeys")
					// Escape in the question before removing a passkey keeps
					// it. The list hears the key, since it stays the same
					// element while the row changes (`RowQuestion`), and
					// reads what's open when the key comes.
					.on_key(move |key| {
						if key.is("Escape", false, false, false) && keep_passkey(&opened) {
							return EventOutcome::Handled;
						}

						EventOutcome::Unhandled
					})
					.children(
						passkeys
							.iter()
							.map(|passkey| passkey_row(console, passkey, &edit)),
					),
			);
		}
	}

	if page.can_add_passkey {
		rows.push(if let PasskeyEdit::Naming(name) = &edit {
			naming(console, name)
		} else {
			let opened = *console;
			let name = default_passkey_name(&page.devices);
			let mut button = plain_button(Kind::Secondary, "Add a passkey", None, move || {
				account.add_passkey.reset();
				edit_passkeys(&opened, PasskeyEdit::Naming(name.clone()), None);
			});

			if let Some(request) = returns_to(console, &edit, PasskeyControl::Add) {
				button = button.focus_on(request);
			}

			focus_ring(console.focus, "account-add-passkey", button)
		});
	}

	rows
}

/// One passkey: its name and dates with rename and remove buttons, or its
/// rename field, or the question before removing it.
fn passkey_row(console: &Console, passkey: &PasskeyInfo, edit: &PasskeyEdit) -> Element {
	let row = View()
		.class("flex-row flex-wrap items-center gap-3 min-h-11")
		.role(Role::ListItem);

	match edit {
		PasskeyEdit::Renaming { id, name } if *id == passkey.id => {
			row.child(renaming(console, passkey, name))
		}
		PasskeyEdit::Removing(id) if *id == passkey.id => row.child(removing(console, passkey)),
		_ => row.children(passkey_summary(console, passkey, edit)),
	}
}

/// A passkey at rest: its name, when it was added and last used, and its
/// rename and remove buttons.
fn passkey_summary(console: &Console, passkey: &PasskeyInfo, edit: &PasskeyEdit) -> Vec<Element> {
	let account = console.account;
	let id = passkey.id;
	let used = passkey.last_used_at.as_ref().map_or_else(
		|| "never used".to_owned(),
		|at| format!("last used {}", date(at)),
	);
	let rename = {
		let opened = *console;
		let name = passkey.name.clone();
		move || {
			account.rename_passkey.reset();
			edit_passkeys(
				&opened,
				PasskeyEdit::Renaming {
					id,
					name: name.clone(),
				},
				None,
			);
		}
	};
	let remove = {
		let opened = *console;
		move || {
			account.remove_passkey.reset();
			edit_passkeys(&opened, PasskeyEdit::Removing(id), None);
		}
	};

	vec![
		View()
			.class("flex-1 flex-col")
			.child(Text(passkey.name.clone()).class(style::BODY))
			.child(
				Text(format!("Added {}, {used}", date(&passkey.created_at))).class(style::MUTED),
			),
		View()
			.class("flex-row items-center gap-1")
			.child(icon_button(
				console.focus,
				&format!("account-passkey-rename-{id}"),
				&format!("Rename {}", passkey.name),
				ICON_PENCIL,
				IconTone::Ink,
				returns_to(console, edit, PasskeyControl::Rename(id)),
				rename,
			))
			.child(icon_button(
				console.focus,
				&format!("account-passkey-remove-{id}"),
				&format!("Remove {}", passkey.name),
				ICON_BIN,
				IconTone::Danger,
				returns_to(console, edit, PasskeyControl::Remove(id)),
				remove,
			)),
	]
}

/// A passkey's name field: `Enter` does `save`, `Escape` does `cancel`.
fn name_field(
	console: &Console,
	id: &str,
	label: &str,
	typed: &str,
	enabled: bool,
	save: impl Fn() + Send + Sync + 'static,
	cancel: impl Fn() + Send + Sync + 'static,
) -> Element {
	let account = console.account;
	let typing = console.typing;
	let mut input = TextInput()
		.value(typed.to_owned())
		.max_length(PASSKEY_NAME_LENGTH)
		.autocomplete("off")
		.enabled(enabled)
		.focus_on(account.passkey_focus)
		.on_change(move |text: &str| {
			account.passkey_problem.set(None);
			account.passkey_edit.update(|edit| {
				match edit {
					PasskeyEdit::Naming(name) | PasskeyEdit::Renaming { name, .. } => {
						text.clone_into(name);
					}
					PasskeyEdit::Idle | PasskeyEdit::Removing(_) => {}
				}
			});
		})
		.on_key(move |key| {
			if key.is("Enter", false, false, false) {
				save();
				return EventOutcome::Handled;
			}

			if key.is("Escape", false, false, false) {
				cancel();
				return EventOutcome::Handled;
			}

			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Focus, move |_| {
			typing.set(true);
			EventOutcome::Unhandled
		})
		.on(NativeEventSlot::Blur, move |_| {
			typing.set(false);
			EventOutcome::Unhandled
		});

	if account.passkey_problem.get().is_some() {
		input = input.aria_invalid(true);
	}

	field(id, label, input, None)
}

/// Naming a new passkey: the name, and the button that asks the browser for
/// it. While the browser asks, the page says what it's waiting for.
fn naming(console: &Console, typed: &str) -> Element {
	let account = console.account;
	let adding = account.add_passkey.is_pending();
	let create = {
		let console = *console;
		move || {
			let PasskeyEdit::Naming(typed) = account.passkey_edit.get_untracked() else {
				return;
			};

			match passkey_name(&typed) {
				Err(problem) => {
					account.add_passkey.reset();
					account.passkey_problem.set(Some(problem));
				}
				Ok(name) => {
					account.passkey_problem.set(None);
					account.add_passkey.mutate_with(
						Some(name),
						MutateCallbacks::new().on_success(move |_| {
							edit_passkeys(&console, PasskeyEdit::Idle, Some(PasskeyControl::Add));
						}),
					);
				}
			}
		}
	};
	let cancel = {
		let console = *console;
		move || {
			if !account.add_passkey.is_pending() {
				account.add_passkey.reset();
				edit_passkeys(&console, PasskeyEdit::Idle, Some(PasskeyControl::Add));
			}
		}
	};
	let field = name_field(
		console,
		"account-new-passkey-name",
		"Name for the new passkey",
		typed,
		!adding,
		create,
		cancel,
	);
	let mut buttons = vec![focus_ring(
		console.focus,
		"account-create-passkey",
		plain_button(
			Kind::Primary,
			"Create passkey",
			adding.then_some("Waiting for your browser…"),
			create,
		),
	)];

	if !adding {
		buttons.push(focus_ring(
			console.focus,
			"account-cancel-passkey",
			plain_button(Kind::Quiet, "Cancel", None, cancel),
		));
	}

	View()
		.class("flex-col gap-3 w-full")
		.test_id("account-new-passkey")
		.child(field_with_buttons(field, buttons))
		.children(adding.then(|| {
			notice(
				"Your browser is asking for the passkey. Confirm with your fingerprint, face, \
				 screen lock or security key, and it's saved here.",
			)
		}))
}

/// Renaming `passkey`: its name field with Save and Cancel under it.
fn renaming(console: &Console, passkey: &PasskeyInfo, typed: &str) -> Element {
	let account = console.account;
	let id = passkey.id;
	let saving = account.rename_passkey.is_pending();
	let current = passkey.name.clone();
	let save = {
		let console = *console;
		move || {
			let PasskeyEdit::Renaming { name: typed, .. } = account.passkey_edit.get_untracked()
			else {
				return;
			};

			match passkey_name(&typed) {
				Err(problem) => {
					account.rename_passkey.reset();
					account.passkey_problem.set(Some(problem));
				}
				Ok(name) if name == current => {
					edit_passkeys(
						&console,
						PasskeyEdit::Idle,
						Some(PasskeyControl::Rename(id)),
					);
				}
				Ok(name) => {
					account.passkey_problem.set(None);
					account.rename_passkey.mutate_with(
						RenamePasskey { id, name },
						MutateCallbacks::new().on_success(move |_| {
							edit_passkeys(
								&console,
								PasskeyEdit::Idle,
								Some(PasskeyControl::Rename(id)),
							);
						}),
					);
				}
			}
		}
	};
	let cancel = {
		let console = *console;
		move || {
			account.rename_passkey.reset();
			edit_passkeys(
				&console,
				PasskeyEdit::Idle,
				Some(PasskeyControl::Rename(id)),
			);
		}
	};
	let field = name_field(
		console,
		&format!("account-passkey-name-{id}"),
		&format!("New name for {}", passkey.name),
		typed,
		!saving,
		save.clone(),
		cancel,
	);

	field_with_buttons(
		field,
		[
			focus_ring(
				console.focus,
				&format!("account-passkey-save-{id}"),
				plain_button(Kind::Secondary, "Save", saving.then_some("Saving…"), save),
			),
			focus_ring(
				console.focus,
				&format!("account-passkey-cancel-rename-{id}"),
				plain_button(Kind::Quiet, "Cancel", None, cancel),
			),
		],
	)
}

/// Closes the question before removing a passkey, as its Cancel does, and
/// says whether one was open.
fn keep_passkey(console: &Console) -> bool {
	let account = console.account;
	let PasskeyEdit::Removing(id) = account.passkey_edit.get_untracked() else {
		return false;
	};

	account.remove_passkey.reset();
	edit_passkeys(console, PasskeyEdit::Idle, Some(PasskeyControl::Remove(id)));
	true
}

/// The question before removing `passkey`: removing a way to sign in can't
/// be undone, and an icon is easy to press by mistake. Escape (heard by the
/// list) or Cancel keeps it, and focus goes back to its bin.
fn removing(console: &Console, passkey: &PasskeyInfo) -> Element {
	let account = console.account;
	let id = passkey.id;
	let confirm = {
		let console = *console;
		move || {
			account.remove_passkey.mutate_with(
				id,
				MutateCallbacks::new().on_success(move |_| {
					edit_passkeys(&console, PasskeyEdit::Idle, Some(PasskeyControl::Add));
				}),
			);
		}
	};
	let cancel = {
		let console = *console;
		move || {
			keep_passkey(&console);
		}
	};

	RowQuestion {
		id: &format!("account-passkey-question-{id}"),
		asked: format!("Remove {}?", passkey.name),
		consequence: "It won't sign you in any more.",
		answer: "Remove",
		busy_answer: "Removing…",
		busy: account.remove_passkey.is_pending(),
		cancel_focus: account.passkey_focus,
	}
	.build(console.focus, confirm, cancel)
}

fn method_row(name: &str, detail: Option<String>, action: Option<Element>) -> Element {
	View()
		.class("flex-row flex-wrap items-center gap-3 min-h-11")
		.child(
			View()
				.class("flex-1 flex-col")
				.child(Text(name).class(style::BODY))
				.children(detail.map(|detail| Text(detail).class(style::MUTED))),
		)
		.children(action)
}

fn devices(console: &Console, devices: &Load<Vec<Device>>) -> Vec<Element> {
	let console = *console;
	let account = console.account;

	match devices {
		Load::Loading => {
			vec![super::loading(
				"Loading where you're signed in",
				&["h-11 w-full", "h-11 w-full"],
			)]
		}
		Load::Failed(error) => {
			let devices = account.devices;
			vec![super::load_failed(
				"where you're signed in",
				error,
				move || {
					drop(devices.refetch());
				},
			)]
		}
		Load::Ready(devices) => {
			vec![
				View()
					.class("flex-col gap-2")
					.role(Role::List)
					.accessibility_label("Where you're signed in")
					.children(devices.iter().map(|device| {
						let session = device.session.id;
						let action = if device.current {
							status_word(Tone::Info, "This device")
						} else {
							focus_ring(
								console.focus,
								&format!("account-device-{session}"),
								plain_button(
									Kind::DangerQuiet,
									format!("Sign out {}", device.session.device),
									None,
									move || account.revoke_device.mutate(session),
								),
							)
						};

						View()
							.class("flex-row flex-wrap items-center gap-3 min-h-11")
							.role(Role::ListItem)
							.child(
								View()
									.class("flex-1 flex-col")
									.child(Text(device.session.device.clone()).class(style::BODY))
									.child(
										Text(format!(
											"Used {}",
											date(&device.session.last_seen_at)
										))
										.class(style::MUTED),
									),
							)
							.child(action)
					})),
			]
		}
	}
}
