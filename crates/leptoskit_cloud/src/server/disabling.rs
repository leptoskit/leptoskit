//! What disabling an account does to the control plane's own rows.
//! `leptoskit_auth` marks the account and ends its sessions itself, and
//! [`super::identity`] refuses a token whose creator's account is disabled;
//! Cloud keeps people without a foreign key, so this revokes the API
//! tokens the account had minted in the disable's transaction, and the
//! audit log says so. A disabled account can't sign in, and every
//! credential it holds ends with it.

use leptoskit_auth::Account;
use leptoskit_auth::OnDisableAccount;
use leptoskit_db::Id;
use leptoskit_db::Tx;

use super::audit;
use crate::tables::ApiToken;

/// The control plane's part in disabling an account, for
/// `AuthBuilder::on_disable_account`.
pub(crate) struct Disabling;

impl OnDisableAccount for Disabling {
	async fn on_disable_account(tx: &Tx, account: Id<Account>) -> leptoskit_auth::Result<()> {
		// Its tokens stop with it, like a member's do when they leave.
		let revoked = ApiToken::update()
			.filter(|token| token.created_by.eq(account) & token.revoked_at.is_null())
			.set(|token| token.revoked_at, Some(leptoskit_db::now()))
			.run(tx)
			.await?;

		if revoked > 0 {
			audit::record_system(tx, "account.disable", Some(account.to_string())).await?;
		}

		Ok(())
	}
}
