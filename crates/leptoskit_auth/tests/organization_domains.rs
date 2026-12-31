//! Organizations' email domains, against both databases: proving one by an
//! address already confirmed, by an emailed code, or by a DNS record; the
//! people at a proven domain joining at once or asking to; a DNS proof
//! winning over another organization's claim; and over the routes.

#![cfg(all(
	feature = "postgres",
	feature = "sqlite",
	feature = "axum",
	feature = "organizations"
))]

#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::Mutex;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::header;
use http_body_util::BodyExt;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::ConfirmDomain;
use leptoskit_auth::CreateOrganization;
use leptoskit_auth::DomainCode;
use leptoskit_auth::DomainEnrollment;
use leptoskit_auth::DomainRecords;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::InviteMember;
use leptoskit_auth::JoinOutcome;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::OrganizationOptions;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SignIn;
use leptoskit_auth::SignedIn;
use leptoskit_auth::Transport;
use leptoskit_db::Db;
use postgres::PostgresCluster;
use serde_json::Value as Json;
use serde_json::json;
use tower::ServiceExt;

/// `TXT` records by name.
type Records = HashMap<String, Vec<String>>;

/// DNS as the test publishes it: `TXT` records by name, or a failure.
#[derive(Clone, Default)]
struct Dns(Arc<Mutex<Option<Records>>>);

impl Dns {
	fn working() -> Self {
		Self(Arc::new(Mutex::new(Some(HashMap::new()))))
	}

	fn publish(&self, name: &str, value: &str) {
		self.0
			.lock()
			.unwrap()
			.as_mut()
			.unwrap()
			.entry(name.to_owned())
			.or_default()
			.push(value.to_owned());
	}

	fn unpublish(&self, name: &str) {
		self.0.lock().unwrap().as_mut().unwrap().remove(name);
	}

	fn break_down(&self) {
		*self.0.lock().unwrap() = None;
	}
}

impl DomainRecords for Dns {
	fn txt(&self, name: &str) -> impl Future<Output = leptoskit_auth::Result<Vec<String>>> + Send {
		std::future::ready(match &*self.0.lock().unwrap() {
			Some(records) => Ok(records.get(name).cloned().unwrap_or_default()),
			None => Err(AuthError::Dns("the resolver is down".into())),
		})
	}
}

/// Both databases, each with every table.
async fn databases(cluster: Option<&PostgresCluster>) -> Vec<Db> {
	let mut databases = vec![Db::connect("sqlite::memory:").await.unwrap()];

	if let Some(cluster) = cluster {
		databases.push(Db::connect(&cluster.database()).await.unwrap());
	}

	for db in &databases {
		leptoskit_db::testing::create_tables(db).await.unwrap();
	}

	databases
}

fn request() -> RequestInfo {
	RequestInfo {
		ip: Some("203.0.113.9".parse().unwrap()),
		..RequestInfo::default()
	}
}

fn auth(db: &Db, mailbox: &Mailbox, dns: &Dns) -> Auth {
	Auth::builder(db, Keys::single("test", [9; 32]))
		.app_name("Notes")
		.mailer(mailbox.clone())
		.origin("https://notes.example")
		.organizations(OrganizationOptions::default())
		.domain_records(dns.clone())
		.build()
		.unwrap()
}

async fn try_sign_in(
	auth: &Auth,
	mailbox: &Mailbox,
	address: &str,
	request: &RequestInfo,
) -> leptoskit_auth::Result<SignIn> {
	auth.send_email_code(address, request).await?;
	let code = last_code(mailbox, address);
	let step = auth.verify_email_code(address, &code, request).await?;
	Ok(step.signed_in().expect("no second step"))
}

async fn sign_in(auth: &Auth, mailbox: &Mailbox, address: &str) -> SignedIn {
	try_sign_in(auth, mailbox, address, &request())
		.await
		.unwrap()
		.signed_in()
}

/// The code in the newest email to `address`.
fn last_code(mailbox: &Mailbox, address: &str) -> String {
	let mail = mailbox.latest_to(address).unwrap();
	mail.code().unwrap().to_owned()
}

fn named(name: &str) -> CreateOrganization {
	CreateOrganization {
		name: name.to_owned(),
		slug: None,
	}
}

fn refused<T: std::fmt::Debug>(result: leptoskit_auth::Result<T>) -> String {
	match result {
		Err(AuthError::OrganizationRefused(reason)) => reason.into_owned(),
		other => panic!("expected a refusal, got {other:?}"),
	}
}

/// The details of `kind` events on `account`, oldest first.
async fn events(db: &Db, me: &SignedIn, kind: EventKind) -> Vec<Option<String>> {
	let mut events = Event::query()
		.filter(|event| event.account_id.eq(Some(me.account)) & event.kind.eq(kind))
		.all(&db.system("test: read events"))
		.await
		.unwrap();
	events.sort_by_key(|event| event.created_at);
	events.into_iter().map(|event| event.detail).collect()
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "each way to prove a domain, and what's refused, in order"
)]
async fn domains_are_proven_by_an_address_there_or_an_emailed_code() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let dns = Dns::working();
		let auth = auth(&db, &mailbox, &dns);
		let ada = sign_in(&auth, &mailbox, "ada@acme.com").await;
		let acme = auth
			.create_organization(&ada, &named("Acme"), &request())
			.await
			.unwrap()
			.id;

		// Ada's own confirmed address at the domain proves it at once.
		let added = auth
			.add_organization_domain(&ada, acme, " @Acme.COM. ", &request())
			.await
			.unwrap();
		assert_eq!(added.domain, "acme.com");
		assert!(added.verified());
		assert!(added.affiliated_at.is_some());
		assert_eq!(added.owned_at, None);
		assert_eq!(added.enrollment, DomainEnrollment::Manual);
		assert_eq!(added.record.name, "_notes-challenge.acme.com");
		assert!(added.record.value.starts_with("notes-domain-verification="));

		assert_eq!(
			events(&db, &ada, EventKind::OrganizationDomainVerified).await,
			[Some("acme.com".to_owned())]
		);

		// What can't be an organization's domain.
		for (domain, reason) in [
			("gmail.com", "anyone can"),
			("eu.outlook.com", "anyone can"),
			("mailinator.com", "anyone can"),
			("acme", "enter an email domain"),
			("acme.com", "already"),
		] {
			let reason_given = refused(
				auth.add_organization_domain(&ada, acme, domain, &request())
					.await,
			);
			assert!(reason_given.contains(reason), "{domain}: {reason_given}");
		}

		// Another domain needs a code sent to an address there.
		let labs = auth
			.add_organization_domain(&ada, acme, "acme-labs.io", &request())
			.await
			.unwrap();

		// Avoid a tie when both domains are added in the same millisecond.
		let earlier = labs.created_at - chrono::TimeDelta::seconds(1);
		let changed = leptoskit_db::Update::<leptoskit_auth::OrganizationDomain>::new()
			.filter(|row| row.id.eq(added.id))
			.set(|row| row.created_at, earlier)
			.run(&db.system("test: backdate acme.com"))
			.await
			.unwrap();
		assert_eq!(changed, 1);

		assert!(!labs.verified());
		assert!(
			refused(
				auth.set_domain_enrollment(
					&ada,
					acme,
					labs.id,
					DomainEnrollment::AutomaticInvitation
				)
				.await
			)
			.contains("verify the domain")
		);
		let code_to = |email: &str| DomainCode {
			email: email.to_owned(),
		};
		assert!(
			refused(
				auth.send_domain_code(&ada, acme, labs.id, &code_to("ops@acme.com"), &request())
					.await
			)
			.contains("at the domain")
		);
		auth.send_domain_code(
			&ada,
			acme,
			labs.id,
			&code_to("ops@acme-labs.io"),
			&request(),
		)
		.await
		.unwrap();
		let mail = mailbox.latest_to("ops@acme-labs.io").unwrap();
		assert_eq!(mail.subject, "Verify your organization's domain on Notes");
		// The domain is only words: a mail app finds no link in it.
		assert!(
			mail.text
				.contains("verify acme-labs.\u{200c}io for Acme on Notes"),
			"{}",
			mail.text
		);
		let code = last_code(&mailbox, "ops@acme-labs.io");
		let confirm = |email: &str, code: &str| ConfirmDomain {
			email: email.to_owned(),
			code: code.to_owned(),
		};

		// The code works only for the address it went to.
		assert!(matches!(
			auth.confirm_domain(
				&ada,
				acme,
				labs.id,
				&confirm("it@acme-labs.io", &code),
				&request()
			)
			.await,
			Err(AuthError::InvalidCode)
		));
		let proven = auth
			.confirm_domain(
				&ada,
				acme,
				labs.id,
				&confirm("ops@acme-labs.io", &code.to_lowercase()),
				&request(),
			)
			.await
			.unwrap();
		assert!(proven.verified());
		assert!(matches!(
			auth.confirm_domain(
				&ada,
				acme,
				labs.id,
				&confirm("ops@acme-labs.io", &code),
				&request()
			)
			.await,
			Err(AuthError::InvalidCode)
		));
		let listed = auth.organization_domains(&ada, acme).await.unwrap();
		assert_eq!(
			listed
				.iter()
				.map(|domain| (domain.domain.as_str(), domain.verified()))
				.collect::<Vec<_>>(),
			[("acme.com", true), ("acme-labs.io", true)]
		);

		// Only those who may manage domains see or change them.
		let token = {
			auth.invite(
				&ada,
				acme,
				&InviteMember {
					email: "bob@elsewhere.example".into(),
					role: None,
				},
				&request(),
			)
			.await
			.unwrap();
			let mail = mailbox.latest_to("bob@elsewhere.example").unwrap();
			let (_, rest) = mail.text.split_once("invitation=").unwrap();
			rest.split_whitespace().next().unwrap().to_owned()
		};
		let bob = sign_in(&auth, &mailbox, "bob@elsewhere.example").await;
		auth.accept_invitation(&bob, &token, &request())
			.await
			.unwrap();
		assert!(refused(auth.organization_domains(&bob, acme).await).contains("your role"));
		assert!(
			refused(
				auth.add_organization_domain(&bob, acme, "bob.example", &request())
					.await
			)
			.contains("your role")
		);
		assert!(matches!(
			auth.organization_domains(&sign_in(&auth, &mailbox, "eve@else.example").await, acme)
				.await,
			Err(AuthError::NotFound)
		));

		// Removing one.
		auth.remove_organization_domain(&ada, acme, labs.id, &request())
			.await
			.unwrap();
		assert_eq!(
			auth.organization_domains(&ada, acme).await.unwrap().len(),
			1
		);
		assert!(matches!(
			auth.remove_organization_domain(&ada, acme, labs.id, &request())
				.await,
			Err(AuthError::NotFound)
		));
		assert_eq!(
			events(&db, &ada, EventKind::OrganizationDomainRemoved).await,
			[Some("acme-labs.io".to_owned())]
		);
	}
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "every enrollment, and who is turned away, in order"
)]
async fn people_at_a_proven_domain_join_or_ask_to() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let dns = Dns::working();
		let auth = auth(&db, &mailbox, &dns);
		let ada = sign_in(&auth, &mailbox, "ada@acme.com").await;
		let acme = auth
			.create_organization(&ada, &named("Acme"), &request())
			.await
			.unwrap()
			.id;
		let domain = auth
			.add_organization_domain(&ada, acme, "acme.com", &request())
			.await
			.unwrap()
			.id;

		// Manual: proven, and nothing more.
		let bob = sign_in(&auth, &mailbox, "bob@acme.com").await;
		assert!(
			auth.organization_suggestions(&bob)
				.await
				.unwrap()
				.is_empty()
		);
		assert!(
			refused(auth.join_organization(&bob, acme, &request()).await)
				.contains("only with an invitation")
		);

		// Automatic invitation: they join at once, with the default role.
		auth.set_domain_enrollment(&ada, acme, domain, DomainEnrollment::AutomaticInvitation)
			.await
			.unwrap();
		let suggestions = auth.organization_suggestions(&bob).await.unwrap();
		assert_eq!(suggestions.len(), 1);
		assert_eq!(suggestions[0].organization, "Acme");
		assert_eq!(suggestions[0].domain, "acme.com");
		assert_eq!(
			suggestions[0].enrollment,
			DomainEnrollment::AutomaticInvitation
		);
		let JoinOutcome::Joined { organization } = auth
			.join_organization(&bob, acme, &request())
			.await
			.unwrap()
		else {
			panic!("an invited domain lets them in");
		};
		assert_eq!(
			(organization.role.as_str(), organization.members),
			("member", 2)
		);
		assert_eq!(
			auth.active_organization(&bob).await.unwrap().unwrap().id,
			acme
		);
		assert!(
			auth.organization_suggestions(&bob)
				.await
				.unwrap()
				.is_empty()
		);
		assert_eq!(
			events(&db, &bob, EventKind::OrganizationJoined).await,
			[Some("Acme".to_owned())]
		);

		// Automatic suggestion: they ask, once, and a member manager answers.
		auth.set_domain_enrollment(&ada, acme, domain, DomainEnrollment::AutomaticSuggestion)
			.await
			.unwrap();
		let carol = sign_in(&auth, &mailbox, "carol@acme.com").await;
		let suggestions = auth.organization_suggestions(&carol).await.unwrap();
		assert_eq!(
			(suggestions[0].enrollment, suggestions[0].requested),
			(DomainEnrollment::AutomaticSuggestion, false)
		);

		for _ in 0..2 {
			assert_eq!(
				auth.join_organization(&carol, acme, &request())
					.await
					.unwrap(),
				JoinOutcome::Requested
			);
		}

		assert!(auth.organization_suggestions(&carol).await.unwrap()[0].requested);
		assert_eq!(
			auth.organization_role(carol.account, acme).await.unwrap(),
			None
		);
		assert_eq!(
			events(&db, &carol, EventKind::OrganizationJoinRequested).await,
			[Some("Acme".to_owned())]
		);
		let dave = sign_in(&auth, &mailbox, "dave@acme.com").await;
		auth.join_organization(&dave, acme, &request())
			.await
			.unwrap();
		let requests = auth.membership_requests(&ada, acme).await.unwrap();
		assert_eq!(
			requests
				.iter()
				.map(|request| request.email.as_ref().unwrap().as_str())
				.collect::<Vec<_>>(),
			["carol@acme.com", "dave@acme.com"]
		);
		assert!(
			refused(auth.membership_requests(&bob, acme).await).contains("your role"),
			"members can't answer requests"
		);

		auth.accept_membership_request(&ada, acme, requests[0].id, &request())
			.await
			.unwrap();
		assert_eq!(
			auth.organization_role(carol.account, acme)
				.await
				.unwrap()
				.as_deref(),
			Some("member")
		);
		auth.decline_membership_request(&ada, acme, requests[1].id)
			.await
			.unwrap();
		assert!(matches!(
			auth.decline_membership_request(&ada, acme, requests[1].id)
				.await,
			Err(AuthError::NotFound)
		));
		assert!(
			auth.membership_requests(&ada, acme)
				.await
				.unwrap()
				.is_empty()
		);

		// Turned away: the domain stops offering it, until an invitation.
		assert!(
			auth.organization_suggestions(&dave)
				.await
				.unwrap()
				.is_empty()
		);
		assert!(
			refused(auth.join_organization(&dave, acme, &request()).await)
				.contains("only with an invitation")
		);
		auth.set_domain_enrollment(&ada, acme, domain, DomainEnrollment::AutomaticInvitation)
			.await
			.unwrap();
		auth.remove_member(&ada, acme, bob.account, &request())
			.await
			.unwrap();
		assert!(
			auth.organization_suggestions(&bob)
				.await
				.unwrap()
				.is_empty(),
			"a removed member isn't let back in by the domain"
		);
		auth.invite(
			&ada,
			acme,
			&InviteMember {
				email: "bob@acme.com".into(),
				role: None,
			},
			&request(),
		)
		.await
		.unwrap();
		let invitation = auth.my_invitations(&bob).await.unwrap()[0].id;
		auth.accept_invitation_by_id(&bob, invitation, &request())
			.await
			.unwrap();

		auth.leave_organization(&bob, acme, &request())
			.await
			.unwrap();
		assert_eq!(
			auth.organization_suggestions(&bob).await.unwrap().len(),
			1,
			"leaving by choice keeps the door open"
		);

		// Removing the domain stops it.
		auth.remove_organization_domain(&ada, acme, domain, &request())
			.await
			.unwrap();
		assert!(
			auth.organization_suggestions(&bob)
				.await
				.unwrap()
				.is_empty()
		);
	}
}

#[tokio::test]
async fn a_dns_record_proves_control_and_outranks_other_claims() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let dns = Dns::working();
		let auth = auth(&db, &mailbox, &dns);
		let ada = sign_in(&auth, &mailbox, "ada@acme.com").await;
		let acme = auth
			.create_organization(&ada, &named("Acme"), &request())
			.await
			.unwrap()
			.id;
		let ours = auth
			.add_organization_domain(&ada, acme, "acme.com", &request())
			.await
			.unwrap();
		auth.set_domain_enrollment(&ada, acme, ours.id, DomainEnrollment::AutomaticInvitation)
			.await
			.unwrap();

		// Someone else at the company makes their own, with the same domain.
		let mallory = sign_in(&auth, &mailbox, "mallory@acme.com").await;
		let squat = auth
			.create_organization(&mallory, &named("Acme Official"), &request())
			.await
			.unwrap()
			.id;
		let theirs = auth
			.add_organization_domain(&mallory, squat, "acme.com", &request())
			.await
			.unwrap();
		assert_ne!(theirs.record.value, ours.record.value);
		auth.set_domain_enrollment(
			&mallory,
			squat,
			theirs.id,
			DomainEnrollment::AutomaticInvitation,
		)
		.await
		.unwrap();
		let bob = sign_in(&auth, &mailbox, "bob@acme.com").await;
		let offered = |suggestions: Vec<leptoskit_auth::OrganizationSuggestion>| {
			suggestions
				.into_iter()
				.map(|suggestion| suggestion.organization)
				.collect::<Vec<_>>()
		};
		assert_eq!(
			offered(auth.organization_suggestions(&bob).await.unwrap()),
			["Acme", "Acme Official"]
		);

		// The record must be there.
		assert!(matches!(
			auth.check_domain_record(&ada, acme, ours.id, &request())
				.await,
			Err(AuthError::DomainUnproven)
		));
		dns.publish(&ours.record.name, "v=spf1 -all");
		dns.publish(&ours.record.name, &theirs.record.value);
		assert!(matches!(
			auth.check_domain_record(&ada, acme, ours.id, &request())
				.await,
			Err(AuthError::DomainUnproven)
		));
		dns.publish(&ours.record.name, &ours.record.value);
		let owned = auth
			.check_domain_record(&ada, acme, ours.id, &request())
			.await
			.unwrap();
		assert!(owned.owned_at.is_some());
		assert!(!owned.owned_elsewhere);

		// Then only the owner's enrollment applies.
		assert_eq!(
			offered(auth.organization_suggestions(&bob).await.unwrap()),
			["Acme"]
		);
		let squatted = auth.organization_domains(&mallory, squat).await.unwrap();
		assert!(squatted[0].owned_elsewhere);
		assert!(
			refused(auth.join_organization(&bob, squat, &request()).await)
				.contains("only with an invitation")
		);

		// The latest proof wins: DNS says who controls the domain now.
		dns.unpublish(&ours.record.name);
		dns.publish(&ours.record.name, &theirs.record.value);
		auth.check_domain_record(&mallory, squat, theirs.id, &request())
			.await
			.unwrap();
		let ours_now = auth.organization_domains(&ada, acme).await.unwrap();
		assert_eq!(ours_now[0].owned_at, None);
		assert!(ours_now[0].owned_elsewhere);
		assert_eq!(
			offered(auth.organization_suggestions(&bob).await.unwrap()),
			["Acme Official"]
		);

		// A resolver that fails says so.
		dns.break_down();
		assert!(matches!(
			auth.check_domain_record(&ada, acme, ours.id, &request())
				.await,
			Err(AuthError::Dns(_))
		));
	}
}

async fn call(
	router: &Router,
	method: &str,
	path: &str,
	access: Option<&str>,
	body: Option<Json>,
) -> (u16, Json) {
	let mut builder = Request::builder().method(method).uri(path);

	if let Some(access) = access {
		builder = builder.header(header::AUTHORIZATION, format!("Bearer {access}"));
	}

	if body.is_some() {
		builder = builder.header(header::CONTENT_TYPE, "application/json");
	}

	let request = builder
		.body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
		.unwrap();
	let response = router.clone().oneshot(request).await.unwrap();
	let status = response.status().as_u16();
	let bytes = response.into_body().collect().await.unwrap().to_bytes();
	(status, serde_json::from_slice(&bytes).unwrap_or(Json::Null))
}

#[tokio::test]
#[expect(
	clippy::too_many_lines,
	reason = "every domain route, in the order a person uses them"
)]
async fn the_routes_serve_domains_suggestions_and_requests() {
	let db = leptoskit_db::testing::sqlite().await;
	let mailbox = Mailbox::new();
	let dns = Dns::working();
	let auth = auth(&db, &mailbox, &dns);
	let bearer = RequestInfo {
		transport: Transport::Bearer,
		..request()
	};
	let ada = try_sign_in(&auth, &mailbox, "ada@acme.com", &bearer)
		.await
		.unwrap();
	let access = ada.tokens().unwrap().access_token;
	let router = Router::new().merge(auth.router()).layer(auth.layer());

	let (_, created) = call(
		&router,
		"POST",
		"/auth/organizations",
		Some(&access),
		Some(json!({ "name": "Acme" })),
	)
	.await;
	let id = created["id"].as_str().unwrap().to_owned();
	assert!(
		created["permissions"]
			.as_array()
			.unwrap()
			.contains(&json!("domains:manage"))
	);

	// Adding domains: one proven by Ada's address, one by a code.
	let (status, added) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/domains"),
		Some(&access),
		Some(json!({ "domain": "acme.com" })),
	)
	.await;
	assert_eq!(status, 201, "{added}");
	assert_eq!(added["enrollment"], "manual");
	assert!(added["affiliated_at"].is_string());
	assert_eq!(added["record"]["name"], "_notes-challenge.acme.com");
	let domain = added["id"].as_str().unwrap().to_owned();
	let (status, public) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/domains"),
		Some(&access),
		Some(json!({ "domain": "gmail.com" })),
	)
	.await;
	assert_eq!(
		(status, public["error"].as_str()),
		(403, Some("organization_refused"))
	);

	let (_, labs) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/domains"),
		Some(&access),
		Some(json!({ "domain": "acme-labs.io" })),
	)
	.await;
	let labs = labs["id"].as_str().unwrap().to_owned();
	let (status, _) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/domains/{labs}/code"),
		Some(&access),
		Some(json!({ "email": "ops@acme-labs.io" })),
	)
	.await;
	assert_eq!(status, 204);
	let code = last_code(&mailbox, "ops@acme-labs.io");
	let (status, proven) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/domains/{labs}/confirm"),
		Some(&access),
		Some(json!({ "email": "ops@acme-labs.io", "code": code })),
	)
	.await;
	assert_eq!(status, 200, "{proven}");
	assert!(proven["affiliated_at"].is_string());

	// Proving control by DNS.
	let (status, unproven) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/domains/{domain}/check"),
		Some(&access),
		None,
	)
	.await;
	assert_eq!(
		(status, unproven["error"].as_str()),
		(409, Some("domain_unproven"))
	);
	dns.publish(
		added["record"]["name"].as_str().unwrap(),
		added["record"]["value"].as_str().unwrap(),
	);
	let (status, owned) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/domains/{domain}/check"),
		Some(&access),
		None,
	)
	.await;
	assert_eq!(status, 200, "{owned}");
	assert!(owned["owned_at"].is_string());

	// Enrollment, then someone at the domain asking to join.
	let (status, changed) = call(
		&router,
		"PATCH",
		&format!("/auth/organizations/{id}/domains/{domain}"),
		Some(&access),
		Some(json!({ "enrollment": "automatic_suggestion" })),
	)
	.await;
	assert_eq!(
		(status, changed["enrollment"].as_str()),
		(200, Some("automatic_suggestion"))
	);
	let (_, listed) = call(
		&router,
		"GET",
		&format!("/auth/organizations/{id}/domains"),
		Some(&access),
		None,
	)
	.await;
	assert_eq!(listed.as_array().unwrap().len(), 2);
	let carol = try_sign_in(&auth, &mailbox, "carol@acme.com", &bearer)
		.await
		.unwrap();
	let carol_access = carol.tokens().unwrap().access_token;
	let (status, suggestions) = call(
		&router,
		"GET",
		"/auth/organizations/suggestions",
		Some(&carol_access),
		None,
	)
	.await;
	assert_eq!(status, 200, "{suggestions}");

	assert_eq!(suggestions[0]["organization"], "Acme");
	assert_eq!(suggestions[0]["enrollment"], "automatic_suggestion");
	assert_eq!(suggestions[0]["requested"], false);
	let (status, outcome) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/join"),
		Some(&carol_access),
		None,
	)
	.await;
	assert_eq!((status, outcome), (200, json!({ "outcome": "requested" })));
	let (status, requests) = call(
		&router,
		"GET",
		&format!("/auth/organizations/{id}/requests"),
		Some(&access),
		None,
	)
	.await;
	assert_eq!(status, 200, "{requests}");
	assert_eq!(requests[0]["email"], "carol@acme.com");

	let asked = requests[0]["id"].as_str().unwrap();
	let (status, _) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/requests/{asked}/accept"),
		Some(&access),
		None,
	)
	.await;
	assert_eq!(status, 204);
	let (_, mine) = call(
		&router,
		"GET",
		"/auth/organizations",
		Some(&carol_access),
		None,
	)
	.await;
	assert_eq!(mine[0]["name"], "Acme");

	// Someone else joins at once when the domain invites them.
	call(
		&router,
		"PATCH",
		&format!("/auth/organizations/{id}/domains/{domain}"),
		Some(&access),
		Some(json!({ "enrollment": "automatic_invitation" })),
	)
	.await;
	let dave = try_sign_in(&auth, &mailbox, "dave@acme.com", &bearer)
		.await
		.unwrap();
	let (status, outcome) = call(
		&router,
		"POST",
		&format!("/auth/organizations/{id}/join"),
		Some(&dave.tokens().unwrap().access_token),
		None,
	)
	.await;
	assert_eq!(status, 200, "{outcome}");
	assert_eq!(outcome["outcome"], "joined");
	assert_eq!(outcome["organization"]["role"], "member");

	// Removing a domain.
	let (status, _) = call(
		&router,
		"DELETE",
		&format!("/auth/organizations/{id}/domains/{labs}"),
		Some(&access),
		None,
	)
	.await;
	assert_eq!(status, 204);
}
