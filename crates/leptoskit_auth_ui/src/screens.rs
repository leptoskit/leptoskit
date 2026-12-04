//! The screens' state, made once and shared.
//!
//! A screen is built again whenever something it reads changes, so its
//! queries can't be made while it's built: they'd start over each time.
//! [`provide`] keeps the owner that holds the app's `QueryClient`, and each
//! screen makes its state under that owner the first time it's shown, then
//! keeps it.

use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::Owner;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::UpdateUntracked;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

use crate::Appearance;
use crate::account::AccountState;
use crate::provide_appearance;
use crate::sign_in::SignInState;

/// What the screens share.
#[derive(Clone)]
struct Screens {
	owner: Owner,
	account: RwSignal<Option<AccountState>>,
	sign_in: RwSignal<Option<SignInState>>,
}

/// Gets the screens ready, in the reactive owner that holds the app's
/// `QueryClient`, and makes `appearance` their look. Call it once when the
/// app starts:
///
/// ```ignore
/// leptoskit::query::QueryClient::new().provide();
/// leptoskit::auth_ui::provide(Appearance::default());
/// ```
///
/// # Panics
///
/// Outside a reactive owner.
pub fn provide(appearance: Appearance) {
	provide_appearance(appearance);
	let owner = Owner::current().expect("call leptoskit_auth_ui::provide inside a reactive owner");
	provide_context(Screens {
		owner,
		account: RwSignal::new(None),
		sign_in: RwSignal::new(None),
	});
}

fn screens() -> Screens {
	use_context::<Screens>().expect(
		"call leptoskit_auth_ui::provide() when the app starts, in the owner that holds the \
		 QueryClient",
	)
}

/// The account page's state, made the first time it's shown.
pub(crate) fn account() -> AccountState {
	let screens = screens();
	if let Some(state) = screens.account.get_untracked() {
		return state;
	}
	let state = screens.owner.with(AccountState::new);
	screens.account.update_untracked(|slot| *slot = Some(state));
	state
}

/// The sign-in screen's state, made the first time it's shown.
pub(crate) fn sign_in() -> SignInState {
	let screens = screens();
	if let Some(state) = screens.sign_in.get_untracked() {
		return state;
	}
	let state = screens.owner.with(SignInState::new);
	screens.sign_in.update_untracked(|slot| *slot = Some(state));
	state
}
