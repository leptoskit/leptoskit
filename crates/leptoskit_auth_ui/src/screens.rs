//! The screens' state, made once and shared.
//!
//! A screen is built again whenever something it reads changes, so its
//! queries can't be made while it's built: they'd start over each time.
//! [`provide`] keeps the owner that holds the app's `QueryClient`, and each
//! screen makes its state under that owner the first time it's shown, then
//! keeps it.

use leptoskit_native::remember::apart;
use leptoskit_reactive::GetUntracked;
use leptoskit_reactive::Owner;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::UpdateUntracked;
use leptoskit_reactive::provide_context;
use leptoskit_reactive::use_context;

use crate::Appearance;
use crate::account::AccountState;
#[cfg(feature = "idp")]
use crate::idp::ConsentState;
#[cfg(feature = "idp")]
use crate::idp::DeviceState;
use crate::operator::OrganizationState;
use crate::operator::OrganizationsState;
use crate::operator::UserState;
use crate::operator::UsersState;
use crate::organizations::JoinState;
use crate::organizations::ProfileState;
use crate::organizations::SetupState;
use crate::organizations::SwitcherState;
use crate::provide_appearance;
use crate::sign_in::SignInState;
use crate::user_button::UserButtonState;

/// What the screens share.
#[derive(Clone)]
struct Screens {
	owner: Owner,
	account: RwSignal<Option<AccountState>>,
	sign_in: RwSignal<Option<SignInState>>,
	user_button: RwSignal<Option<UserButtonState>>,
	organization_switcher: RwSignal<Option<SwitcherState>>,
	organization_profile: RwSignal<Option<ProfileState>>,
	join_organization: RwSignal<Option<JoinState>>,
	organization_setup: RwSignal<Option<SetupState>>,
	operator_users: RwSignal<Option<UsersState>>,
	operator_user: RwSignal<Option<UserState>>,
	operator_organizations: RwSignal<Option<OrganizationsState>>,
	operator_organization: RwSignal<Option<OrganizationState>>,
	#[cfg(feature = "idp")]
	consent: RwSignal<Option<ConsentState>>,
	#[cfg(feature = "idp")]
	device: RwSignal<Option<DeviceState>>,
}

impl Screens {
	/// A screen's state, which lives as long as the app does. The screen is
	/// being built, and lets go of what its next build doesn't ask for again:
	/// the state is made apart from it, so it keeps what it remembers.
	fn make<T>(&self, state: impl FnOnce() -> T) -> T {
		self.owner.with(|| apart(state))
	}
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
		user_button: RwSignal::new(None),
		organization_switcher: RwSignal::new(None),
		organization_profile: RwSignal::new(None),
		join_organization: RwSignal::new(None),
		organization_setup: RwSignal::new(None),
		operator_users: RwSignal::new(None),
		operator_user: RwSignal::new(None),
		operator_organizations: RwSignal::new(None),
		operator_organization: RwSignal::new(None),
		#[cfg(feature = "idp")]
		consent: RwSignal::new(None),
		#[cfg(feature = "idp")]
		device: RwSignal::new(None),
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

	let state = screens.make(AccountState::new);
	screens.account.update_untracked(|slot| *slot = Some(state));
	state
}

/// The sign-in screen's state, made the first time it's shown.
pub(crate) fn sign_in() -> SignInState {
	let screens = screens();

	if let Some(state) = screens.sign_in.get_untracked() {
		return state;
	}

	let state = screens.make(SignInState::new);
	screens.sign_in.update_untracked(|slot| *slot = Some(state));
	state
}

/// The user button's state, made the first time it's shown.
pub(crate) fn user_button() -> UserButtonState {
	let screens = screens();

	if let Some(state) = screens.user_button.get_untracked() {
		return state;
	}

	let state = screens.make(UserButtonState::new);
	screens
		.user_button
		.update_untracked(|slot| *slot = Some(state));
	state
}

/// The organization switcher's state, made the first time it's shown.
pub(crate) fn organization_switcher() -> SwitcherState {
	let screens = screens();

	if let Some(state) = screens.organization_switcher.get_untracked() {
		return state;
	}

	let state = screens.make(SwitcherState::new);
	screens
		.organization_switcher
		.update_untracked(|slot| *slot = Some(state));
	state
}

/// The organization page's state, made the first time it's shown.
pub(crate) fn organization_profile() -> ProfileState {
	let screens = screens();

	if let Some(state) = screens.organization_profile.get_untracked() {
		return state;
	}

	let state = screens.make(ProfileState::new);
	screens
		.organization_profile
		.update_untracked(|slot| *slot = Some(state));
	state
}

/// The join page's state, made the first time it's shown.
pub(crate) fn join_organization() -> JoinState {
	let screens = screens();

	if let Some(state) = screens.join_organization.get_untracked() {
		return state;
	}

	let state = screens.make(JoinState::new);
	screens
		.join_organization
		.update_untracked(|slot| *slot = Some(state));
	state
}

/// The setup page's state, made the first time it's shown.
pub(crate) fn organization_setup() -> SetupState {
	let screens = screens();

	if let Some(state) = screens.organization_setup.get_untracked() {
		return state;
	}

	let state = screens.make(SetupState::new);
	screens
		.organization_setup
		.update_untracked(|slot| *slot = Some(state));
	state
}

/// The operators' list of accounts' state, made the first time it's shown.
pub(crate) fn operator_users() -> UsersState {
	let screens = screens();

	if let Some(state) = screens.operator_users.get_untracked() {
		return state;
	}

	let state = screens.make(UsersState::new);
	screens
		.operator_users
		.update_untracked(|slot| *slot = Some(state));
	state
}

/// The operators' account page's state, made the first time it's shown.
pub(crate) fn operator_user() -> UserState {
	let screens = screens();

	if let Some(state) = screens.operator_user.get_untracked() {
		return state;
	}

	let state = screens.make(UserState::new);
	screens
		.operator_user
		.update_untracked(|slot| *slot = Some(state));
	state
}

/// The operators' list of organizations' state, made the first time it's
/// shown.
pub(crate) fn operator_organizations() -> OrganizationsState {
	let screens = screens();

	if let Some(state) = screens.operator_organizations.get_untracked() {
		return state;
	}

	let state = screens.make(OrganizationsState::new);
	screens
		.operator_organizations
		.update_untracked(|slot| *slot = Some(state));
	state
}

/// The operators' organization page's state, made the first time it's
/// shown.
pub(crate) fn operator_organization() -> OrganizationState {
	let screens = screens();

	if let Some(state) = screens.operator_organization.get_untracked() {
		return state;
	}

	let state = screens.make(OrganizationState::new);
	screens
		.operator_organization
		.update_untracked(|slot| *slot = Some(state));
	state
}

/// The consent screen's state, made the first time it's shown.
#[cfg(feature = "idp")]
pub(crate) fn consent() -> ConsentState {
	let screens = screens();

	if let Some(state) = screens.consent.get_untracked() {
		return state;
	}

	let state = screens.make(ConsentState::new);
	screens.consent.update_untracked(|slot| *slot = Some(state));
	state
}

/// The device screen's state, made the first time it's shown.
#[cfg(feature = "idp")]
pub(crate) fn device() -> DeviceState {
	let screens = screens();

	if let Some(state) = screens.device.get_untracked() {
		return state;
	}

	let state = screens.make(DeviceState::new);
	screens.device.update_untracked(|slot| *slot = Some(state));
	state
}
