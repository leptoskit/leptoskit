//! Exercise the clap entry point and real child processes with fixture-only
//! inputs. No ambient credentials, network access or transaction signing.

use std::os::unix::fs::PermissionsExt as _;

use clap::Parser as _;
use ring::signature::Ed25519KeyPair;
use ring::signature::KeyPair as _;
use tempfile::TempDir;

use super::*;
use crate::cli::Cli;
use crate::cli::Command as CliCommand;
use crate::extension::zip::archive;
use crate::publish::PublishCommand;
use crate::publish::Secret;

const RUNTIME: &str = "assets/codepush.json";
const DISABLED: &[u8] = br#"{"enabled":false}"#;
const APPROVALS: &[&str] = &[
	"--first-listing-confirmed",
	"--kyb-confirmed",
	"--wallet-funded",
	"--spend-approved",
	"--app-nft-confirmed",
	"--release-approved",
	"--public-on-approval-confirmed",
];

fn wallet(seed: u8) -> (String, Secret) {
	let key = Ed25519KeyPair::from_seed_unchecked(&[seed; 32]).unwrap();
	let public = key.public_key().as_ref();
	let bytes = [&[seed; 32][..], public].concat();
	(
		base58::encode(public),
		Secret::new(serde_json::to_string(&bytes).unwrap()),
	)
}

fn script(path: &Path, body: &str) {
	fs::write(path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
	fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

struct Fixture {
	root: TempDir,
	config: LeptoskitConfig,
	args: Vec<String>,
}

impl Fixture {
	fn new(package: &str, outcome: &str) -> Self {
		let root = tempfile::tempdir().unwrap();
		let path = root.path();
		let mut config = LeptoskitConfig::default();
		config.native.package_id = package.into();
		config.app.version = "1.2.3".parse().unwrap();
		config.codepush.enabled = false;
		let apk = path.join("signed.apk");
		let bytes = archive(&[
			("AndroidManifest.xml".into(), b"fixture".to_vec()),
			(RUNTIME.into(), DISABLED.to_vec()),
		])
		.unwrap();

		fs::write(&apk, &bytes).unwrap();
		let sha = hex::encode(Sha256::digest(&bytes));
		let cert = "a".repeat(64);
		let mint = base58::encode(&[3; 32]);
		let publisher = wallet(4).0;
		script(
			&path.join("apksigner"),
			&format!(
				r#"
[ "$*" = "verify --verbose --print-certs release.apk" ]
echo 'Signer #1 certificate SHA-256 digest: {cert}'"#
			),
		);
		script(
			&path.join("aapt"),
			&format!(
				r#"
[ "$*" = "dump badging release.apk" ]
echo "package: name='{package}' versionCode='42' versionName='1.2.3' platformBuildVersionName='16'"
echo "native-code: 'arm64-v8a'""#
			),
		);
		let state = path.join("state");
		fs::create_dir(&state).unwrap();
		fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
		let binary = path.join("publisher");
		let expected = format!(
			r#"{{"package":"{package}","version_name":"1.2.3","version_code":42,"apk_sha256":"{sha}","certificate_sha256":"{cert}","app_mint":"{mint}","publisher":"{publisher}"}}"#
		);
		script(
			&binary,
			&PUBLISHER
				.replace("@EXPECT@", &expected)
				.replace("@MINT@", &mint)
				.replace("@RELEASE@", &base58::encode(&[9; 32]))
				.replace("@SIGNATURE@", &base58::encode(&[5; 64]))
				.replace("@OUTCOME@", outcome),
		);
		let hash = hex::encode(Sha256::digest(fs::read(&binary).unwrap()));
		let args = [
			"lk",
			"publish",
			"solana-artifact",
			"--artifact",
			apk.to_str().unwrap(),
			"--package",
			package,
			"--version-name",
			"1.2.3",
			"--version-code",
			"42",
			"--sha256",
			&sha,
			"--certificate-sha256",
			&cert,
			"--play-upload-sha256",
			&"b".repeat(64),
			"--play-app-signing-sha256",
			&"c".repeat(64),
			"--app-mint",
			&mint,
			"--publisher",
			&publisher,
			"--whats-new",
			"Approved notes",
			"--state-dir",
			state.to_str().unwrap(),
			"--publisher-bin",
			binary.to_str().unwrap(),
			"--publisher-sha256",
			&hash,
			"--publisher-version",
			"0.1.5",
			"--publisher-revision",
			"4dea5e9f7c72e028e1b609fb17b89223163dbb4d",
		]
		.map(str::to_owned)
		.to_vec();

		Self { root, config, args }
	}

	fn delivery(&self, mode: &[&str]) -> Box<Delivery> {
		let cli = Cli::try_parse_from(
			self.args
				.iter()
				.map(String::as_str)
				.chain(mode.iter().copied())
				.chain(APPROVALS.iter().copied()),
		)
		.unwrap();
		let CliCommand::Publish {
			command: Some(PublishCommand::SolanaArtifact(d)),
			..
		} = cli.command
		else {
			panic!("wrong publish command");
		};
		d
	}

	fn run(&self, delivery: &Delivery) -> Result<()> {
		let private = tempfile::tempdir()?;
		delivery.verify(
			&self.config,
			self.root.path(),
			private.path(),
			self.root.path().as_os_str(),
		)?;

		if !delivery.preflight {
			delivery.publish(private.path(), || {
				Ok((Secret::new("test-api-key".into()), wallet(4).1))
			})?;
		}

		Ok(())
	}

	fn claim(&self) -> PathBuf {
		fs::read_dir(self.root.path().join("state"))
			.unwrap()
			.next()
			.unwrap()
			.unwrap()
			.path()
	}

	fn calls(&self) -> String {
		fs::read_to_string(self.claim().join("calls")).unwrap()
	}
}

const PUBLISHER: &str = r#"
case "$1:@OUTCOME@" in
  --version:old-version) echo 'solana-kit-publisher 0.1.4'; exit 0 ;;
  --help:no-expectation) echo '    --api-key-stdin'; exit 0 ;;
esac
case "$1" in
  --version) echo 'solana-kit-publisher 0.1.5'; exit 0 ;;
  --help) echo '    --expect-release <FILE>   Require matching release JSON and funding on publish or resume'; exit 0 ;;
esac
[ -z "${HOME:-}${DAPP_STORE_API_KEY:-}${LEPTOSKIT_PUBLISH_SOLANA_KEYPAIR:-}${DAPP_STORE_PORTAL_URL:-}" ]
[ -f claim ] && [ ! -e resumable ] && [ ! -e submitted ] || exit 27
[ "$(/bin/cat)" = test-api-key ]
cp=.solana-kit-publisher/checkpoint.json
strict=.solana-kit-publisher/strict.json
key=$(/bin/cat claim)
if [ "$1" = resume ]; then
  echo resume >> calls
  [ "$2" = --session-id ] && [ "$3" = session ] && [ -s "$cp" ] && [ -s "$strict" ] || exit 28
  shift 3
  mode=success
else
  echo new >> calls
  [ "$1" = --apk-file ] && /usr/bin/cmp -s "$2" ../../signed.apk || exit 29
  [ "$3" = --whats-new ] && [ "$4" = 'Approved notes' ] || exit 30
  [ "$5" = --idempotency-key ] && [ "$6" = "$key" ] || exit 31
  [ ! -e "$cp" ] && [ ! -e "$strict" ] || exit 35
  shift 6
  mode=@OUTCOME@
fi
[ "$#" = 5 ] && [ "$1" = --expect-release ] && [ "$(/bin/cat "$2")" = '@EXPECT@' ] || exit 32
[ "$3" = --keypair ] && [ -s "$4" ] && [ "$5" = --api-key-stdin ] || exit 33
case "$(/bin/ls -l "$4")" in -rw-------*) ;; *) exit 34 ;; esac
case "$mode" in
  missing) exit 1 ;;
  pending-mint) pending='"SubmitTransaction"' ;;
  pending-store) pending='"SubmitStore"' ;;
  wrong) key=other; pending=null ;;
  *) pending=null ;;
esac
/bin/cat > "$cp" <<JSON
{"version":1,"input_hash":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
"idempotency_key":"$key","ingestion_id":"ingestion","release_id":"release","publication_id":"session",
"metadata_uri":"https://fixture.invalid/meta.json","updated_on":"2026-01-01T00:00:00Z",
"pending":$pending,"pending_upload":null,"deleted":false,"preserved_submitted":false,
"uploads":[{"hash":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
"mime":"application/json","extension":"json","public_url":"https://fixture.invalid/meta.json"}]}
JSON
stage=Submitted
submitted=true
sig=null
session=session
case "$mode" in
  interrupt|wrong) stage=PreparedForMint; submitted=false ;;
  paid|pending-mint) stage=MintSubmitted; submitted=false; sig='"@SIGNATURE@"' ;;
  verification) stage=VerificationSubmitted; submitted=false; sig='"@SIGNATURE@"' ;;
  pending-store|lost|unconfirmed) submitted=false ;;
  wrong-session) session=other ;;
  no-strict) exit 0 ;;
esac
echo '{"expected":@EXPECT@,"release_id":"release","publication_id":"'"$session"'","minimum_stage":"'"$stage"'","submitted":'"$submitted"',"mint":"@RELEASE@","signature":'"$sig"'}' > "$strict"
case "$mode" in
  interrupt|wrong) echo 'Error: release mint preparation failed: test-api-key' >&2; exit 1 ;;
  pending-mint) echo 'Error: release mint submission failed: test-api-key' >&2; exit 1 ;;
  paid) echo 'Error: publication refresh failed: test-api-key' >&2; exit 1 ;;
  verification) echo 'Error: publication did not advance to the next stage' >&2; exit 1 ;;
  pending-store|lost) echo 'Error: store submission failed: test-api-key' >&2; exit 1 ;;
  signal) kill -TERM $$ ;;
  malformed) echo 'This app is now in review.'; exit 0 ;;
  help) echo 'solana-kit-publisher 0.1.5'; exit 0 ;;
esac
echo 'This app is now in review.'
echo 'Release mint address: @RELEASE@'
echo 'Collection mint address: @MINT@'
if [ "$mode" != no-ticket ]; then echo 'Ticket ID: 123'; fi
"#;

#[test]
fn both_pilots_verify_offline_submit_once_and_close_the_claim() {
	for package in ["dev.leptoskit.quant", "com.openbudget.app"] {
		let f = Fixture::new(package, "success");
		f.run(&f.delivery(&["--preflight"])).unwrap();
		assert_eq!(
			fs::read_dir(f.root.path().join("state")).unwrap().count(),
			0
		);
		let mut d = f.delivery(&["--submit"]);
		f.run(&d).unwrap();
		assert!(f.claim().join("submitted").is_file());
		assert!(f.run(&d).is_err());

		d.resume = true;
		assert!(f.run(&d).is_err());
		assert_eq!(f.calls(), "new\n");
	}
}

#[test]
fn resume_consumes_only_the_original_acknowledged_checkpoint() {
	let f = Fixture::new("dev.leptoskit.quant", "interrupt");
	let mut d = f.delivery(&["--submit", "--resume"]);
	assert!(f.run(&d).is_err());
	d.resume = false;
	let error = f.run(&d).unwrap_err().to_string();
	assert!(error.contains("--resume"), "{error}");
	assert!(!error.contains("test-api-key"));
	assert!(f.run(&d).is_err());

	d.resume = true;
	d.whats_new.push('!');
	assert!(f.run(&d).is_err());
	d.whats_new.pop();
	let checkpoint = f.claim().join(".solana-kit-publisher/checkpoint.json");
	let saved = fs::read_to_string(&checkpoint).unwrap();
	fs::write(&checkpoint, saved.replace("session", "swapped")).unwrap();
	assert!(f.run(&d).is_err());

	fs::write(&checkpoint, saved).unwrap();
	f.run(&d).unwrap();
	assert!(f.run(&d).is_err());
	assert_eq!(f.calls(), "new\nresume\n");
}

#[test]
fn uncertain_or_malformed_results_permanently_block_replay() {
	for outcome in [
		"missing",
		"pending-mint",
		"wrong-session",
		"no-strict",
		"unconfirmed",
		"pending-store",
		"wrong",
		"lost",
		"signal",
		"malformed",
		"help",
	] {
		let f = Fixture::new("com.openbudget.app", outcome);
		let mut d = f.delivery(&["--submit"]);
		let error = f.run(&d).unwrap_err();
		assert!(!format!("{error:#}").contains("test-api-key"));
		assert!(f.run(&d).is_err(), "{outcome}");
		d.resume = true;
		assert!(f.run(&d).is_err(), "{outcome}");
		assert_eq!(f.calls(), "new\n", "{outcome}");
	}
}

#[test]
fn every_approval_and_explicit_mode_is_required() {
	let f = Fixture::new("dev.leptoskit.quant", "success");
	let parse = |extra: &[&str]| {
		Cli::try_parse_from(
			f.args
				.iter()
				.map(String::as_str)
				.chain(extra.iter().copied()),
		)
	};
	assert!(parse(&[]).is_err());
	assert!(parse(&["--resume", "--preflight"]).is_err());
	assert!(parse(&["--submit", "--preflight"]).is_err());

	for omit in APPROVALS {
		let mut flags = APPROVALS.to_vec();

		flags.retain(|flag| flag != omit);
		flags.push("--submit");
		assert!(parse(&flags).is_err(), "{omit}");
	}
}

#[test]
fn wrong_artifact_identity_and_enabled_codepush_are_refused() {
	let mut f = Fixture::new("dev.leptoskit.quant", "success");
	let delivery = || f.delivery(&["--preflight"]);
	for edit in [
		|d: &mut Delivery| d.release.apk_sha256 = "0".repeat(64),
		|d: &mut Delivery| d.release.certificate_sha256 = "1".repeat(64),
		|d: &mut Delivery| d.release.package.push('x'),
		|d: &mut Delivery| d.release.version_name.push('1'),
		|d: &mut Delivery| d.release.version_code += 1,
		|d: &mut Delivery| {
			d.play_upload_sha256
				.clone_from(&d.release.certificate_sha256);
		},
		|d: &mut Delivery| {
			d.play_app_signing_sha256
				.clone_from(&d.release.certificate_sha256);
		},
		|d: &mut Delivery| d.release.app_mint.clone_from(&d.release.publisher),
		|d: &mut Delivery| d.whats_new = "--help".into(),
		|d: &mut Delivery| d.whats_new = "--version".into(),
	] {
		let mut d = delivery();
		edit(&mut d);
		assert!(f.run(&d).is_err());
	}
	let d = delivery();
	f.config.codepush.enabled = true;
	assert!(f.run(&d).is_err());
}

#[test]
fn apk_runtime_must_be_unique_bounded_and_unambiguous() {
	let f = Fixture::new("dev.leptoskit.quant", "success");
	let mut d = f.delivery(&["--preflight"]);
	let mut reject = |bytes: &[u8]| {
		fs::write(&d.artifact, bytes).unwrap();
		d.release.apk_sha256 = hex::encode(Sha256::digest(bytes));
		let error = f.run(&d).unwrap_err();
		assert!(
			format!("{error:#}").contains("checking assets/codepush.json"),
			"{error:#}"
		);
	};
	reject(b"not an APK");
	reject(&archive(&[]).unwrap());
	for json in [
		"{",
		"{}",
		"[false]",
		r#"{"enabled":true}"#,
		r#"{"enabled":true,"enabled":false}"#,
	] {
		reject(&archive(&[(RUNTIME.into(), json.as_bytes().to_vec())]).unwrap());
	}
	let large = serde_json::json!({"enabled":false,"app":"a".repeat(1024 * 1024)});
	reject(&archive(&[(RUNTIME.into(), large.to_string().into_bytes())]).unwrap());

	let valid = (RUNTIME.to_owned(), DISABLED.to_vec());
	for name in [
		RUNTIME,
		"base/assets/codepush.json",
		"assets/CodePush.json",
		"assets/../assets/codepush.json",
		"assets//codepush.json",
		"assets/./codepush.json",
		r"assets\codepush.json",
		"/assets/codepush.json",
		"assets/codepush.json\0extra",
		"../unrelated",
	] {
		reject(&archive(&[valid.clone(), (name.into(), DISABLED.to_vec())]).unwrap());
	}
	reject(&archive(&[("base/assets/codepush.json".into(), DISABLED.to_vec())]).unwrap());
	let mut mismatched = archive(&[valid]).unwrap();
	mismatched[30] = b'x';
	reject(&mismatched);
}

fn reject_before_credentials(delivery: &Delivery, reason: &str) {
	let private = tempfile::tempdir().unwrap();
	let error = delivery
		.publish(private.path(), || panic!("read credentials"))
		.unwrap_err();
	assert!(error.to_string().contains(reason), "{error:#}");
}

#[test]
fn only_the_merged_publisher_and_protected_digest_pass_before_credentials() {
	let fixture = Fixture::new("com.openbudget.app", "success");
	let submission = || fixture.delivery(&["--submit"]);

	for revision in [
		"2977036488b01c8cbf6d681e81b3ae9d88edcc51",
		"38ea82d97df5d392b3e5a8b75e465aed2dbfcbee",
		"4dea5e9f7",
		"main",
	] {
		let mut delivery = submission();
		delivery.publisher_revision = Some(revision.into());
		reject_before_credentials(&delivery, "unapproved publisher");
	}

	let mut delivery = submission();
	delivery.publisher_version = Some("0.1.4".into());
	reject_before_credentials(&delivery, "unapproved publisher");

	let mut delivery = submission();
	delivery.publisher_sha256 = Some("1".repeat(64));
	reject_before_credentials(&delivery, "SHA-256 mismatch");
	delivery.publisher_sha256 = None;
	reject_before_credentials(&delivery, "missing publisher digest");

	for (outcome, reason) in [
		("old-version", "unexpected solana-kit-publisher version"),
		("no-expectation", "publisher lacks --expect-release"),
	] {
		let binary = Fixture::new("com.openbudget.app", outcome);
		reject_before_credentials(&binary.delivery(&["--submit"]), reason);
	}
}

#[test]
fn missing_approvals_stop_both_publication_paths_before_credentials() {
	let fixture = Fixture::new("com.openbudget.app", "success");

	for omit in [
		|d: &mut Delivery| d.first_listing_confirmed = false,
		|d: &mut Delivery| d.kyb_confirmed = false,
		|d: &mut Delivery| d.wallet_funded = false,
		|d: &mut Delivery| d.spend_approved = false,
		|d: &mut Delivery| d.app_nft_confirmed = false,
		|d: &mut Delivery| d.release_approved = false,
		|d: &mut Delivery| d.public_on_approval_confirmed = false,
	] {
		let mut delivery = fixture.delivery(&["--submit"]);
		omit(&mut delivery);
		reject_before_credentials(&delivery, "missing explicit Solana review approvals");
		delivery.resume = true;
		reject_before_credentials(&delivery, "missing explicit Solana review approvals");
	}
}

#[test]
fn wallet_identity_and_private_state_precede_any_claim() {
	let f = Fixture::new("com.openbudget.app", "success");
	let mut d = f.delivery(&["--submit"]);
	d.release.publisher = wallet(6).0;
	assert!(f.run(&d).unwrap_err().to_string().contains("wallet"));

	let state = f.root.path().join("state");
	fs::set_permissions(&state, fs::Permissions::from_mode(0o755)).unwrap();
	assert!(f.run(&f.delivery(&["--submit"])).is_err());
	assert_eq!(fs::read_dir(state).unwrap().count(), 0);
}

#[test]
fn strict_paid_progress_is_bound_to_both_files_and_ticket_is_optional() {
	let f = Fixture::new("com.openbudget.app", "paid");
	let mut d = f.delivery(&["--submit"]);
	assert!(f.run(&d).unwrap_err().to_string().contains("--resume"));
	d.resume = true;

	for name in ["checkpoint.json", "strict.json"] {
		let path = f.claim().join(".solana-kit-publisher").join(name);
		let saved = fs::read_to_string(&path).unwrap();
		fs::remove_file(&path).unwrap();

		assert!(f.run(&d).is_err());
		fs::write(&path, saved.replace("session", "mismatch")).unwrap();
		assert!(f.run(&d).is_err());
		fs::write(&path, saved).unwrap();
	}

	f.run(&d).unwrap();
	assert_eq!(f.calls(), "new\nresume\n");
	let f = Fixture::new("com.openbudget.app", "verification");
	assert!(
		f.run(&f.delivery(&["--submit"]))
			.unwrap_err()
			.to_string()
			.contains("--resume")
	);
	f.run(&f.delivery(&["--submit", "--resume"])).unwrap();
	assert_eq!(f.calls(), "new\nresume\n");

	let f = Fixture::new("com.openbudget.app", "no-ticket");
	f.run(&f.delivery(&["--submit"])).unwrap();
}
