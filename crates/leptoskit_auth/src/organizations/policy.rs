//! An organization's sign-in policy: how its members must have signed in
//! for a session to work in it. Its owners may ask for its single sign-on,
//! a second step, or a sign-in no older than some hours, as the
//! organization policies of `WorkOS` and the organization settings of
//! Stytch do.
//!
//! The policy holds for each session, not each person: someone who signed
//! in another way stays a member, sees the organization in their list with
//! what it asks, and works in it once they've done that. Until then the
//! session can't choose it, [`Auth::active_organization`] says it works in
//! none, and the organization's routes refuse it with
//! [`AuthError::OrganizationPolicy`]. Leaving it is always allowed.
//!
//! An owner is never shut out by the identity provider: asked for single
//! sign-on, an owner who signed in another way may still come in with a
//! second step, as Stytch's break-glass members may.

use chrono::TimeDelta;
use leptoskit_db::Id;

use crate::Aal;
use crate::Auth;
use crate::AuthError;
use crate::EventKind;
use crate::MANAGE_SSO;
use crate::OWNER_ROLE;
use crate::Organization;
use crate::OrganizationNeed;
use crate::OrganizationPolicy;
use crate::RequestInfo;
use crate::Result;
use crate::Session;
use crate::SignedIn;
use crate::SsoConnection;
use crate::auth::finish;

/// The longest a sign-in may be asked to last: 30 days.
pub(super) const MAX_SESSION_HOURS: u32 = 720;

/// `organization`'s policy, as its row keeps it.
pub(super) fn policy_of(organization: &Organization) -> OrganizationPolicy {
	OrganizationPolicy {
		require_sso: organization.require_sso,
		require_second_step: organization.require_second_step,
		session_hours: organization
			.session_hours
			.and_then(|hours| u32::try_from(hours).ok()),
	}
}

impl Auth {
	/// `organization`'s sign-in policy, for those who may set up its single
	/// sign-on.
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when `me` isn't in it;
	/// [`AuthError::OrganizationRefused`] when their role may not;
	/// [`AuthError::Unsupported`] when the app has no organizations; when
	/// the database fails.
	pub async fn organization_policy(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
	) -> Result<OrganizationPolicy> {
		let row = self.authority(me, organization, MANAGE_SSO, None).await?;
		Ok(policy_of(&row))
	}

	/// Sets how `organization`'s members must sign in for a session to work
	/// in it, after a fresh sign-in, for those who may set up its single
	/// sign-on. Asking for single sign-on needs it turned on. Sessions that
	/// don't meet the new policy stop working in the organization at once,
	/// and are told what it asks; but not `me`'s: a policy this session
	/// wouldn't meet is refused, saying what to do first.
	///
	/// # Errors
	///
	/// [`AuthError::OrganizationRefused`] for hours out of range, single
	/// sign-on that isn't on, or a policy that would shut `me` out;
	/// [`AuthError::StepUpRequired`] or [`AuthError::Reauthenticate`]
	/// without a fresh sign-in; as [`Auth::organization_policy`].
	pub async fn set_organization_policy(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
		policy: &OrganizationPolicy,
		request: &RequestInfo,
	) -> Result<OrganizationPolicy> {
		let row = self.authority(me, organization, MANAGE_SSO, None).await?;
		self.require_fresh(&self.inner.db, me).await?;

		if policy
			.session_hours
			.is_some_and(|hours| !(1..=MAX_SESSION_HOURS).contains(&hours))
		{
			return Err(AuthError::organization_refused(
				"a sign-in can be asked to last from 1 hour to 720 hours (30 days)",
			));
		}

		if policy.require_sso && self.sso_on(organization).await?.is_none() {
			return Err(AuthError::organization_refused(
				"turn on single sign-on before asking members to use it",
			));
		}

		let (_, mine) = self.membership_of(me.account, organization).await?;
		let mut after = row;
		after.require_sso = policy.require_sso;
		after.require_second_step = policy.require_second_step;
		after.session_hours = policy
			.session_hours
			.and_then(|hours| i32::try_from(hours).ok());

		if let Some(need) = self.need(me, &after, &mine.role).await? {
			return Err(AuthError::organization_refused(shut_out(&need)));
		}

		let tx = self.inner.db.begin().await?;
		let result = async {
			Organization::update()
				.filter(|row| row.id.eq(organization))
				.set(|row| row.require_sso, after.require_sso)
				.set(|row| row.require_second_step, after.require_second_step)
				.set(|row| row.session_hours, after.session_hours)
				.run(&tx)
				.await?;
			self.record(
				&tx,
				Some(me.account),
				EventKind::OrganizationPolicyChanged,
				Some(&after.name),
				request,
			)
			.await
		}
		.await;
		finish(tx, result).await?;
		Ok(policy_of(&after))
	}

	/// What `me`'s session lacks to work in `organization`, by its policy:
	/// `None` when it may. For the app's own checks of an organization other
	/// than the one the session works in, which
	/// [`Auth::active_organization`] already checks.
	///
	/// ```ignore
	/// if let Some(need) = auth.organization_needs(&me, project.organization_id).await? {
	/// 	return Err(auth::AuthError::OrganizationPolicy(need).into());
	/// }
	/// ```
	///
	/// # Errors
	///
	/// [`AuthError::NotFound`] when `me` isn't in it;
	/// [`AuthError::Unsupported`] when the app has no organizations; when
	/// the database fails.
	pub async fn organization_needs(
		&self,
		me: &SignedIn,
		organization: Id<Organization>,
	) -> Result<Option<OrganizationNeed>> {
		self.organization_options()?;
		let (row, membership) = self.membership_of(me.account, organization).await?;
		self.need(me, &row, &membership.role).await
	}

	/// What `me`'s session lacks to work in `organization`, where their
	/// role is `role`.
	pub(super) async fn need(
		&self,
		me: &SignedIn,
		organization: &Organization,
		role: &str,
	) -> Result<Option<OrganizationNeed>> {
		if !policy_of(organization).asks() {
			return Ok(None);
		}

		let mut second_step = organization.require_second_step;

		if organization.require_sso
			&& let Some(name) = self.sso_on(organization.id).await?
		{
			let session = Session::find(&self.inner.db, me.session)
				.await?
				.ok_or(AuthError::SignedOut)?;

			if session.sso_organization_id != Some(organization.id) {
				// An owner may come in another way, with a second step, so a
				// broken identity provider can't lock everyone out.
				if role == OWNER_ROLE {
					second_step = true;
				} else {
					return Ok(Some(OrganizationNeed::SingleSignOn {
						provider: sso_provider(organization.id),
						name,
					}));
				}
			}
		}

		if second_step && me.aal != Aal::Two {
			let enrolled = !self.factors(&self.inner.db, me.account).await?.is_empty();

			return Ok(Some(OrganizationNeed::SecondStep { enrolled }));
		}

		if let Some(hours) = policy_of(organization).session_hours
			&& leptoskit_db::now() - me.authenticated_at > TimeDelta::hours(hours.into())
		{
			return Ok(Some(OrganizationNeed::SignInAgain { hours }));
		}

		Ok(None)
	}

	/// The name of `organization`'s single sign-on, while it's on and this
	/// server can sign in through it.
	async fn sso_on(&self, organization: Id<Organization>) -> Result<Option<String>> {
		if cfg!(not(feature = "oauth")) {
			return Ok(None);
		}

		Ok(SsoConnection::query()
			.filter(|row| row.organization_id.eq(organization) & row.enabled.eq(true))
			.first(&self.inner.db)
			.await?
			.map(|connection| connection.name))
	}
}

/// The provider ID `organization`'s single sign-on signs in with.
#[cfg(feature = "oauth")]
fn sso_provider(organization: Id<Organization>) -> String {
	super::sso::provider_id(organization)
}

/// Without `oauth` no single sign-on is on, so nothing asks for this.
#[cfg(not(feature = "oauth"))]
fn sso_provider(organization: Id<Organization>) -> String {
	organization.to_string()
}

/// What someone setting a policy their own session wouldn't meet is told.
fn shut_out(need: &OrganizationNeed) -> String {
	match need {
		OrganizationNeed::SingleSignOn { name, .. } => {
			format!("sign in with {name} first, or this policy would shut you out")
		}
		OrganizationNeed::SecondStep { .. } => {
			"set up two-step verification first, or this policy would shut you out".to_owned()
		}
		OrganizationNeed::SignInAgain { .. } => {
			"sign in again first, or this policy would shut you out".to_owned()
		}
	}
}
