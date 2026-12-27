//! Upgrade the databases shipped before live session guards: existing
//! credentials survive, and subsequent revocations enter the change log.

#![cfg(debug_assertions)]

#[path = "../../../../crates/leptoskit_db/tests/support/postgres.rs"]
mod postgres;

use std::time::Duration;

use chrono::TimeDelta;
use leptoskit_auth::Auth;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::RequestInfo;
use leptoskit_auth::SessionToken;
use leptoskit_db::Connection;
use leptoskit_db::Db;
use leptoskit_db::Dialect;
use leptoskit_db::Id;
use leptoskit_db::Migration;
use leptoskit_db::Statement;
use leptoskit_db::Value;
use leptoskit_db::live::LogEntry;
use postgres::PostgresCluster;
use sha2::Digest;
use sha2::Sha256;

/// Signs Ada in the way the first release did: its sessions had none of the
/// columns later releases added, so the row is written by hand, as that
/// release wrote it.
async fn sign_in_on_the_first_release(db: &Db) -> (Id<()>, SessionToken) {
	let token = "an-older-release-session-token";
	let account = Id::<()>::new();
	let now = leptoskit_db::now();
	let postgres = db.dialect() == Dialect::Postgres;
	let (accounts, sessions, p) = if postgres {
		("\"auth\".\"accounts\"", "\"auth\".\"sessions\"", "$")
	} else {
		("\"auth_accounts\"", "\"auth_sessions\"", "?")
	};

	let system = db.system("test: an older release");
	system
		.execute(Statement {
			sql: format!("INSERT INTO {accounts} (id, created_at) VALUES ({p}1, {p}2)"),
			args: vec![Value::Uuid(account.uuid()), Value::Timestamp(now)],
		})
		.await
		.unwrap();
	system
		.execute(Statement {
			sql: format!(
				"INSERT INTO {sessions} (id, account_id, token_hash, aal, authenticated_at, \
				 last_seen_at, idle_expires_at, expires_at, device, created_at) VALUES ({p}1, \
				 {p}2, {p}3, 'aal1', {p}4, {p}4, {p}5, {p}5, 'Firefox on Linux', {p}4)"
			),
			args: vec![
				Value::Uuid(Id::<()>::new().uuid()),
				Value::Uuid(account.uuid()),
				Value::Bytes(Sha256::digest(token.as_bytes()).to_vec()),
				Value::Timestamp(now),
				Value::Timestamp(now + TimeDelta::days(1)),
			],
		})
		.await
		.unwrap();
	(account, SessionToken::new(token))
}

async fn upgrade(db: Db, migrations: &[Migration]) {
	assert!(migrations.len() >= 2);
	db.migrate(&migrations[..1]).await.unwrap();
	let (account, token) = sign_in_on_the_first_release(&db).await;
	let applied = db.migrate(migrations).await.unwrap();
	assert_eq!(applied.len(), migrations.len() - 1);
	let auth = Auth::builder(&db, Keys::single("upgrade", [9; 32]))
		.mailer(Mailbox::new())
		.build()
		.unwrap();
	assert_eq!(
		auth.resolve(&token).await.unwrap().unwrap().account.uuid(),
		account.uuid()
	);

	let mut log = db
		.system("test: upgrade capture")
		.change_log(None)
		.await
		.unwrap();
	auth.sign_out(&token, &RequestInfo::default())
		.await
		.unwrap();
	let LogEntry::Commit(commit) = tokio::time::timeout(Duration::from_secs(5), log.next())
		.await
		.unwrap()
		.unwrap()
	else {
		panic!("the upgraded session write must be captured");
	};
	let session = commit
		.changes
		.iter()
		.find(|change| {
			change.table.namespace.as_deref() == Some("auth") && change.table.name == "sessions"
		})
		.expect("session capture is installed");

	for image in session.old.iter().chain(session.new.iter()) {
		assert!(!image.contains_key("token_hash"));
		assert!(!image.contains_key("refresh_hash"));
		assert!(!image.contains_key("previous_refresh_hash"));
	}
}

#[tokio::test]
async fn sqlite_keeps_existing_sessions_when_enabling_live_auth() {
	let db = Db::connect("sqlite::memory:").await.unwrap();
	upgrade(db, huddle_db::MIGRATIONS).await;
}

#[tokio::test]
async fn postgres_keeps_existing_sessions_when_enabling_live_auth() {
	let Some(cluster) = PostgresCluster::start() else {
		return;
	};
	let db = Db::connect(&cluster.database()).await.unwrap();
	upgrade(db, huddle_db::POSTGRES_MIGRATIONS).await;
}
