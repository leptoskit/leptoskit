//! Merging another account in: when connecting a provider or a wallet, or
//! adding an address, found another account of the person's, what merging
//! would move, and doing it.

use leptoskit_auth::ErrorResponse;
use leptoskit_auth::Factor;
use leptoskit_auth::MergeMode;
use leptoskit_auth::MergeOffer;
use leptoskit_auth::client::MergeInput;
use leptoskit_auth::client::cancel_merge;
use leptoskit_auth::client::merge_accounts;
use leptoskit_auth::client::merge_offer;
use leptoskit_native::Element;
use leptoskit_native::FocusRequest;
use leptoskit_native::Keyboard;
use leptoskit_native::components::Alert;
use leptoskit_native::components::Button;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::View;
use leptoskit_query::ErrorArgs;
use leptoskit_query::MutateCallbacks;
use leptoskit_query::MutationHandle;
use leptoskit_query::QueryHandle;
use leptoskit_query::QueryObserverOptions;
use leptoskit_query::use_mutation;
use leptoskit_query::use_query_with;
use leptoskit_reactive::Get;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set;
use leptoskit_reactive::untrack;

use crate::Element as Part;
use crate::Messages;
use crate::parts::field;
use crate::parts::notice;
use crate::parts::pick_one;
use crate::parts::problem;
use crate::parts::section;
use crate::proof::Proof;
use crate::use_appearance;
use crate::use_messages;

/// What went wrong with merging.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Problem {
	/// The other account has two-step verification, and neither a code
	/// nor its passkey came.
	NeedsFactor,
	/// The server refused.
	Refused(ErrorResponse),
}

/// The merge offer's state.
#[derive(Clone, Copy)]
pub(crate) struct MergeState {
	proof: Proof,
	offer: QueryHandle<Option<MergeOffer>, ErrorResponse>,
	merge: MutationHandle<MergeInput, (), ErrorResponse>,
	cancel: MutationHandle<(), (), ErrorResponse>,
	mode: RwSignal<Option<MergeMode>>,
	code: RwSignal<String>,
	/// Whether the accounts merged (`true`) or the offer was turned down,
	/// once one of them happened.
	merged: RwSignal<Option<bool>>,
	problem: RwSignal<Option<Problem>>,
	/// The notice, which takes focus as the offer goes, so what happened
	/// is read where the offer was.
	done_focus: FocusRequest,
	/// The checked way to merge, which takes focus as the arrow keys check
	/// another.
	mode_focus: FocusRequest,
}

impl MergeState {
	pub(crate) fn new(proof: Proof, enabled: impl Fn() -> bool + Send + Sync + 'static) -> Self {
		Self {
			proof,
			offer: use_query_with(
				merge_offer(),
				|| (),
				QueryObserverOptions::default().with_enabled(enabled),
			),
			merge: use_mutation(merge_accounts()),
			cancel: use_mutation(cancel_merge()),
			mode: RwSignal::new(None),
			code: RwSignal::new(String::new()),
			merged: RwSignal::new(None),
			problem: RwSignal::new(None),
			done_focus: FocusRequest::new(),
			mode_focus: FocusRequest::new(),
		}
	}

	/// The offer, while there is one, or that the accounts merged.
	pub(crate) fn view(&self) -> Option<Element> {
		let appearance = use_appearance();
		let messages = use_messages();

		let Some(offer) = self.offer.data().flatten() else {
			// Always there while there's no offer, so what happened is
			// announced; it takes focus as the offer goes.
			return Some(
				notice(self.merged.get().map(|merged| {
					if merged {
						messages.merged()
					} else {
						messages.merge_declined()
					}
				}))
				.tab_index(-1)
				.focus_on(self.done_focus),
			);
		};

		let this = *self;
		let merging = self.merge.is_pending();
		let needs_code = offer
			.second_factor
			.iter()
			.any(|factor| matches!(factor, Factor::Totp | Factor::RecoveryCode));
		let needs_passkey = offer.second_factor.contains(&Factor::Passkey);
		let mode = self.mode(&offer);
		let mut moves = offer.emails.clone();
		moves.extend(offer.identities.iter().cloned());
		moves.extend(offer.wallets.iter().map(|wallet| short(wallet.as_str())));
		if offer.passkeys > 0 {
			moves.push(messages.merge_passkeys(offer.passkeys));
		}

		let mut body = Vec::new();

		if offer.modes.len() > 1 {
			let modes = offer.modes.clone();
			let checked = modes.iter().position(|&choice| choice == mode).unwrap_or(0);
			let pick = self.mode;
			body.push(pick_one(
				messages.merge_choice(),
				appearance.class(Part::Form),
				modes.len(),
				checked,
				self.mode_focus,
				move |index| pick.set(modes.get(index).copied()),
				|index, chosen| {
					let choice = offer.modes[index];
					let label = match choice {
						MergeMode::BringData => messages.merge_bring_data(),
						MergeMode::MoveLogin => messages.merge_move_login(),
					};
					let detail = detail(messages.as_ref(), &offer, choice);
					let pick = self.mode;

					Pressable(label.clone())
						.aria_description(detail.clone())
						.on_press(move || pick.set(Some(choice)))
						.class(appearance.class(if chosen {
							Part::ChoiceSelected
						} else {
							Part::Choice
						}))
						.child(Text(label).class(appearance.class(Part::RowTitle)))
						.child(Text(detail).class(appearance.class(Part::RowDetail)))
				},
			));
		} else {
			body.push(
				Text(detail(messages.as_ref(), &offer, mode)).class(appearance.class(Part::Hint)),
			);
		}

		if needs_code {
			let code = self.code;
			let label = messages.merge_code_label();
			body.push(field(
				label.clone(),
				TextInput()
					.aria_label(label)
					.keyboard(Keyboard::Text)
					.autocomplete("one-time-code")
					.value(code.get_untracked())
					.on_change(move |text| code.set(text.to_owned()))
					.class(appearance.class(Part::CodeInput)),
			));
		}

		body.extend(match self.problem.get() {
			Some(Problem::NeedsFactor) => {
				Some(Alert(messages.merge_needs_factor()).class(appearance.class(Part::Alert)))
			}
			Some(Problem::Refused(error)) => problem(Some(error)),
			None => None,
		});

		body.push(
			View()
				.class(appearance.class(Part::RowActions))
				.child(
					Button(if merging {
						messages.working()
					} else {
						messages.merge_accounts()
					})
					// Pressable while it runs, so focus stays on it; a
					// second press does nothing.
					.aria_busy(merging)
					.on_press(move || this.merge(false))
					.class(appearance.class(Part::DangerButton)),
				)
				.children(needs_passkey.then(|| {
					Button(messages.merge_use_passkey())
						.aria_busy(merging)
						.on_press(move || this.merge(true))
						.class(appearance.class(Part::SecondaryButton))
				}))
				.child(
					Button(messages.cancel())
						.aria_busy(merging)
						.on_press(move || this.drop_offer())
						.class(appearance.class(Part::LinkButton)),
				),
		);

		Some(section(
			messages.merge_title(offer.provider == "solana"),
			messages.merge_description(&messages.date(offer.created_at), &moves),
			body,
		))
	}

	/// The mode the person chose, or the offer's first, which brings the
	/// data along when the app allows it.
	fn mode(&self, offer: &MergeOffer) -> MergeMode {
		self.mode
			.get()
			.filter(|mode| offer.modes.contains(mode))
			.or_else(|| offer.modes.first().copied())
			.unwrap_or(MergeMode::MoveLogin)
	}

	/// Merges the other account in, with its code or passkey when it has
	/// two-step verification.
	fn merge(&self, passkey: bool) {
		if untrack(|| self.merge.is_pending() || self.cancel.is_pending()) {
			return;
		}
		let Some(offer) = self.offer.data().flatten() else {
			return;
		};
		let this = *self;
		let code = self.code.get_untracked().trim().to_owned();
		let mode = self.mode(&offer);
		let other_has_factor = !offer.second_factor.is_empty();
		self.problem.set(None);
		self.merge.mutate_with(
			MergeInput {
				mode: Some(mode),
				confirm: true,
				code: (!code.is_empty()).then_some(code),
				passkey,
			},
			MutateCallbacks::new()
				.on_success(move |_| {
					this.code.set(String::new());
					this.merged.set(Some(true));
					this.done_focus.request();
				})
				.on_error(move |args: ErrorArgs<ErrorResponse, MergeInput, ()>| {
					let missing = args.error.error == "step_up_required"
						&& other_has_factor
						&& !passkey && args.variables.code.is_none();

					if missing {
						this.problem.set(Some(Problem::NeedsFactor));
					} else if args.error.error != "cancelled"
						&& !this.proof.refused(&args.error, move || this.merge(passkey))
					{
						this.problem.set(Some(Problem::Refused(args.error)));
					}
				}),
		);
	}

	/// Turns the offer down; the notice says so, and takes focus.
	fn drop_offer(&self) {
		if untrack(|| self.merge.is_pending() || self.cancel.is_pending()) {
			return;
		}
		let this = *self;
		self.code.set(String::new());
		self.problem.set(None);
		self.cancel.mutate_with(
			(),
			MutateCallbacks::new().on_success(move |_| {
				this.merged.set(Some(false));
				this.done_focus.request();
			}),
		);
	}
}

/// What a mode does with the other account's data.
fn detail(messages: &dyn Messages, offer: &MergeOffer, mode: MergeMode) -> String {
	match mode {
		MergeMode::MoveLogin => messages.merge_drops_data(),
		MergeMode::BringData if offer.data.is_empty() => messages.merge_no_data(),
		MergeMode::BringData => offer
			.data
			.iter()
			.map(|data| messages.merge_data(data))
			.collect::<Vec<_>>()
			.join(" "),
	}
}

/// A long address as its first and last four characters, such as
/// "7xKX…gAsU".
pub(crate) fn short(address: &str) -> String {
	let characters: Vec<char> = address.chars().collect();

	if characters.len() <= 10 {
		return address.to_owned();
	}

	let start: String = characters[..4].iter().collect();
	let end: String = characters[characters.len() - 4..].iter().collect();
	format!("{start}…{end}")
}
