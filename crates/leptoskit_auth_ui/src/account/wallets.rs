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
use leptoskit_native::components::Button;
use leptoskit_native::components::Status;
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

use super::merge::short;
use crate::Element as Part;
use crate::parts::problem;
use crate::parts::row;
use crate::parts::section;
use crate::parts::unloaded;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// What linking ended with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Linked {
	/// It's linked now.
	New,
	/// It was already.
	Again,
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
		}
	}

	/// The section, when the server takes wallets.
	pub(crate) fn view(&self) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();
		let settings = self.settings.data().filter(|settings| settings.enabled)?;
		let this = *self;
		let busy = self.link.is_pending() || self.update.is_pending() || self.unlink.is_pending();
		let mut body = Vec::new();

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

		body.extend(self.linked.get().map(|linked| {
			Status(messages.wallet_linked(linked == Linked::Again))
				.class(appearance.class(Part::Notice))
		}));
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
						.enabled(!busy)
						.aria_busy(linking)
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

		Some(section(
			messages.wallets_title(),
			messages.wallets_description(),
			body,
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

		let mut actions = vec![
			Button(if shown {
				messages.hide_wallet()
			} else {
				messages.show_wallet()
			})
			.aria_label(messages.show_wallet_label(&name, shown))
			.enabled(!busy)
			.on_press(move || this.change(id, None, Some(!shown)))
			.class(appearance.class(Part::LinkButton)),
		];

		if may_sign_in {
			actions.push(
				Button(messages.wallet_sign_in(signs_in))
					.aria_label(messages.wallet_sign_in_label(&name, signs_in))
					.enabled(!busy)
					.on_press(move || this.change(id, Some(!signs_in), None))
					.class(appearance.class(Part::LinkButton)),
			);
		}

		actions.push(
			Button(messages.unlink())
				.aria_label(messages.unlink_label(&name))
				.enabled(!busy)
				.on_press(move || this.remove(id))
				.class(appearance.class(Part::LinkButton)),
		);

		row(name, badges, details, actions)
	}

	/// Links a wallet with the app called `wallet`, which asks the person
	/// to sign a message for this site.
	fn link(&self, wallet: String) {
		if self.link.is_pending() {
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
		let this = *self;
		self.linked.set(None);
		self.problem.set(None);
		self.update.mutate_with(
			UpdateWallet {
				id,
				label: None,
				can_sign_in,
				is_public,
			},
			MutateCallbacks::new().on_error(move |args| {
				this.failed(args.error, move || this.change(id, can_sign_in, is_public));
			}),
		);
	}

	fn remove(&self, id: Id<Wallet>) {
		let this = *self;
		self.linked.set(None);
		self.problem.set(None);
		self.unlink.mutate_with(
			id,
			MutateCallbacks::new()
				.on_error(move |args| this.failed(args.error, move || this.remove(id))),
		);
	}

	fn failed(&self, error: ErrorResponse, retry: impl Fn() + Send + Sync + 'static) {
		if error.error != "cancelled" && !self.proof.refused(&error, retry) {
			self.problem.set(Some(error));
		}
	}
}
