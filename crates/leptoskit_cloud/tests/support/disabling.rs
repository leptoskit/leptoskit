//! Disabling an account, on SQLite: its session is refused, the API token
//! it had minted stops authenticating, and every token it made is revoked
//! in the disable's transaction, so no credential outlives the ban.

use leptoskit_auth::Account;
use leptoskit_auth::RequestInfo;
use leptoskit_cloud::tables::ApiToken;
use leptoskit_db::Id;
use serde_json::json;

use super::App;
use super::As;

/// Ana, whose account an administrator has disabled: her account's ID, the
/// API token she minted in her personal organisation, and the session
/// cookie she was signed in with.
struct Disabled {
	account: Id<Account>,
	token: String,
	cookie: String,
}

async fn disabled(app: &App) -> Disabled {
	let cookie = app.sign_in("ana@example.com").await;
	let own = app.personal(As::Session(&cookie)).await;
	let account = Id::parse(&app.account(As::Session(&cookie)).await).expect("ana's account's ID");
	let (token, _) = app.token(As::Session(&cookie), &own, &["read"], None).await;
	app.call("whoami", json!({}), As::Bearer(&token))
		.await
		.expect(200);

	app.control
		.auth()
		.disable(account, &RequestInfo::default())
		.await
		.expect("the disable");

	Disabled {
		account,
		token,
		cookie,
	}
}

/// Disabling an account ends every credential it holds: its session is
/// refused, the API token it had minted stops authenticating, and the
/// tokens it made are all revoked.
pub async fn disabling_an_account_stops_its_api_tokens(app: &App) {
	let ana = disabled(app).await;
	let db = app.system();

	// Her session is refused, so the disable took.
	app.call("whoami", json!({}), As::Session(&ana.cookie))
		.await
		.refused(401, "sign_in_required");

	// Her API token is refused with it.
	assert_eq!(
		app.call("whoami", json!({}), As::Bearer(&ana.token))
			.await
			.status,
		401
	);

	// Every token she minted is revoked.
	let minted = ApiToken::query()
		.filter(|row| row.created_by.eq(ana.account))
		.all(&db)
		.await
		.expect("tokens");
	assert!(!minted.is_empty());
	assert!(minted.iter().all(|token| token.revoked_at.is_some()));
}
