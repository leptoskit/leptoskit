//! The signed-in person's email addresses, against both databases: adding
//! one with a code sent to it, merging the account that already has it,
//! choosing the primary one, and removing one.

#![cfg(all(feature = "postgres", feature = "sqlite"))]

#[path = "../../leptoskit_db/tests/support/postgres.rs"]
mod postgres;

use std::time::Duration;

use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::AuthError;
use leptoskit_auth::EmailConfirmed;
use leptoskit_auth::Event;
use leptoskit_auth::EventKind;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SignedIn;
use leptoskit_db::Db;
use leptoskit_db::Id;
use postgres::PostgresCluster;

const ADA: &str = "ada@example.com";
const WORK: &str = "ada@work.example";
const BOB: &str = "bob@example.com";

/// Both databases, each with every table, including the pack's.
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

fn auth(db: &Db, mailbox: &Mailbox) -> Auth {
	Auth::builder(db, Keys::single("test", [7; 32]))
		.app_name("Notes")
		.mailer(mailbox.clone())
		.build()
		.unwrap()
}

fn request() -> RequestInfo {
	RequestInfo {
		ip: Some("203.0.113.9".parse().unwrap()),
		..RequestInfo::default()
	}
}

/// The code in the newest email to `address`.
fn code(mailbox: &Mailbox, address: &str) -> String {
	let mail = mailbox.latest_to(address).expect("a code was sent");
	mail.subject.rsplit(' ').next().unwrap().to_owned()
}

/// Signs in to `address` with an emailed code, making its account.
async fn sign_in(auth: &Auth, mailbox: &Mailbox, address: &str) -> SignedIn {
	auth.send_email_code(address, &request()).await.unwrap();
	auth.verify_email_code(address, &code(mailbox, address), &request())
		.await
		.unwrap()
		.signed_in()
		.unwrap()
		.signed_in()
}

/// Adds `address` to the account, with the code sent to it.
async fn add(auth: &Auth, mailbox: &Mailbox, me: &SignedIn, address: &str) -> EmailConfirmed {
	auth.add_email(me, address, &request()).await.unwrap();
	auth.confirm_email(me, address, &code(mailbox, address), &request())
		.await
		.unwrap()
}

async fn events(db: &Db, account: Id<Account>) -> Vec<EventKind> {
	Event::query()
		.filter(|event| event.account_id.eq(account))
		.order_by(|event| event.created_at.asc())
		.all(&db.system("test: read events"))
		.await
		.unwrap()
		.into_iter()
		.map(|event| event.kind)
		.collect()
}

#[tokio::test]
async fn an_address_is_added_with_a_code_sent_to_it() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let me = sign_in(&auth, &mailbox, ADA).await;

		auth.add_email(&me, " Ada@Work.Example ", &request())
			.await
			.unwrap();
		let mail = mailbox.latest_to(WORK).unwrap();
		assert!(mail.subject.starts_with("Your Notes confirmation code: "));
		assert!(mail.text.contains("add this address to your Notes account"));

		let EmailConfirmed::Added(work) = auth
			.confirm_email(&me, WORK, &code(&mailbox, WORK), &request())
			.await
			.unwrap()
		else {
			panic!("no one else has it");
		};
		assert_eq!(work.email, WORK);
		assert!(!work.primary);
		assert!(work.verified_at.is_some());

		let emails = auth.emails(me.account).await.unwrap();
		let listed: Vec<_> = emails
			.iter()
			.map(|email| (email.email.as_str(), email.primary))
			.collect();
		assert_eq!(listed, [(ADA, true), (WORK, false)]);

		// The primary address hears about it.
		let notice = mailbox.latest_to(ADA).unwrap();
		assert_eq!(notice.subject, "Notes: An email address was added");
		assert!(notice.text.contains(WORK));

		// Its codes now sign in to the same account.
		let signed_in = sign_in(&auth, &mailbox, WORK).await;
		assert_eq!(signed_in.account, me.account);
		assert!(
			events(&db, me.account)
				.await
				.contains(&EventKind::EmailAdded)
		);

		// An address the account has is refused before any code is sent.
		let sent = mailbox.messages().len();
		assert!(matches!(
			auth.add_email(&me, WORK, &request()).await,
			Err(AuthError::AlreadyAdded)
		));
		assert!(matches!(
			auth.add_email(&me, "nobody", &request()).await,
			Err(AuthError::InvalidEmail)
		));
		assert_eq!(mailbox.messages().len(), sent);
	}
}

#[tokio::test]
async fn a_code_adds_only_its_own_address_to_its_own_account() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, ADA).await;
		let eve = sign_in(&auth, &mailbox, "eve@example.com").await;

		auth.add_email(&ada, WORK, &request()).await.unwrap();
		let sent = code(&mailbox, WORK);

		for (me, address) in [(&ada, "ada@other.example"), (&eve, WORK)] {
			assert!(matches!(
				auth.confirm_email(me, address, &sent, &request()).await,
				Err(AuthError::InvalidCode)
			));
		}

		// A newer request retires the code.
		auth.add_email(&ada, "ada@other.example", &request())
			.await
			.unwrap();
		assert!(matches!(
			auth.confirm_email(&ada, WORK, &sent, &request()).await,
			Err(AuthError::InvalidCode)
		));

		let newest = code(&mailbox, "ada@other.example");
		assert!(matches!(
			auth.confirm_email(&ada, "ada@other.example", &newest, &request())
				.await,
			Ok(EmailConfirmed::Added(_))
		));
		// And it works once.
		assert!(matches!(
			auth.confirm_email(&ada, "ada@other.example", &newest, &request())
				.await,
			Err(AuthError::InvalidCode)
		));
		assert_eq!(auth.emails(eve.account).await.unwrap().len(), 1);
	}
}

#[tokio::test]
async fn proving_another_accounts_address_offers_to_merge_it() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let ada = sign_in(&auth, &mailbox, ADA).await;
		let bob = sign_in(&auth, &mailbox, BOB).await;

		assert_eq!(add(&auth, &mailbox, &ada, BOB).await, EmailConfirmed::Merge);
		let offer = auth.merge_offer(&ada).await.unwrap().unwrap();
		assert_eq!(offer.provider, "email");
		assert_eq!(offer.emails, [BOB]);

		// Nothing moved yet.
		assert_eq!(auth.emails(ada.account).await.unwrap().len(), 1);
		assert_eq!(auth.emails(bob.account).await.unwrap().len(), 1);

		// Where email codes don't sign in, proving the address can't speak
		// for the account that has it.
		let strict = Auth::builder(&db, Keys::single("test", [7; 32]))
			.mailer(mailbox.clone())
			.sign_in_methods(["passkey"])
			.build()
			.unwrap();
		auth.cancel_merge(&ada).await.unwrap();
		strict.add_email(&ada, BOB, &request()).await.unwrap();
		assert!(matches!(
			strict
				.confirm_email(&ada, BOB, &code(&mailbox, BOB), &request())
				.await,
			Err(AuthError::EmailInUse)
		));
		assert!(auth.merge_offer(&ada).await.unwrap().is_none());
	}
}

#[tokio::test]
async fn the_primary_address_changes_and_the_old_one_hears() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let me = sign_in(&auth, &mailbox, ADA).await;
		let bob = sign_in(&auth, &mailbox, BOB).await;
		let EmailConfirmed::Added(work) = add(&auth, &mailbox, &me, WORK).await else {
			panic!("no one else has it");
		};

		auth.make_email_primary(&me, work.id, &request())
			.await
			.unwrap();
		let emails = auth.emails(me.account).await.unwrap();
		assert_eq!(emails[0].email, WORK);
		assert!(emails[0].primary);
		assert!(!emails[1].primary);
		let notice = mailbox.latest_to(ADA).unwrap();
		assert_eq!(notice.subject, "Notes: Your primary email address changed");
		assert!(notice.text.contains(WORK));

		assert!(
			events(&db, me.account)
				.await
				.contains(&EventKind::PrimaryEmailChanged)
		);

		// Making it primary again changes nothing.
		let sent = mailbox.messages().len();
		auth.make_email_primary(&me, work.id, &request())
			.await
			.unwrap();
		assert_eq!(mailbox.messages().len(), sent);

		// Someone else's address isn't theirs to choose.
		let bobs = auth.emails(bob.account).await.unwrap()[0].id;

		for id in [bobs, Id::new()] {
			assert!(matches!(
				auth.make_email_primary(&me, id, &request()).await,
				Err(AuthError::NotFound)
			));
		}
	}
}

#[tokio::test]
async fn removing_one_keeps_a_primary_and_a_way_to_sign_in() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let me = sign_in(&auth, &mailbox, ADA).await;
		let EmailConfirmed::Added(work) = add(&auth, &mailbox, &me, WORK).await else {
			panic!("no one else has it");
		};
		let primary = auth.emails(me.account).await.unwrap()[0].id;

		assert!(matches!(
			auth.remove_email(&me, primary, &request()).await,
			Err(AuthError::PrimaryEmail)
		));

		auth.remove_email(&me, work.id, &request()).await.unwrap();
		let emails = auth.emails(me.account).await.unwrap();
		assert_eq!(emails.len(), 1);
		assert_eq!(emails[0].email, ADA);
		// Both the address removed and the primary one hear about it.
		for address in [WORK, ADA] {
			let notice = mailbox.latest_to(address).unwrap();
			assert_eq!(notice.subject, "Notes: An email address was removed");
		}

		// The last address is the account's only way to sign in, so it stays.
		assert!(matches!(
			auth.remove_email(&me, primary, &request()).await,
			Err(AuthError::LastSignInMethod)
		));
		assert_eq!(auth.emails(me.account).await.unwrap().len(), 1);
		assert!(
			events(&db, me.account)
				.await
				.contains(&EventKind::EmailRemoved)
		);
	}
}

#[tokio::test]
async fn changing_addresses_needs_a_fresh_sign_in() {
	let cluster = PostgresCluster::start();

	for db in databases(cluster.as_ref()).await {
		let mailbox = Mailbox::new();
		let auth = auth(&db, &mailbox);
		let me = sign_in(&auth, &mailbox, ADA).await;
		let primary = auth.emails(me.account).await.unwrap()[0].id;
		let stale = SignedIn {
			authenticated_at: leptoskit_db::now()
				- chrono::TimeDelta::from_std(Duration::from_secs(3600)).unwrap(),
			..me.clone()
		};

		assert!(matches!(
			auth.add_email(&stale, WORK, &request()).await,
			Err(AuthError::Reauthenticate)
		));
		assert!(matches!(
			auth.make_email_primary(&stale, primary, &request()).await,
			Err(AuthError::Reauthenticate)
		));
		assert!(matches!(
			auth.remove_email(&stale, primary, &request()).await,
			Err(AuthError::Reauthenticate)
		));
		assert!(mailbox.latest_to(WORK).is_none());
	}
}
