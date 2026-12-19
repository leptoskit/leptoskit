//! Signing in for the commands that need it: the device flow (RFC 8628)
//! against the app's own sign-in. `login` shows a code to enter in a
//! browser, then saves the tokens for scoped calls and live connections to the same origin.

use std::path::PathBuf;
use std::time::Duration;
use std::time::SystemTime;
use std::time::UNIX_EPOCH;

use reqwest::Url;
use reqwest::header::HeaderValue;
use serde::Deserialize;
use serde::Serialize;

/// The CLI's name: where its tokens are kept, and what to run.
const APP: &str = "__APP__";
const LOGIN: &str = "__LOGIN__";
const TOKEN_ENV: &str = "__TOKEN_ENV__";
const DEFAULT_SCOPES: &str = "__DEFAULT_SCOPES__";
/// The scopes named by published commands.
const SCOPES: &str = "__SCOPES__";
/// The environment variable naming the app's client ID, when `--client-id`
/// doesn't.
const CLIENT_ID_ENV: &str = "__CLIENT_ID_ENV__";
/// How long before it expires an access token is renewed.
const EARLY: u64 = 30;

#[derive(Deserialize)]
struct Discovery {
	registration_endpoint: Option<String>,
	userinfo_endpoint: Option<String>,
	token_endpoint: String,
	#[serde(default)]
	device_authorization_endpoint: Option<String>,
	#[serde(default)]
	revocation_endpoint: Option<String>,
}

#[derive(Deserialize)]
struct DeviceAuthorization {
	device_code: String,
	user_code: String,
	verification_uri: String,
	#[serde(default)]
	verification_uri_complete: Option<String>,
	expires_in: u64,
	#[serde(default)]
	interval: Option<u64>,
}

#[derive(Deserialize)]
struct Tokens {
	scope: Option<String>,
	token_type: Option<String>,
	access_token: String,
	expires_in: u64,
	#[serde(default)]
	refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct OAuthError {
	error: String,
}

/// What `login` keeps between commands. Never printed.
#[derive(Serialize, Deserialize)]
struct Credentials {
	#[serde(default)]
	dynamic: bool,
	#[serde(default)]
	scope: Option<String>,
	server_url: String,
	client_id: String,
	token_endpoint: String,
	#[serde(default)]
	revocation_endpoint: Option<String>,
	access_token: String,
	#[serde(default)]
	refresh_token: Option<String>,
	expires_at: u64,
}

/// What a token endpoint answered.
enum Answer {
	Tokens(Tokens),
	Refused(OAuthError),
}

fn now() -> u64 {
	SystemTime::now()
		.duration_since(UNIX_EPOCH)
		.map_or(0, |elapsed| elapsed.as_secs())
}

/// The directory the CLI keeps its tokens in.
fn directory() -> Result<PathBuf, String> {
	let base = std::env::var_os("XDG_CONFIG_HOME")
		.filter(|value| !value.is_empty())
		.map(PathBuf::from)
		.or_else(|| {
			if cfg!(windows) {
				std::env::var_os("APPDATA").map(PathBuf::from)
			} else {
				std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config"))
			}
		})
		.ok_or("can't tell where to keep the sign-in: set XDG_CONFIG_HOME or HOME")?;

	if !base.is_absolute() {
		return Err("use an absolute config directory".to_owned());
	}

	let dir = base.join(APP);

	if dir.symlink_metadata().is_ok_and(|meta| !meta.is_dir()) {
		return Err("config directory must not be a symlink".to_owned());
	}

	Ok(dir)
}

/// Credentials stay on the chosen origin, including on renewal and revocation.
fn origin(value: &str) -> Result<String, String> {
	let url = Url::parse(value).map_err(|_| "invalid server origin")?;
	let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));

	if !(url.scheme() == "https" || (local && url.scheme() == "http"))
		|| url.host_str().is_none()
		|| !url.username().is_empty()
		|| url.password().is_some()
		|| url.path() != "/"
		|| url.query().is_some()
		|| url.fragment().is_some()
	{
		return Err("use an HTTPS server origin (HTTP only on loopback)".to_owned());
	}
	Ok(url.origin().ascii_serialization())
}

pub fn http() -> Result<reqwest::Client, String> {
	reqwest::Client::builder()
		.redirect(reqwest::redirect::Policy::none())
		.timeout(Duration::from_secs(30))
		.build()
		.map_err(|_| "couldn't initialize HTTP".to_owned())
}

fn bearer(token: &str) -> Result<HeaderValue, String> {
	if token.is_empty() || token.bytes().any(|c| !c.is_ascii_graphic()) {
		return Err("invalid bearer token".to_owned());
	}

	let mut value =
		HeaderValue::from_str(&format!("Bearer {token}")).map_err(|_| "invalid bearer token")?;
	value.set_sensitive(true);
	Ok(value)
}

fn check_grant(granted: Option<&str>, requested: &str) -> Result<(), String> {
	if granted.is_some_and(|grant| {
		grant
			.split_whitespace()
			.any(|held| !requested.split_whitespace().any(|s| s == held))
	}) {
		return Err("server returned an unrequested scope".to_owned());
	}

	Ok(())
}

pub struct Profile {
	server: String,
	name: String,
}

impl Profile {
	pub fn new(server: &str, name: &str) -> Result<Self, String> {
		if name.is_empty()
			|| name.len() > 64
			|| !name
				.bytes()
				.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
		{
			return Err("use 1-64 lowercase letters, digits, '-' or '_' for --profile".to_owned());
		}
		Ok(Self {
			server: origin(server)?,
			name: name.to_owned(),
		})
	}

	fn endpoint(&self, value: &str) -> Result<(), String> {
		let url = Url::parse(value).map_err(|_| "invalid sign-in endpoint")?;

		if url.origin().ascii_serialization() != self.server
			|| !url.username().is_empty()
			|| url.password().is_some()
			|| url.fragment().is_some()
		{
			return Err("refusing a sign-in endpoint outside this server".to_owned());
		}
		Ok(())
	}

	fn automation(&self) -> Result<Option<HeaderValue>, String> {
		let Some(raw) = std::env::var_os(TOKEN_ENV) else {
			return Ok(None);
		};
		let key = format!("{TOKEN_ENV}_ORIGIN");
		let configured = std::env::var_os(&key);
		let expected = configured
			.as_deref()
			.map_or(Ok(crate::api::DEFAULT_SERVER_URL), |s| {
				s.to_str().ok_or("invalid token origin")
			})?;

		if origin(expected)? != self.server {
			return Err(format!(
				"refusing to forward {TOKEN_ENV} to this server; check {key}"
			));
		}

		bearer(raw.to_str().ok_or("invalid bearer token")?).map(Some)
	}

	fn path(&self) -> Result<PathBuf, String> {
		let filename = if self.name == "default" {
			"credentials.json".to_owned()
		} else {
			format!("credentials.{}.json", self.name)
		};

		Ok(directory()?.join(filename))
	}

	fn load(&self) -> Result<Option<Credentials>, String> {
		let path = self.path()?;

		let meta = match path.symlink_metadata() {
			Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
			other => other.map_err(|_| "cannot inspect credentials")?,
		};

		if !meta.is_file() {
			return Err("credentials must be a regular file".to_owned());
		}

		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;

			if meta.permissions().mode() & 0o077 != 0 {
				return Err(format!("restrict {} to mode 600", path.display()));
			}
		}

		let bytes = std::fs::read(&path).map_err(|_| "cannot read credentials")?;
		let saved: Credentials = serde_json::from_slice(&bytes)
			.map_err(|_| format!("damaged credentials at {}", path.display()))?;

		if origin(&saved.server_url)? != self.server {
			return Err(
				"this profile belongs to another server; use a different --profile".to_owned(),
			);
		}

		Ok(Some(saved))
	}

	/// The OS releases this lock even if a process dies during refresh.
	async fn lock(&self) -> Result<std::fs::File, String> {
		let dir = directory()?;
		std::fs::create_dir_all(&dir).map_err(|_| "cannot create config directory")?;
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
				.map_err(|_| "cannot secure config directory")?;
		}
		let lock = std::fs::OpenOptions::new()
			.create(true)
			.truncate(false)
			.write(true)
			.open(self.path()?.with_extension("lock"))
			.map_err(|_| "cannot open profile lock")?;

		for _ in 0..100 {
			match lock.try_lock() {
				Ok(()) => return Ok(lock),
				Err(std::fs::TryLockError::WouldBlock) => {
					tokio::time::sleep(Duration::from_millis(100)).await
				}
				Err(_) => return Err("cannot lock this profile".to_owned()),
			}
		}

		Err("another command is updating this profile; retry shortly".to_owned())
	}

	fn save(&self, saved: &Credentials) -> Result<(), String> {
		let path = self.path()?;
		let staged = path.with_extension(format!("{}.tmp", std::process::id()));
		let mut options = std::fs::OpenOptions::new();
		options.write(true).create_new(true);
		#[cfg(unix)]
		{
			use std::os::unix::fs::OpenOptionsExt;
			options.mode(0o600);
		}
		let bytes = serde_json::to_vec(saved).map_err(|_| "cannot encode credentials")?;

		let mut file = options
			.open(&staged)
			.map_err(|_| "cannot stage credentials")?;
		let result = std::io::Write::write_all(&mut file, &bytes).and_then(|()| file.sync_all());
		drop(file);
		result
			.and_then(|()| std::fs::rename(&staged, path))
			.map_err(|_| {
				let _ = std::fs::remove_file(staged);
				"cannot save credentials".to_owned()
			})
	}

	pub async fn login(
		&self,
		explicit: Option<String>,
		requested: Vec<String>,
		non_interactive: bool,
	) -> Result<String, String> {
		if non_interactive || std::env::var_os(TOKEN_ENV).is_some() {
			return Err(format!(
				"device login requires approval; for automation set {TOKEN_ENV} and run the command directly"
			));
		}

		let _lock = self.lock().await?;
		let saved = self.load()?;
		let previous = saved
			.as_ref()
			.and_then(|old| old.scope.as_deref())
			.unwrap_or_default();
		let mut scopes: Vec<&str> = previous.split_whitespace().collect();

		if requested.is_empty() && scopes.is_empty() {
			scopes.extend(DEFAULT_SCOPES.split_whitespace());
		}

		for scope in &requested {
			if scope != "openid" && !SCOPES.split_whitespace().any(|s| s == scope) {
				return Err(format!("unknown scope; choose from {SCOPES} or openid"));
			}

			if !scopes.contains(&scope.as_str()) {
				scopes.push(scope);
			}
		}

		let scope = scopes.join(" ");
		let http = http()?;
		let discovery = discover(&http, &self.server).await?;
		let endpoint = discovery
			.device_authorization_endpoint
			.as_deref()
			.ok_or("server doesn't offer device sign-in")?;
		self.endpoint(endpoint)?;
		self.endpoint(&discovery.token_endpoint)?;

		if let Some(revoke) = &discovery.revocation_endpoint {
			self.endpoint(revoke)?;
		}

		let (client_id, dynamic) = match explicit.or_else(|| std::env::var(CLIENT_ID_ENV).ok()) {
			Some(id) if id.trim().is_empty() => return Err("empty client ID".to_owned()),
			Some(id) => (id, false),
			None => match saved.as_ref() {
				Some(old) if !old.dynamic || previous == scope => {
					(old.client_id.clone(), old.dynamic)
				}

				_ => (self.register(&http, &discovery, &scope).await?, true),
			},
		};

		let device = start_device(&http, endpoint, &client_id, &scope).await?;
		self.endpoint(&device.verification_uri)?;
		eprintln!(
			"To sign in, open {} and enter the code {}",
			device.verification_uri, device.user_code
		);

		if let Some(complete) = &device.verification_uri_complete {
			self.endpoint(complete)?;

			eprintln!("(or open {complete})");
		}

		let tokens = wait_for_approval(&http, &discovery, &client_id, &device).await?;
		check_grant(tokens.scope.as_deref(), &scope)?;
		let credentials = Credentials {
			dynamic,
			server_url: self.server.clone(),
			client_id,
			token_endpoint: discovery.token_endpoint,
			revocation_endpoint: discovery.revocation_endpoint,
			scope: tokens.scope.or(Some(scope)),
			access_token: tokens.access_token,
			refresh_token: tokens.refresh_token,
			expires_at: now().saturating_add(tokens.expires_in),
		};
		self.save(&credentials)?;

		if let Some(old) = saved {
			if self.revoke(&old).await.is_err() {
				eprintln!("The previous sign-in could not be revoked.");
			}
		}

		Ok(format!("Signed in to {}.", self.server))
	}

	async fn register(
		&self,
		http: &reqwest::Client,
		discovery: &Discovery,
		scope: &str,
	) -> Result<String, String> {
		#[derive(Deserialize)]
		struct Registration {
			client_id: String,
			client_secret: Option<String>,
		}
		let guidance = || {
			format!(
				"public device registration unavailable; pass --client-id or set {CLIENT_ID_ENV}"
			)
		};
		let endpoint = discovery
			.registration_endpoint
			.as_deref()
			.ok_or_else(guidance)?;
		self.endpoint(endpoint)?;
		let response = http
			.post(endpoint)
			.json(&serde_json::json!({
				"client_name": APP,
				"application_type": "native",
				"token_endpoint_auth_method": "none",
				"grant_types": [DEVICE_GRANT, "refresh_token"],
				"response_types": [],
				"redirect_uris": [],
				"scope": scope
			}))
			.send()
			.await
			.map_err(|_| guidance())?;

		if !response.status().is_success() {
			return Err(guidance());
		}

		let client: Registration = response.json().await.map_err(|_| guidance())?;

		if client.client_secret.is_some() || client.client_id.trim().is_empty() {
			return Err(guidance());
		}

		Ok(client.client_id)
	}

	async fn revoke(&self, saved: &Credentials) -> Result<(), String> {
		let url = saved
			.revocation_endpoint
			.as_deref()
			.ok_or("no revocation endpoint")?;
		self.endpoint(url)?;
		let token = saved.refresh_token.as_ref().unwrap_or(&saved.access_token);
		let response = post(
			&http()?,
			url,
			&[("token", token), ("client_id", &saved.client_id)],
		)
		.await?;

		if !response.status().is_success() {
			return Err("revocation failed".to_owned());
		}

		Ok(())
	}

	pub async fn logout(&self) -> Result<String, String> {
		let _lock = self.lock().await?;
		let Some(saved) = self.load()? else {
			return Ok("No saved sign-in for this profile.".to_owned());
		};
		let revoked = self.revoke(&saved).await.is_ok();
		std::fs::remove_file(self.path()?).map_err(|_| "couldn't remove credentials")?;

		if !revoked {
			eprintln!("Local sign-in removed; remote revocation could not be confirmed.");
		}

		Ok(format!("Signed out of {}.", self.server))
	}

	/// Unscoped live connections can carry a device sign-in. Never use an
	/// automation token here or fall back to another identity when one is set.
	pub async fn live_authorization(&self) -> Result<Option<HeaderValue>, String> {
		if std::env::var_os(TOKEN_ENV).is_some() {
			return Ok(None);
		}

		let Some(saved) = self.load()? else {
			return Ok(None);
		};
		self.device_authorization(saved, "").await.map(Some)
	}

	pub async fn authorization(&self, required: &str) -> Result<HeaderValue, String> {
		if let Some(value) = self.automation()? {
			return Ok(value);
		}

		let saved = self.load()?.ok_or_else(|| self.prompt(required))?;
		self.device_authorization(saved, required).await
	}

	fn prompt(&self, required: &str) -> String {
		let flags = required
			.split_whitespace()
			.map(|scope| format!(" --scope {scope}"))
			.collect::<String>();
		format!(
			"run `{APP} {LOGIN}{flags} --profile {}` or set {TOKEN_ENV}",
			self.name
		)
	}

	async fn device_authorization(
		&self,
		mut saved: Credentials,
		required: &str,
	) -> Result<HeaderValue, String> {
		let prompt = || self.prompt(required);

		if now() + EARLY >= saved.expires_at {
			let _lock = self.lock().await?;
			saved = self.load()?.ok_or_else(prompt)?;

			if now() + EARLY >= saved.expires_at {
				let Some(refresh) = saved.refresh_token.as_deref() else {
					return Err(format!("sign-in expired; {}", prompt()));
				};
				self.endpoint(&saved.token_endpoint)?;
				let answer = token(
					&http()?,
					&saved.token_endpoint,
					&[
						("grant_type", "refresh_token"),
						("refresh_token", refresh),
						("client_id", &saved.client_id),
					],
				)
				.await?;
				let Answer::Tokens(tokens) = answer else {
					return Err(format!("renewal refused; {}", prompt()));
				};

				if let Some(previous) = saved.scope.as_deref() {
					check_grant(tokens.scope.as_deref(), previous)?;
				}

				saved.access_token = tokens.access_token;
				saved.refresh_token = tokens.refresh_token.or(saved.refresh_token);
				saved.scope = tokens.scope.or(saved.scope);
				saved.expires_at = now().saturating_add(tokens.expires_in);
				self.save(&saved)?;
			}
		}

		if let Some(granted) = &saved.scope {
			if !required
				.split_whitespace()
				.all(|need| granted.split_whitespace().any(|s| s == need))
			{
				return Err(format!("missing permission; {}", prompt()));
			}
		}

		bearer(&saved.access_token)
	}

	fn summary(&self) -> Result<serde_json::Value, String> {
		let mut info = serde_json::json!({"profile":self.name, "server":self.server, "source":"none", "scopes":null});

		if self.automation()?.is_some() {
			info["source"] = TOKEN_ENV.into();
		} else if let Some(saved) = self.load()? {
			info["source"] = "device".into();
			info["expires_at"] = saved.expires_at.into();
			info["expired"] = (saved.expires_at <= now()).into();
			info["scopes"] = saved.scope.into();
		}

		Ok(info)
	}

	pub fn permissions(&self, commands: &[(&str, &str)]) -> Result<String, String> {
		let mut info = self.summary()?;
		info["required"] = serde_json::json!(
			commands
				.iter()
				.copied()
				.collect::<std::collections::BTreeMap<_, _>>()
		);
		Ok(info.to_string())
	}

	pub async fn status(&self, whoami: bool) -> Result<String, String> {
		let mut info = self.summary()?;

		if whoami && info["source"] == "none" {
			return Err(format!(
				"no credentials; run `{APP} {LOGIN}` or set {TOKEN_ENV}"
			));
		}

		if whoami && info["source"] == "device" {
			let value = self.authorization("openid").await?;
			let http = http()?;
			let url = discover(&http, &self.server)
				.await?
				.userinfo_endpoint
				.ok_or("no userinfo endpoint")?;
			self.endpoint(&url)?;

			let response = http
				.get(url)
				.header(reqwest::header::AUTHORIZATION, value)
				.send()
				.await
				.map_err(|_| "couldn't reach userinfo")?;

			if !response.status().is_success() {
				return Err("userinfo refused this credential".to_owned());
			}

			#[derive(Deserialize)]
			struct User {
				sub: String,
			}
			let user: User = response.json().await.map_err(|_| "invalid userinfo")?;
			info = self.summary()?;
			info["subject"] = user.sub.into();
		}

		Ok(info.to_string())
	}
}

const DEVICE_GRANT: &str = "urn:ietf:params:oauth:grant-type:device_code";

async fn discover(http: &reqwest::Client, server_url: &str) -> Result<Discovery, String> {
	let url = format!("{server_url}/.well-known/openid-configuration");
	let response = http
		.get(&url)
		.send()
		.await
		.map_err(|_| "couldn't reach the sign-in server".to_owned())?;

	if !response.status().is_success() {
		return Err(format!(
			"{server_url} doesn't offer sign-in ({})",
			response.status()
		));
	}

	response
		.json()
		.await
		.map_err(|error| format!("{url} isn't a discovery document: {error}"))
}

async fn post(
	http: &reqwest::Client,
	url: &str,
	form: &[(&str, &str)],
) -> Result<reqwest::Response, String> {
	let body = serde_qs::to_string(
		&form
			.iter()
			.copied()
			.collect::<std::collections::BTreeMap<_, _>>(),
	)
	.map_err(|error| error.to_string())?;
	http.post(url)
		.header(
			reqwest::header::CONTENT_TYPE,
			"application/x-www-form-urlencoded",
		)
		.header(reqwest::header::ACCEPT, "application/json")
		.body(body)
		.send()
		.await
		.map_err(|_| "couldn't reach the sign-in server".to_owned())
}

async fn token(http: &reqwest::Client, url: &str, form: &[(&str, &str)]) -> Result<Answer, String> {
	let response = post(http, url, form).await?;
	let success = response.status().is_success();
	let bytes = response.bytes().await.map_err(|error| error.to_string())?;

	if success {
		let tokens: Tokens =
			serde_json::from_slice(&bytes).map_err(|_| "invalid token response")?;

		if tokens
			.token_type
			.as_deref()
			.is_some_and(|kind| !kind.eq_ignore_ascii_case("Bearer"))
			|| tokens.expires_in == 0
		{
			return Err("expected an unexpired bearer token".to_owned());
		}
		bearer(&tokens.access_token)?;
		Ok(Answer::Tokens(tokens))
	} else {
		serde_json::from_slice(&bytes)
			.map(Answer::Refused)
			.map_err(|_| "the server refused without saying why".to_owned())
	}
}

/// Asks the server for a device code to show.
async fn start_device(
	http: &reqwest::Client,
	endpoint: &str,
	client_id: &str,
	scope: &str,
) -> Result<DeviceAuthorization, String> {
	let response = post(
		http,
		endpoint,
		&[("client_id", client_id), ("scope", scope)],
	)
	.await?;

	if !response.status().is_success() {
		let error: OAuthError = response
			.json()
			.await
			.map_err(|_| "the server refused to start signing in".to_owned())?;

		return Err(refusal(&error));
	}

	response
		.json()
		.await
		.map_err(|_| "the server's answer didn't make sense".to_owned())
}

fn refusal(error: &OAuthError) -> String {
	match error.error.as_str() {
		"access_denied" => "sign-in refused",
		"invalid_scope" => "scope unavailable for this client",
		"invalid_client" => "invalid public client ID",
		"expired_token" => "device code expired",
		_ => "server refused sign-in",
	}
	.to_owned()
}

async fn wait_for_approval(
	http: &reqwest::Client,
	discovery: &Discovery,
	client_id: &str,
	device: &DeviceAuthorization,
) -> Result<Tokens, String> {
	let mut interval = device.interval.unwrap_or(5).max(1);
	let deadline = now().saturating_add(device.expires_in.min(1800));

	while interval <= deadline.saturating_sub(now()) {
		tokio::time::sleep(Duration::from_secs(interval)).await;
		match token(
			http,
			&discovery.token_endpoint,
			&[
				("grant_type", DEVICE_GRANT),
				("device_code", &device.device_code),
				("client_id", client_id),
			],
		)
		.await?
		{
			Answer::Tokens(tokens) => return Ok(tokens),
			Answer::Refused(error) if error.error == "authorization_pending" => {}

			Answer::Refused(error) if error.error == "slow_down" => interval += 5,
			Answer::Refused(error) => return Err(refusal(&error)),
		}
	}

	Err(format!("the code expired; run `{APP} {LOGIN}` again"))
}
