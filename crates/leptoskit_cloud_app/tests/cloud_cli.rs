//! The first-party CLI against the real development control plane.
#![cfg(feature = "server")]

use leptoskit_cli::cloud::client::Client;
use leptoskit_cli::cloud::logo;
use leptoskit_cli::publish::secrets::Secret;
use leptoskit_cloud::account;
use leptoskit_cloud::projects;
use leptoskit_cloud::tokens;
use serde_json::json;
use tokio::io::AsyncBufReadExt as _;
use tokio::io::BufReader;

#[tokio::test(flavor = "multi_thread")]
async fn cloud_cli_login_project_and_api_token() {
	let directory = tempfile::tempdir().unwrap();
	let mut server = tokio::process::Command::new(env!("CARGO_BIN_EXE_leptoskit-cloud-control"))
		.env_clear()
		.env(
			"LEPTOSKIT_CLOUD_DATABASE_URL",
			format!("sqlite://{}", directory.path().join("cloud.db").display()),
		)
		.env("LEPTOSKIT_CLOUD_BIND", "127.0.0.1:0")
		.env("LEPTOSKIT_CLOUD_ALLOW_UNPRICED", "true")
		.args(["serve", "--dev"])
		.stdout(std::process::Stdio::piped())
		.stderr(std::process::Stdio::inherit())
		.kill_on_drop(true)
		.spawn()
		.unwrap();
	let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
	let line = tokio::time::timeout(std::time::Duration::from_secs(120), lines.next_line())
		.await
		.unwrap()
		.unwrap()
		.unwrap();
	let address = line
		.strip_prefix("listening on ")
		.unwrap()
		.split(' ')
		.next()
		.unwrap();
	let origin = format!("http://{address}");
	tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
	let http = reqwest::Client::builder().no_proxy().build().unwrap();
	let discovery = http
		.get(format!("{origin}/.well-known/leptoskit-cloud"))
		.send()
		.await
		.unwrap()
		.json::<serde_json::Value>()
		.await
		.unwrap();
	let oidc = http
		.get(format!("{origin}/.well-known/openid-configuration"))
		.send()
		.await
		.unwrap();
	let device = http
		.post(format!("{origin}/oauth/device_authorization"))
		.form(&[
			("client_id", discovery["cli_client_id"].as_str().unwrap()),
			("scope", discovery["scope"].as_str().unwrap()),
		])
		.send()
		.await
		.unwrap();
	assert_eq!(
		(oidc.status().as_u16(), device.status().as_u16()),
		(200, 200),
		"The real control plane must serve OIDC discovery and device authorization before CLI \
		 login can run"
	);
	let signed_in = http
		.post(format!("{origin}/auth/dev/sign-in"))
		.header("origin", &origin)
		.json(&json!({ "email": "cli@example.com" }))
		.send()
		.await
		.unwrap();
	assert!(signed_in.status().is_success());
	let cookie = signed_in.headers()["set-cookie"]
		.to_str()
		.unwrap()
		.split(';')
		.next()
		.unwrap()
		.to_owned();
	let credentials = directory.path().join("credentials");
	let (show, mut shown) = tokio::sync::mpsc::unbounded_channel();
	let login_origin = origin.clone();
	let login_credentials = credentials.clone();
	let login = tokio::task::spawn_blocking(move || {
		Client::new(&login_origin, &login_credentials, None)
			.unwrap()
			.login(false, |verification| {
				show.send(verification.code.clone()).unwrap();
				Ok(())
			})
			.unwrap_or_else(|error| {
				panic!(
					"login rejected: {error:#}; {:?}",
					error.downcast_ref::<leptoskit_cli::cloud::client::Rejected>()
				)
			});
	});
	let code = tokio::time::timeout(std::time::Duration::from_secs(30), shown.recv())
		.await
		.unwrap()
		.unwrap();
	let approved = http
		.post(format!("{origin}/oauth/device"))
		.header("origin", &origin)
		.header("cookie", cookie)
		.json(&json!({ "user_code": code, "approve": true }))
		.send()
		.await
		.unwrap();
	assert_eq!(approved.status().as_u16(), 204);
	login.await.unwrap();
	let runtime = tokio::runtime::Handle::current();
	tokio::task::spawn_blocking(move || {
		let client = Client::new(&origin, &credentials, None).unwrap();
		let me = client.whoami(account::Whoami {}).unwrap();
		assert_eq!(me.via, account::Via::Cli);
		let organization = me
			.organizations
			.into_iter()
			.find(|organization| organization.personal)
			.unwrap()
			.slug;
		let created = client
			.create_project(projects::CreateProject {
				organization: organization.clone(),
				slug: "cli-notes".into(),
				name: "CLI notes".into(),
				region: None,
				detected: projects::Detected::default(),
			})
			.unwrap();
		assert_eq!(created.project.slug, "cli-notes");
		let token = client
			.create_token(tokens::CreateToken {
				organization: organization.clone(),
				name: "cli-ci".into(),
				scopes: vec![leptoskit_cloud::access::TokenScope::Read],
				project: Some("cli-notes".into()),
				environment: None,
				expires_in_days: Some(30),
				expires_in_hours: None,
			})
			.unwrap();
		let ci = Client::new(&origin, &credentials, Some(Secret::new(token.value))).unwrap();
		assert_eq!(
			ci.whoami(account::Whoami {}).unwrap().via,
			account::Via::Token
		);

		the_icon_becomes_the_logo(&client, &origin, &credentials, &runtime, &http);
	})
	.await
	.unwrap();
}

/// A `deploy` token for the project `cli-notes`.
fn deployer(client: &Client, organization: &str) -> String {
	client
		.create_token(tokens::CreateToken {
			organization: organization.to_owned(),
			name: "cli-deploy".into(),
			scopes: vec![leptoskit_cloud::access::TokenScope::Deploy],
			project: Some("cli-notes".into()),
			environment: None,
			expires_in_days: Some(30),
			expires_in_hours: None,
		})
		.unwrap()
		.value
}

/// A deploy with a `deploy` token gives `cli-notes` the app's icon as its
/// logo once, and never after its owner, `client`, takes it away.
fn the_icon_becomes_the_logo(
	client: &Client,
	origin: &str,
	credentials: &std::path::Path,
	runtime: &tokio::runtime::Handle,
	http: &reqwest::Client,
) {
	let organization = &client
		.whoami(account::Whoami {})
		.unwrap()
		.organizations
		.into_iter()
		.find(|organization| organization.personal)
		.unwrap()
		.slug;
	let deployer = Client::new(
		origin,
		credentials,
		Some(Secret::new(deployer(client, organization))),
	)
	.unwrap();
	let fetch = |address: &str| {
		runtime.block_on(async {
			let picture = http.get(format!("{origin}{address}")).send().await.unwrap();
			(
				picture.status().as_u16(),
				picture.bytes().await.unwrap().to_vec(),
			)
		})
	};
	let app = tempfile::tempdir().unwrap();
	std::fs::write(
		app.path().join("leptoskit.toml"),
		"[app]\nname = \"notes\"\n",
	)
	.unwrap();
	std::fs::create_dir(app.path().join("assets")).unwrap();
	std::fs::write(
		app.path().join("assets/icon.svg"),
		r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 2 1"><rect width="2" height="1" fill="#2a6"/></svg>"##,
	)
	.unwrap();
	let config = leptoskit_config::LeptoskitConfig::load_from(app.path()).unwrap();
	let offer = || {
		logo::offer(
			&deployer,
			app.path(),
			app.path(),
			&config,
			organization,
			"cli-notes",
		)
	};
	let logo_of = || {
		client
			.project(projects::Project {
				organization: organization.to_owned(),
				slug: "cli-notes".into(),
			})
			.unwrap()
			.project
			.picture
	};

	assert_eq!(
		offer(),
		["Used assets/icon.svg as the project's logo. Change it in the project's settings."]
	);
	let address = logo_of().expect("a logo");
	assert_eq!(
		fetch(&address),
		(
			200,
			logo::find(app.path(), app.path(), &config)
				.logo
				.unwrap()
				.png
		)
	);

	assert!(offer().is_empty());
	assert_eq!(logo_of(), Some(address));
	client
		.remove_project_picture(projects::RemoveProjectPicture {
			organization: organization.to_owned(),
			project: "cli-notes".into(),
		})
		.unwrap();
	assert!(offer().is_empty());
	assert_eq!(logo_of(), None);
}
