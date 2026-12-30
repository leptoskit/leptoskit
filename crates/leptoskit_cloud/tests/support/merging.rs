//! Merging an account away, on SQLite: the merged-away account's API token
//! stops authenticating, its memberships and their roles move to the
//! survivor, its personal organisation carries on as a team's, and nothing
//! is left pointing at the account that is gone.

use ed25519_dalek::Signer as _;
use ed25519_dalek::SigningKey;
use leptoskit_auth::Account;
use leptoskit_auth::Membership;
use leptoskit_auth::MergedAccount;
use leptoskit_auth::Organization;
use leptoskit_auth::SiwsInput;
use leptoskit_auth::WalletProof;
use leptoskit_cloud::tables::ApiToken;
use leptoskit_cloud::tables::Picture;
use leptoskit_cloud::tables::ProjectAccess;
use leptoskit_cloud::tables::Tenant;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::Pubkey;
use leptoskit_db::Signature;
use serde_json::Value;
use serde_json::json;

use super::App;
use super::As;

/// A 32-pixel clear square, in base64.
const PICTURE: &str = "iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAYAAABzenr0AAAAGklEQVR42u3BAQEAAACCIP+vbkhAAQAAAO8GECAAAcm1w7EAAAAASUVORK5CYII=";

/// A software Solana wallet for the merge flow: an ed25519 key made at test
/// time, which signs Sign-In With Solana messages as a browser wallet
/// would.
struct SoftwareWallet {
	key: SigningKey,
}

impl SoftwareWallet {
	fn new() -> Self {
		Self {
			key: SigningKey::from_bytes(&[7; 32]),
		}
	}

	/// What `solana:signIn` returns for `input`.
	fn sign_in(&self, input: &SiwsInput) -> WalletProof {
		let address = Pubkey::from_bytes(self.key.verifying_key().to_bytes());
		let message = input.message(&address);
		WalletProof {
			address,
			message: message.clone(),
			signature: Signature::from_bytes(self.key.sign(message.as_bytes()).to_bytes()),
		}
	}
}

/// Links `wallet` to the account `cookie` is signed in to, marking it able
/// to sign in when `can_sign_in` says so, and answers what the link made:
/// a wallet, or a merge offer.
async fn link(app: &App, cookie: &str, wallet: &SoftwareWallet, can_sign_in: bool) -> Value {
	let options = app
		.post_json("/auth/wallets/link/options", json!({}), As::Session(cookie))
		.await;
	let options = options.expect(200).json();
	let input: SiwsInput =
		serde_json::from_value(options["input"].clone()).expect("a Sign-In With Solana input");
	let linked = app
		.post_json(
			"/auth/wallets/link",
			json!({ "proof": wallet.sign_in(&input) }),
			As::Session(cookie),
		)
		.await;
	let linked = linked.expect(200).json();

	if can_sign_in {
		app.post_json(
			"/auth/wallets/update",
			json!({ "id": linked["wallet"]["id"], "can_sign_in": true }),
			As::Session(cookie),
		)
		.await
		.expect(200);
	}

	linked
}

/// Ana, absorbed into Bob by a real `POST /auth/merge`: her session, her
/// account's ID, her personal organisation's slug, and the API token she
/// minted there, with Bob's session, his account's ID, and his personal
/// organisation's slug. Ana also has a team, Acme, that Bob is in as a
/// viewer, to see his role move up with the merge.
struct Absorbed {
	cookie: String,
	account: Id<Account>,
	own: String,
	token: String,
	survivor_cookie: String,
	survivor: Id<Account>,
	survivors_own: String,
}

async fn absorbed_into_survivor(app: &App) -> Absorbed {
	let cookie = app.sign_in("ana@example.com").await;
	let own = app.personal(As::Session(&cookie)).await;
	let account = Id::parse(&app.account(As::Session(&cookie)).await).expect("ana's account's ID");
	// Her picture: her own organisation's logo.
	app.call(
		"set_organization_picture",
		json!({ "organization": own, "png": PICTURE }),
		As::Session(&cookie),
	)
	.await
	.expect(200);
	app.call(
		"create_organization",
		json!({ "slug": "acme", "name": "Acme" }),
		As::Session(&cookie),
	)
	.await
	.expect(200);

	let survivor_cookie = app.sign_in("bob@example.com").await;
	let survivor =
		Id::parse(&app.account(As::Session(&survivor_cookie)).await).expect("bob's account's ID");
	let survivors_own = app.personal(As::Session(&survivor_cookie)).await;
	assert_ne!(own, survivors_own);
	let invitation = app
		.invite(As::Session(&cookie), "acme", "bob@example.com", "viewer")
		.await;
	app.call(
		"accept_invitation",
		json!({ "token": invitation }),
		As::Session(&survivor_cookie),
	)
	.await
	.expect(200);

	let (token, _) = app.token(As::Session(&cookie), &own, &["read"], None).await;
	app.call("whoami", json!({}), As::Bearer(&token))
		.await
		.expect(200);

	// Ana links a wallet that may sign in to her account; Bob's link of the
	// same one becomes a merge offer on his session, which he confirms.
	let wallet = SoftwareWallet::new();
	link(app, &cookie, &wallet, true).await;
	assert_eq!(
		link(app, &survivor_cookie, &wallet, false).await["outcome"],
		"merge"
	);
	app.post_json(
		"/auth/merge",
		json!({ "mode": "move_login", "confirm": true }),
		As::Session(&survivor_cookie),
	)
	.await
	.expect(204);

	Absorbed {
		cookie,
		account,
		own,
		token,
		survivor_cookie,
		survivor,
		survivors_own,
	}
}

async fn organization_by_slug(db: &Db, slug: &str) -> (Organization, Option<Id<Account>>) {
	let organization = Organization::query()
		.filter(|row| row.slug.eq(slug))
		.first(db)
		.await
		.expect("organisations")
		.expect("the organisation");
	let personal_owner = Tenant::query()
		.filter(|row| row.id.eq(organization.id))
		.first(db)
		.await
		.expect("tenants")
		.expect("the tenant")
		.personal_owner;
	(organization, personal_owner)
}

/// Who is in `organization`, with their role, oldest first.
async fn memberships(db: &Db, organization: Id<Organization>) -> Vec<(Id<Account>, String)> {
	Membership::query()
		.filter(|row| row.organization_id.eq(organization))
		.order_by(|row| row.created_at.asc())
		.all(db)
		.await
		.expect("memberships")
		.into_iter()
		.map(|row| (row.account_id, row.role))
		.collect()
}

/// Merging an account away retires its credentials and moves its
/// memberships: the API token it minted stops authenticating and the ones
/// it made are revoked, its memberships and their roles move to the
/// survivor, its personal organisation carries on as a team's, and no row
/// is left pointing at the account that is gone.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn merging_an_account_retires_its_credentials_and_moves_its_memberships(app: &App) {
	let ana = absorbed_into_survivor(app).await;
	let db = app.system();

	// The account is gone, with a tombstone that resolves its ID to the
	// survivor's.
	assert!(
		Account::query()
			.filter(|row| row.id.eq(ana.account))
			.first(&db)
			.await
			.expect("accounts")
			.is_none()
	);
	let tombstone = MergedAccount::query()
		.filter(|row| row.absorbed_id.eq(ana.account))
		.first(&db)
		.await
		.expect("merged accounts")
		.expect("a tombstone");
	assert_eq!(tombstone.survivor_id, ana.survivor);

	// Its API token no longer authenticates.
	assert_eq!(
		app.call("whoami", json!({}), As::Bearer(&ana.token))
			.await
			.status,
		401
	);

	// Every token it minted is revoked.
	let minted = ApiToken::query()
		.filter(|row| row.created_by.eq(ana.account))
		.all(&db)
		.await
		.expect("tokens");
	assert!(!minted.is_empty());
	assert!(minted.iter().all(|token| token.revoked_at.is_some()));

	// No membership names the account that is gone: its roles moved to the
	// survivor, whose viewer's role in its team moved up to owner with it.
	let orphaned = Membership::query()
		.filter(|row| row.account_id.eq(ana.account))
		.all(&db)
		.await
		.expect("memberships");
	assert!(orphaned.is_empty(), "{orphaned:?}");
	let (own, own_personal_owner) = organization_by_slug(&db, &ana.own).await;
	assert_eq!(
		own_personal_owner, None,
		"her personal organisation carries on as a team's"
	);
	// Without her face as its logo.
	assert!(
		Picture::query()
			.filter(|row| row.organization_id.eq(Some(own.id)))
			.first(&db)
			.await
			.expect("pictures")
			.is_none()
	);
	assert_eq!(
		memberships(&db, own.id).await,
		vec![(ana.survivor, "owner".to_owned())]
	);
	let (acme, _) = organization_by_slug(&db, "acme").await;
	assert_eq!(
		memberships(&db, acme.id).await,
		vec![(ana.survivor, "owner".to_owned())]
	);

	// The survivor's own organisation is untouched.
	let (survivors_own, survivors_personal_owner) =
		organization_by_slug(&db, &ana.survivors_own).await;
	assert_eq!(survivors_personal_owner, Some(ana.survivor));
	assert_eq!(
		memberships(&db, survivors_own.id).await,
		vec![(ana.survivor, "owner".to_owned())]
	);
}

/// Merging an account away moves the roles it was given on projects too:
/// the survivor has the stronger of the two on each, and all of them in an
/// organisation only the merged account was in.
pub async fn merging_an_account_moves_its_roles_on_projects(app: &App) {
	let olive = app.sign_in("olive@example.com").await;
	let mut sessions = Vec::new();

	for (team, given) in [
		(
			"acme",
			vec![
				("ana@example.com", "web", "developer"),
				("ana@example.com", "blog", "viewer"),
				("bob@example.com", "web", "viewer"),
				("bob@example.com", "blog", "admin"),
			],
		),
		("labs", vec![("ana@example.com", "web", "viewer")]),
	] {
		app.call(
			"create_organization",
			json!({ "slug": team, "name": team }),
			As::Session(&olive),
		)
		.await
		.expect(200);

		for project in ["web", "blog"] {
			app.project(As::Session(&olive), team, project).await;
		}

		for person in ["ana@example.com", "bob@example.com"] {
			if given.iter().any(|(who, ..)| *who == person) {
				let session = app
					.join(As::Session(&olive), team, person, "contributor")
					.await;
				sessions.push(session);
			}
		}

		for (person, project, role) in given {
			app.call(
				"set_project_access",
				json!({
					"organization": team,
					"project": project,
					"person": person,
					"role": role,
				}),
				As::Session(&olive),
			)
			.await
			.expect(200);
		}
	}

	let (ana, bob) = (&sessions[0], &sessions[1]);
	let wallet = SoftwareWallet::new();
	link(app, ana, &wallet, true).await;
	assert_eq!(link(app, bob, &wallet, false).await["outcome"], "merge");
	app.post_json(
		"/auth/merge",
		json!({ "mode": "move_login", "confirm": true }),
		As::Session(bob),
	)
	.await
	.expect(204);

	for (team, expected) in [
		("acme", json!([["blog", "admin"], ["web", "developer"]])),
		("labs", json!([["web", "viewer"]])),
	] {
		let projects = app
			.call(
				"projects",
				json!({ "organization": team }),
				As::Session(bob),
			)
			.await
			.expect(200)
			.json();
		let projects: Vec<Value> = projects
			.as_array()
			.expect("projects")
			.iter()
			.map(|project| json!([project["slug"], project["role"]]))
			.collect();
		assert_eq!(json!(projects), expected, "{team}");
	}

	assert_eq!(
		ProjectAccess::query()
			.count(&app.system())
			.await
			.expect("roles"),
		3
	);
}
