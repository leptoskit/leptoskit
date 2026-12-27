//! "Wallets": the Solana wallets linked to the account, shown on the
//! person's profile or not, and signing in with them or not, when the
//! server takes wallets.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::UpdateWallet;
use leptoskit_auth::Wallet;
use leptoskit_auth::WalletInfo;
use leptoskit_auth::WalletLinked;
use leptoskit_auth::WalletSettings;
use leptoskit_auth::client::LinkWalletInput;
use leptoskit_auth::client::WalletApp;
use leptoskit_auth::client::link_wallet;
use leptoskit_auth::client::unlink_wallet;
use leptoskit_auth::client::update_wallet;
use leptoskit_auth::client::wallet_apps;
use leptoskit_auth::client::wallet_settings;
use leptoskit_auth::client::wallets;
use leptoskit_db::Id;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::components::Button;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::SuccessArgs;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::untrack;

use super::merge::short;
use crate::Element as Part;
use crate::parts::notice;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section_focusing;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// What linking or unlinking ended with.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Linked {
	/// It's linked now.
	New,
	/// It was already.
	Again,
	/// It's unlinked, by this name.
	Gone(String),
}

/// Which of a wallet's switches was pressed: showing it, or signing in
/// with it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Switch {
	Shown,
	SignsIn,
}

/// The wallets section's state.
#[derive(Clone, Copy)]
pub(crate) struct WalletsState {
	proof: Proof,
	settings: QueryHandle<WalletSettings, ErrorResponse>,
	list: QueryHandle<Vec<WalletInfo>, ErrorResponse>,
	apps: QueryHandle<Vec<WalletApp>, ErrorResponse>,
	link: MutationHandle<LinkWalletInput, WalletLinked, ErrorResponse>,
	update: MutationHandle<UpdateWallet, WalletInfo, ErrorResponse>,
	unlink: MutationHandle<Id<Wallet>, (), ErrorResponse>,
	linked: RwSignal<Option<Linked>>,
	problem: RwSignal<Option<ErrorResponse>>,
	/// The switch just pressed, which takes focus back as its row is drawn
	/// again with its new words.
	switched: RwSignal<Option<(Id<Wallet>, Switch)>>,
	switch_focus: FocusRequest,
	/// The section's title, which takes focus once a row goes.
	title_focus: FocusRequest,
}

impl WalletsState {
	pub(crate) fn new(
		proof: Proof,
		enabled: impl Fn() -> bool + Clone + Send + Sync + 'static,
	) -> Self {
		let settings = use_query_with(
			wallet_settings(),
			|| (),
			QueryObserverOptions::default().with_enabled(enabled.clone()),
		);
		// Only ask the device for its wallet apps when the server takes
		// wallets.
		let on = move || enabled() && settings.data().is_some_and(|settings| settings.enabled);

		Self {
			proof,
			settings,
			list: use_query_with(
				wallets(),
				|| (),
				QueryObserverOptions::default().with_enabled(on.clone()),
			),
			apps: use_query_with(
				wallet_apps(),
				|| (),
				QueryObserverOptions::default().with_enabled(on),
			),
			link: use_mutation(link_wallet()),
			update: use_mutation(update_wallet()),
			unlink: use_mutation(unlink_wallet()),
			linked: RwSignal::new(None),
			problem: RwSignal::new(None),
			switched: RwSignal::new(None),
			switch_focus: FocusRequest::new(),
			title_focus: FocusRequest::new(),
		}
	}

	/// The section, when the server takes wallets.
	pub(crate) fn view(&self) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let settings = self.settings.data().filter(|settings| settings.enabled)?;
		let this = *self;
		let busy = self.link.is_pending() || self.update.is_pending() || self.unlink.is_pending();
		// Always there and first, so it keeps its place however many
		// wallets there are, and its words are announced as they come.
		let mut body = vec![notice(self.linked.get().map(|linked| match linked {
			Linked::New => messages.wallet_linked(false),
			Linked::Again => messages.wallet_linked(true),
			Linked::Gone(name) => messages.wallet_unlinked(&name),
		}))];

		if let Some(linked) = self.list.data() {
			body.extend(
				linked
					.iter()
					.map(|wallet| self.row(wallet, settings.sign_in, busy)),
			);
		} else {
			let list = self.list;
			body.push(unloaded(self.list.error(), move || drop(list.refetch())));
		}

		body.extend(problem(self.problem.get()));

		match (self.apps.data(), self.apps.error()) {
			(Some(apps), _) if apps.is_empty() => {
				body.push(Text(messages.no_wallet_apps()).class(appearance.class(Part::Hint)));
			}

			(Some(apps), _) => {
				let linking = self.link.is_pending();
				body.push(View().class(appearance.class(Part::RowActions)).children(
					apps.iter().map(|app| {
						let name = app.name.clone();
						Button(if linking {
							messages.waiting_for_wallet()
						} else {
							messages.link_wallet(&app.name)
						})
						// Pressable while busy, so focus stays on it; the
						// press is ignored then.
						.aria_busy(busy)
						.on_press(move || this.link(name.clone()))
						.class(appearance.class(Part::SecondaryButton))
					}),
				));
			}

			(None, Some(_)) => {
				body.push(Text(messages.wallets_unsupported()).class(appearance.class(Part::Hint)));
			}
			(None, None) => {}
		}

		Some(section_focusing(
			messages.wallets_title(),
			messages.wallets_description(),
			body,
			self.title_focus,
		))
	}

	/// One wallet: its name or address, whether it's public and can sign
	/// in, and the changes.
	fn row(&self, wallet: &WalletInfo, may_sign_in: bool, busy: bool) -> Element {
		let appearance = use_appearance();
		let messages = use_messages();
		let this = *self;
		let id = wallet.id;
		let address = short(wallet.address.as_str());
		let name = wallet.label.clone().unwrap_or_else(|| address.clone());
		let shown = wallet.is_public;
		let signs_in = wallet.can_sign_in;

		// A named wallet shows its address under the name.
		let details = wallet.label.is_some().then_some(address);
		let mut badges = vec![messages.wallet_public(shown)];

		if signs_in {
			badges.push(messages.wallet_can_sign_in());
		}

		let switched = self.switched.get();
		// The switch just pressed takes focus back once it's drawn with its
		// new words, which are then read.
		let refocus = |button: Element, switch: Switch| {
			if switched == Some((id, switch)) {
				button.focus_on(self.switch_focus)
			} else {
				button
			}
		};
		let mut actions = vec![refocus(
			Button(if shown {
				messages.hide_wallet()
			} else {
				messages.show_wallet()
			})
			.aria_label(messages.show_wallet_label(&name, shown))
			.aria_busy(busy)
			.on_press(move || this.change(id, None, Some(!shown)))
			.class(appearance.class(Part::LinkButton)),
			Switch::Shown,
		)];

		if may_sign_in {
			actions.push(refocus(
				Button(messages.wallet_sign_in(signs_in))
					.aria_label(messages.wallet_sign_in_label(&name, signs_in))
					.aria_busy(busy)
					.on_press(move || this.change(id, Some(!signs_in), None))
					.class(appearance.class(Part::LinkButton)),
				Switch::SignsIn,
			));
		}

		let gone = name.clone();
		actions.push(
			Button(messages.unlink())
				.aria_label(messages.unlink_label(&name))
				.aria_busy(busy)
				.on_press(move || this.remove(id, gone.clone()))
				.class(appearance.class(Part::LinkButton)),
		);

		row(name, badges, details, actions)
	}

	/// Links a wallet with the app called `wallet`, which asks the person
	/// to sign a message for this site.
	fn is_busy(&self) -> bool {
		self.link.is_pending() || self.update.is_pending() || self.unlink.is_pending()
	}

	fn link(&self, wallet: String) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.linked.set(None);
		self.problem.set(None);
		self.link.mutate_with(
			LinkWalletInput {
				wallet: wallet.clone(),
				label: None,
			},
			MutateCallbacks::new()
				.on_success(
					move |args: SuccessArgs<WalletLinked, LinkWalletInput, ()>| {
						this.linked.set(match args.data {
							WalletLinked::Linked(_) => Some(Linked::New),
							WalletLinked::AlreadyLinked(_) => Some(Linked::Again),
							// The merge offer shows instead.
							WalletLinked::Merge => None,
						});
					},
				)
				.on_error(move |args| {
					let wallet = wallet.clone();
					this.failed(args.error, move || this.link(wallet.clone()));
				}),
		);
	}

	/// Shows or hides a wallet on the profile, or lets it sign in or not.
	fn change(&self, id: Id<Wallet>, can_sign_in: Option<bool>, is_public: Option<bool>) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.linked.set(None);
		self.problem.set(None);
		let switch = if is_public.is_some() {
			Switch::Shown
		} else {
			Switch::SignsIn
		};

		self.switched.set(Some((id, switch)));
		self.update.mutate_with(
			UpdateWallet {
				id,
				label: None,
				can_sign_in,
				is_public,
			},
			MutateCallbacks::new()
				.on_success(move |_| this.switch_focus.request())
				.on_error(move |args| {
					this.failed(args.error, move || this.change(id, can_sign_in, is_public));
				}),
		);
	}

	/// Unlinks a wallet. Its row goes, so focus moves to the section's
	/// title, and the notice says it's done.
	fn remove(&self, id: Id<Wallet>, name: String) {
		if untrack(|| self.is_busy()) {
			return;
		}

		let this = *self;
		self.linked.set(None);
		self.problem.set(None);
		let gone = name.clone();
		self.unlink.mutate_with(
			id,
			MutateCallbacks::new()
				.on_success(move |_| {
					this.linked.set(Some(Linked::Gone(gone.clone())));
					this.title_focus.request();
				})
				.on_error(move |args| {
					let name = name.clone();
					this.failed(args.error, move || this.remove(id, name.clone()));
				}),
		);
	}

	fn failed(&self, error: ErrorResponse, retry: impl Fn() + Send + Sync + 'static) {
		if error.error != "cancelled" && !self.proof.refused(&error, retry) {
			self.problem.set(Some(error));
		}
	}
}
