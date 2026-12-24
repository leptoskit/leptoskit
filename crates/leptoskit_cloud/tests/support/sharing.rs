//! Sharing a review: who gets a ticket for the relay, and which tickets the
//! relay takes.

use leptoskit_cloud::reviews::TICKET_TYPE;
use leptoskit_cloud::server::Tickets;
use serde_json::Value;
use serde_json::json;

use super::App;
use super::As;

/// The relay of the control plane under test.
pub const RELAY: &str = "https://relay.apps.example.test";

async fn ticket(app: &App, caller: As<'_>) -> String {
	let shared = app.call("share_review", json!({}), caller).await;
	shared.expect(200);
	let shared = shared.json();
	assert_eq!(shared["relay"], RELAY);
	shared["ticket"].as_str().expect("a ticket").to_owned()
}

fn relay(app: &App, issuer: &str, relay: &str) -> Tickets {
	Tickets::new(issuer, relay, &format!("{}/oauth/jwks", app.origin)).expect("a client")
}

/// A person, and a token of theirs that can deploy, get a ticket that lets
/// their account in at the relay, and nowhere else.
pub async fn a_ticket_lets_an_account_in_at_the_relay(app: &App) {
	let cookie = app.sign_in("ana@example.com").await;
	let ana = As::Session(&cookie);
	let account = app.account(ana).await;
	let own = app.personal(ana).await;
	let (deploys, _) = app.token(ana, &own, &["deploy"], None).await;
	let cli = app.cli_access(&cookie).await;
	let tickets = relay(app, &app.origin, RELAY);

	for caller in [ana, As::Bearer(&deploys), As::Bearer(&cli)] {
		let ticket = ticket(app, caller).await;
		assert_eq!(tickets.account(&ticket).await, Ok(account.clone()));
		// It says who, and nothing the cloud would take.
		assert_eq!(
			app.call("whoami", json!({}), As::Bearer(&ticket))
				.await
				.status,
			401
		);

		for other in [
			relay(app, "https://cloud.example.com", RELAY),
			relay(app, &app.origin, "https://relay.example.com"),
		] {
			let refused = other.account(&ticket).await.expect_err("another relay's");
			assert!(refused.contains("isn't a ticket"), "{refused}");
		}
	}

	let (reads, _) = app.token(ana, &own, &["read"], None).await;
	app.call("share_review", json!({}), As::Bearer(&reads))
		.await
		.refused(403, "insufficient_scope");
	app.call("share_review", json!({}), As::Nobody)
		.await
		.refused(401, "sign_in_required");
}

/// Only what the control plane signed as a ticket, a moment ago, is one.
pub async fn the_relay_takes_no_other_token(app: &App) {
	let cookie = app.sign_in("ana@example.com").await;
	let account = app.account(As::Session(&cookie)).await;
	let tickets = relay(app, &app.origin, RELAY);
	let now = leptoskit_db::now().timestamp();
	let claims = |iat: i64, exp: i64| json!({ "iss": app.origin, "aud": RELAY, "sub": account, "iat": iat, "exp": exp });
	let sign = async |typ: &str, claims: Value| {
		app.control
			.idp()
			.sign_jwt(typ, &claims)
			.await
			.expect("signed")
	};
	let good = sign(TICKET_TYPE, claims(now, now + 60)).await;
	assert_eq!(tickets.account(&good).await, Ok(account.clone()));

	for (what, token) in [
		("another type", sign("at+jwt", claims(now, now + 60)).await),
		(
			"over",
			sign(TICKET_TYPE, claims(now - 200, now - 100)).await,
		),
		(
			"not yet",
			sign(TICKET_TYPE, claims(now + 100, now + 160)).await,
		),
		("too long", sign(TICKET_TYPE, claims(now, now + 3600)).await),
		("no one", {
			let mut claims = claims(now, now + 60);
			claims["sub"] = json!("");
			sign(TICKET_TYPE, claims).await
		}),
		("the CLI's token", app.cli_access(&cookie).await),
		("changed", {
			let (signed, _) = good.rsplit_once('.').expect("a signature");
			format!("{signed}.{}", "A".repeat(86))
		}),
		("nothing", String::new()),
		("long", format!("a.b.{}", "c".repeat(5000))),
	] {
		tickets.account(&token).await.expect_err(what);
	}
}

/// A cloud without a relay says so.
pub async fn a_cloud_without_a_relay_shares_no_reviews(app: &App) {
	let cookie = app.sign_in("ana@example.com").await;
	app.call("share_review", json!({}), As::Session(&cookie))
		.await
		.refused(409, "reviews_unavailable");
}

const REVIEW: &str = "r-abcdefghij234567klmn";

/// Where the console sends someone who wants in at a review of `web` in
/// `organization`, and the entry in it.
async fn open(app: &App, person: As<'_>, review: &str, organization: &str) -> (String, String) {
	let opened = app
		.call(
			"open_review",
			json!({
				"review": review,
				"organization": organization,
				"project": "web",
				"version": "before",
			}),
			person,
		)
		.await;
	opened.expect(200);
	let url = opened.json()["url"].as_str().expect("a URL").to_owned();
	let start = format!("https://{review}.apps.example.test/r/enter/");
	let entry = url
		.strip_prefix(&start)
		.and_then(|rest| rest.strip_suffix("?version=before"))
		.unwrap_or_else(|| panic!("an entry in {url}"))
		.to_owned();
	(url, entry)
}

async fn admit(
	app: &App,
	host: As<'_>,
	review: &str,
	organization: &str,
	entry: &str,
) -> super::Answer {
	app.call(
		"admit_reviewer",
		json!({
			"review": review,
			"organization": organization,
			"project": "web",
			"entry": entry,
		}),
		host,
	)
	.await
}

/// A review lets in who shares it, and whoever may deploy its project. The
/// address alone, which anyone can read on a pull request, lets nobody in.
pub async fn a_review_opens_to_who_may_deploy_it(app: &App) {
	let ana_cookie = app.sign_in("ana@example.com").await;
	let ana = As::Session(&ana_cookie);
	let org = app.personal(ana).await;
	app.project(ana, &org, "web").await;
	let bea = app.join(ana, &org, "bea@example.com", "developer").await;
	let vic = app.join(ana, &org, "vic@example.com", "viewer").await;
	let mal = app.sign_in("mal@example.com").await;
	let cli = app.cli_access(&ana_cookie).await;
	let (token, _) = app.token(ana, &org, &["deploy"], None).await;

	for host in [As::Bearer(&cli), As::Bearer(&token)] {
		for (person, email) in [
			(ana, "ana@example.com"),
			(As::Session(&bea), "bea@example.com"),
		] {
			let (_, entry) = open(app, person, REVIEW, &org).await;
			let admitted = admit(app, host, REVIEW, &org, &entry).await;
			admitted.expect(200);
			assert_eq!(admitted.json()["email"], email);
		}

		for stranger in [&vic, &mal] {
			let (_, entry) = open(app, As::Session(stranger), REVIEW, &org).await;
			admit(app, host, REVIEW, &org, &entry)
				.await
				.refused(403, "not_invited");
		}
	}
}

/// An entry is for one review, and for the project it was made for.
pub async fn an_entry_opens_only_its_own_review(app: &App) {
	let ana_cookie = app.sign_in("ana@example.com").await;
	let ana = As::Session(&ana_cookie);
	let org = app.personal(ana).await;
	app.project(ana, &org, "web").await;
	let bea = app.join(ana, &org, "bea@example.com", "developer").await;
	let mal = app.sign_in("mal@example.com").await;
	let cli = app.cli_access(&ana_cookie).await;
	let (token, _) = app.token(ana, &org, &["deploy"], None).await;
	let (_, entry) = open(app, As::Session(&bea), REVIEW, &org).await;
	admit(
		app,
		As::Bearer(&cli),
		"r-bbbbbbbbbbbbbbbbbbbb",
		&org,
		&entry,
	)
	.await
	.refused(403, "not_invited");
	app.call(
		"admit_reviewer",
		json!({ "review": REVIEW, "entry": entry }),
		As::Bearer(&cli),
	)
	.await
	.refused(403, "not_invited");
	// Someone else can't have it checked against a project that isn't theirs.
	admit(app, As::Session(&mal), REVIEW, &org, &entry)
		.await
		.refused(404, "organization_not_found");
	// A computer's ticket is no entry.
	let ticket = ticket(app, ana).await;

	for wrong in [ticket.as_str(), "", &"a".repeat(5000)] {
		admit(app, As::Bearer(&cli), REVIEW, &org, wrong)
			.await
			.refused(403, "not_invited");
	}

	app.call(
		"open_review",
		json!({ "review": REVIEW }),
		As::Bearer(&token),
	)
	.await
	.refused(403, "person_required");

	for review in ["web-acme", "r-abcdefghij234567klmn-before", "relay", ""] {
		app.call("open_review", json!({ "review": review }), ana)
			.await
			.refused(400, "review_unknown");
	}
}
