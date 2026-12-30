//! Logos and profile pictures, run on SQLite (`control.rs`) and Postgres
//! (`postgres.rs`): setting, replacing and removing them, how they're
//! served, what refuses one, and what happens to one when what it belongs
//! to goes, moves, or stops being someone's own.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use leptoskit_cloud::tables::AuditEvent;
use serde_json::Value;
use serde_json::json;

use super::Answer;
use super::App;
use super::As;

/// A clear square `side` pixels across, as a real PNG.
fn png(side: u32) -> Vec<u8> {
	fn chunk(kind: &[u8], data: &[u8]) -> Vec<u8> {
		let mut bytes = u32::try_from(data.len())
			.expect("small")
			.to_be_bytes()
			.to_vec();
		bytes.extend(kind);
		bytes.extend(data);
		bytes.extend(crc(kind, data).to_be_bytes());
		bytes
	}

	let mut header = side.to_be_bytes().to_vec();
	header.extend(side.to_be_bytes());
	header.extend([8, 6, 0, 0, 0]);
	// Its header and its end, no pixels: the server checks the signature
	// and the header, and nothing here draws it.
	let mut bytes = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
	bytes.extend(chunk(b"IHDR", &header));
	bytes.extend(chunk(b"IEND", &[]));
	bytes
}

/// CRC-32 of a chunk's type and data, as PNG checks it.
fn crc(kind: &[u8], data: &[u8]) -> u32 {
	let mut crc = 0xffff_ffff_u32;

	for byte in kind.iter().chain(data) {
		crc ^= u32::from(*byte);

		for _ in 0..8 {
			crc = if crc & 1 == 1 {
				(crc >> 1) ^ 0xedb8_8320
			} else {
				crc >> 1
			};
		}
	}

	!crc
}

/// `bytes` in base64.
fn encoded(bytes: &[u8]) -> String {
	BASE64.encode(bytes)
}

/// Sets `organization`'s logo.
async fn set_organization(app: &App, caller: As<'_>, organization: &str, png: &[u8]) -> Answer {
	app.call(
		"set_organization_picture",
		json!({ "organization": organization, "png": encoded(png) }),
		caller,
	)
	.await
}

/// Sets `project`'s logo.
async fn set_project(
	app: &App,
	caller: As<'_>,
	organization: &str,
	project: &str,
	png: &[u8],
) -> Answer {
	app.call(
		"set_project_picture",
		json!({ "organization": organization, "project": project, "png": encoded(png) }),
		caller,
	)
	.await
}

/// The picture an answer names.
fn picture(answer: &Value) -> String {
	answer["picture"]
		.as_str()
		.unwrap_or_else(|| panic!("a picture: {answer}"))
		.to_owned()
}

/// `GET address`: its status, its headers, and its body.
async fn fetch(app: &App, address: &str) -> (u16, reqwest::header::HeaderMap, Vec<u8>) {
	let response = reqwest::Client::new()
		.get(format!("{}{address}", app.origin))
		.send()
		.await
		.expect("the control plane answers");
	let status = response.status().as_u16();
	let headers = response.headers().clone();
	(
		status,
		headers,
		response.bytes().await.expect("a body").to_vec(),
	)
}

/// `address` answers with `png`, and with headers that keep it a picture:
/// never sniffed as something else, never run, kept for good.
async fn served_as_a_picture(app: &App, address: &str, png: &[u8]) {
	let (status, headers, body) = fetch(app, address).await;
	assert_eq!(status, 200);
	assert_eq!(body, png);
	assert_eq!(headers["content-type"], "image/png");
	assert_eq!(headers["x-content-type-options"], "nosniff");
	assert_eq!(
		headers["content-security-policy"],
		"default-src 'none'; sandbox"
	);
	assert_eq!(
		headers["cache-control"],
		"private, max-age=31536000, immutable"
	);
}

/// The organisation `slug` in `whoami`, as `caller` sees it.
async fn seen(app: &App, caller: As<'_>, slug: &str) -> Value {
	let me = app
		.call("whoami", json!({}), caller)
		.await
		.expect(200)
		.json();
	me["organizations"]
		.as_array()
		.expect("organisations")
		.iter()
		.find(|organization| organization["slug"] == slug)
		.unwrap_or_else(|| panic!("{slug} in {me}"))
		.clone()
}

/// The audit log's actions about pictures, oldest first.
async fn audited(app: &App) -> Vec<String> {
	AuditEvent::query()
		.order_by(|row| row.created_at.asc())
		.all(&app.system())
		.await
		.expect("the audit log")
		.into_iter()
		.map(|event| event.action)
		.filter(|action| action.contains("picture"))
		.collect()
}

/// An organisation's logo is served at its own address with headers that
/// keep it a picture; replacing it gives a new address and the old one
/// stops answering; a project's logo shows in its list and its page, and
/// goes when it's removed; a member's picture is their own organisation's.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn pictures_are_set_replaced_and_served(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	app.call(
		"create_organization",
		json!({ "slug": "acme", "name": "Acme" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	app.project(As::Session(&ana), "acme", "web").await;
	assert_eq!(
		seen(app, As::Session(&ana), "acme").await.get("picture"),
		None
	);

	let first = png(32);
	let set = set_organization(app, As::Session(&ana), "acme", &first).await;
	let old = picture(&set.expect(200).json());
	assert!(old.starts_with("/_leptoskit/picture/"), "{old}");
	assert_eq!(picture(&seen(app, As::Session(&ana), "acme").await), old);

	served_as_a_picture(app, &old, &first).await;

	// A new one has a new address, and the old one is gone.
	let second = png(64);
	let new = picture(
		&set_organization(app, As::Session(&ana), "acme", &second)
			.await
			.expect(200)
			.json(),
	);
	assert_ne!(new, old);
	assert_eq!(fetch(app, &old).await.0, 404);
	assert_eq!(fetch(app, &new).await.2, second);

	// A project's.
	let logo = picture(
		&set_project(app, As::Session(&ana), "acme", "web", &first)
			.await
			.expect(200)
			.json(),
	);
	let listed = app
		.call(
			"projects",
			json!({ "organization": "acme" }),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(picture(&listed[0]), logo);
	let detail = app
		.call(
			"project",
			json!({ "organization": "acme", "project": "web" }),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(picture(&detail["project"]), logo);

	let removed = app
		.call(
			"remove_project_picture",
			json!({ "organization": "acme", "project": "web" }),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(removed.get("picture"), None);
	assert_eq!(fetch(app, &logo).await.0, 404);
	let listed = app
		.call(
			"projects",
			json!({ "organization": "acme" }),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(listed[0].get("picture"), None);
	// Removing what isn't there changes nothing, and isn't logged.
	app.call(
		"remove_project_picture",
		json!({ "organization": "acme", "project": "web" }),
		As::Session(&ana),
	)
	.await
	.expect(200);

	// Bob's picture is his own organisation's logo, and the members of
	// Acme show it beside him.
	let bob = app
		.join(As::Session(&ana), "acme", "bob@example.com", "developer")
		.await;
	let bobs_own = app.personal(As::Session(&bob)).await;
	let face = picture(
		&set_organization(app, As::Session(&bob), &bobs_own, &first)
			.await
			.expect(200)
			.json(),
	);
	let members = app
		.call(
			"members",
			json!({ "organization": "acme" }),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	let members = members.as_array().expect("members");
	let bobs = members
		.iter()
		.find(|member| member["email"] == "bob@example.com")
		.expect("bob");
	let anas = members
		.iter()
		.find(|member| member["email"] == "ana@example.com")
		.expect("ana");
	assert_eq!(picture(bobs), face);
	assert_eq!(anas.get("picture"), None);

	// A developer changes a project's logo; an admin isn't an owner, and
	// doesn't change the organisation's.
	set_project(app, As::Session(&bob), "acme", "web", &first)
		.await
		.expect(200);
	let carol = app
		.join(As::Session(&ana), "acme", "carol@example.com", "admin")
		.await;
	set_organization(app, As::Session(&carol), "acme", &first)
		.await
		.refused(403, "insufficient_role");

	// Anything but a picture's address is nothing.
	assert_eq!(fetch(app, "/_leptoskit/picture/not-an-id").await.0, 404);
	assert_eq!(
		fetch(
			app,
			"/_leptoskit/picture/00000000-0000-7000-8000-000000000000"
		)
		.await
		.0,
		404
	);

	assert_eq!(
		audited(app).await,
		[
			"organization.picture.set",
			"organization.picture.set",
			"project.picture.set",
			"project.picture.remove",
			"organization.picture.set",
			"project.picture.set",
		]
	);
}

/// Only a square PNG of 32 to 512 pixels a side, of at most 256 KiB, is
/// kept: everything else is refused, saying why, and nothing changes.
pub async fn every_refused_picture_says_why(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let own = app.personal(As::Session(&ana)).await;
	let refuse = async |png: String, says: &str| {
		let answer = app
			.call(
				"set_organization_picture",
				json!({ "organization": own, "png": png }),
				As::Session(&ana),
			)
			.await;
		answer.refused(400, "invalid_picture");
		assert!(answer.message().contains(says), "{says}: {}", answer.text);
	};

	refuse("not base64!".to_owned(), "isn't base64").await;
	refuse(
		encoded(b"<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\"/>"),
		"is a PNG",
	)
	.await;
	refuse(
		encoded(&[0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F']),
		"is a PNG",
	)
	.await;

	let mut oblong = png(64);
	oblong[20..24].copy_from_slice(&32_u32.to_be_bytes());
	refuse(encoded(&oblong), "is square, and this is 64×32").await;
	refuse(encoded(&png(16)), "32 to 512 pixels a side, and this is 16").await;
	refuse(
		encoded(&png(1024)),
		"32 to 512 pixels a side, and this is 1024",
	)
	.await;

	let mut heavy = png(256);
	heavy.resize(256 * 1024 + 1, 0);
	refuse(encoded(&heavy), "at most 256 KiB").await;

	// More than any picture's base64 never reaches the operation.
	let answer = app
		.call(
			"set_organization_picture",
			json!({ "organization": own, "png": "A".repeat(500 * 1024) }),
			As::Session(&ana),
		)
		.await;
	assert_eq!(answer.status, 413, "{}", answer.text);

	assert_eq!(
		seen(app, As::Session(&ana), &own).await.get("picture"),
		None
	);
	assert!(audited(app).await.is_empty());
}

/// A project's logo goes with the project, and moves with it; an
/// organisation's goes with the organisation.
pub async fn pictures_go_with_what_they_belong_to(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	for slug in ["acme", "beta"] {
		app.call(
			"create_organization",
			json!({ "slug": slug, "name": slug }),
			As::Session(&ana),
		)
		.await
		.expect(200);
	}
	app.project(As::Session(&ana), "acme", "web").await;
	app.project(As::Session(&ana), "acme", "shop").await;
	let web = picture(
		&set_project(app, As::Session(&ana), "acme", "web", &png(32))
			.await
			.expect(200)
			.json(),
	);
	let shop = picture(
		&set_project(app, As::Session(&ana), "acme", "shop", &png(32))
			.await
			.expect(200)
			.json(),
	);
	let beta = picture(
		&set_organization(app, As::Session(&ana), "beta", &png(32))
			.await
			.expect(200)
			.json(),
	);

	// Moving it keeps its logo.
	let moved = app
		.call(
			"transfer_project",
			json!({ "organization": "acme", "project": "web", "to": "beta", "confirm": "web" }),
			As::Session(&ana),
		)
		.await
		.expect(200)
		.json();
	assert_eq!(picture(&moved["project"]), web);
	assert_eq!(fetch(app, &web).await.0, 200);

	// Deleting it takes its logo.
	app.call(
		"delete_project",
		json!({ "organization": "acme", "project": "shop", "confirm": "shop" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	assert_eq!(fetch(app, &shop).await.0, 404);

	// And an organisation's goes with it, the logos of its projects too.
	app.call(
		"delete_project",
		json!({ "organization": "beta", "project": "web", "confirm": "web" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	let beta_id = super::org(&app.system(), "beta").await.id;
	leptoskit_auth::organization_rows(&app.system())
		.delete(beta_id)
		.await
		.expect("deleted");
	assert_eq!(fetch(app, &beta).await.0, 404);
}

/// When someone's own organisation carries on as a team's after they
/// leave it (their account deleted, with others in it), their face doesn't
/// stay on as its logo.
pub async fn a_persons_picture_leaves_with_them(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	let own = app.personal(As::Session(&ana)).await;
	let bob = app
		.join(As::Session(&ana), &own, "bob@example.com", "admin")
		.await;
	let bobs_account = app.account(As::Session(&bob)).await;
	app.call(
		"set_member_role",
		json!({ "organization": own, "account": bobs_account, "role": "owner" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	let face = picture(
		&set_organization(app, As::Session(&ana), &own, &png(32))
			.await
			.expect(200)
			.json(),
	);

	app.post_json("/auth/account/delete", json!({}), As::Session(&ana))
		.await
		.expect(204);

	let kept = seen(app, As::Session(&bob), &own).await;
	assert_eq!(kept["personal"], false);
	assert_eq!(kept.get("picture"), None);
	assert_eq!(fetch(app, &face).await.0, 404);
	assert_eq!(
		audited(app).await,
		["organization.picture.set", "organization.picture.remove"]
	);
}

/// A deploy's offer of `project`'s logo.
async fn suggest(app: &App, caller: As<'_>, project: &str, png: &[u8]) -> Answer {
	app.call(
		"suggest_project_picture",
		json!({ "organization": "acme", "project": project, "png": encoded(png) }),
		caller,
	)
	.await
}

/// Whether the project `slug` remembers that its logo was taken away.
async fn remembers_a_removal(app: &App, slug: &str) -> bool {
	leptoskit_cloud::tables::Project::query()
		.filter(|row| row.slug.eq(slug))
		.one(&app.system())
		.await
		.expect("the project")
		.picture_removed
}

/// A deploy's logo is kept only by a project that has none and whose logo
/// nobody took away: it never replaces one, two at once leave one, and
/// after a removal it is kept again only once someone gave the project a
/// logo themselves (and that went another way). A deploy token offers it,
/// and anything `set_project_picture` refuses is refused.
#[expect(
	clippy::cognitive_complexity,
	reason = "a scenario is one story, read top to bottom; its asserts are what count"
)]
pub async fn a_deploy_offers_a_logo_only_where_there_is_none(app: &App) {
	let ana = app.sign_in("ana@example.com").await;
	app.call(
		"create_organization",
		json!({ "slug": "acme", "name": "Acme" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	app.project(As::Session(&ana), "acme", "web").await;
	app.project(As::Session(&ana), "acme", "shop").await;
	let (deployer, _) = app
		.token(As::Session(&ana), "acme", &["deploy"], Some("web"))
		.await;

	// Refused as a logo is, and nothing changes.
	suggest(app, As::Bearer(&deployer), "web", &png(16))
		.await
		.refused(400, "invalid_picture");

	// A project without one keeps it.
	let icon = png(64);
	let used = suggest(app, As::Bearer(&deployer), "web", &icon)
		.await
		.expect(200)
		.json();
	assert_eq!(used["used"], true);
	let logo = picture(&used["project"]);
	served_as_a_picture(app, &logo, &icon).await;

	// One with a logo keeps its own, however it came.
	let again = suggest(app, As::Bearer(&deployer), "web", &png(128))
		.await
		.expect(200)
		.json();
	assert_eq!(again["used"], false);
	assert_eq!(picture(&again["project"]), logo);
	served_as_a_picture(app, &logo, &icon).await;
	let own = png(32);
	let set = picture(
		&set_project(app, As::Session(&ana), "acme", "web", &own)
			.await
			.expect(200)
			.json(),
	);
	let kept = suggest(app, As::Bearer(&deployer), "web", &icon)
		.await
		.expect(200)
		.json();
	assert_eq!(
		(kept["used"].clone(), picture(&kept["project"])),
		(json!(false), set.clone())
	);
	served_as_a_picture(app, &set, &own).await;

	// Taken away, it stays away.
	app.call(
		"remove_project_picture",
		json!({ "organization": "acme", "project": "web" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	assert!(remembers_a_removal(app, "web").await);
	let declined = suggest(app, As::Bearer(&deployer), "web", &icon)
		.await
		.expect(200)
		.json();
	assert_eq!(declined["used"], false);
	assert_eq!(declined["project"].get("picture"), None);

	// Until someone gives it one again.
	set_project(app, As::Session(&ana), "acme", "web", &own)
		.await
		.expect(200);
	assert!(!remembers_a_removal(app, "web").await);

	// Removing a logo that isn't there says the same.
	app.call(
		"remove_project_picture",
		json!({ "organization": "acme", "project": "shop" }),
		As::Session(&ana),
	)
	.await
	.expect(200);
	assert!(remembers_a_removal(app, "shop").await);
	assert_eq!(
		suggest(app, As::Session(&ana), "shop", &icon)
			.await
			.expect(200)
			.json()["used"],
		false
	);

	// Two deploys at once: one logo, the other's offer declined.
	app.project(As::Session(&ana), "acme", "blog").await;
	let (first, second) = (png(48), png(96));
	let (one, other) = tokio::join!(
		suggest(app, As::Session(&ana), "blog", &first),
		suggest(app, As::Session(&ana), "blog", &second),
	);
	let (one, other) = (one.expect(200).json(), other.expect(200).json());
	assert_ne!(one["used"], other["used"], "{one} {other}");
	let (winner, bytes) = if one["used"] == true {
		(&one, &first)
	} else {
		(&other, &second)
	};
	let address = picture(&winner["project"]);
	served_as_a_picture(app, &address, bytes).await;
	assert_eq!(picture(&one["project"]), picture(&other["project"]));

	assert_eq!(
		audited(app).await,
		[
			"project.picture.suggest",
			"project.picture.set",
			"project.picture.remove",
			"project.picture.set",
			"project.picture.suggest",
		]
	);
}
