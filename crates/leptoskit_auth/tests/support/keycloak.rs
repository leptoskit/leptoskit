//! A running [Keycloak](https://www.keycloak.org) to sign in through over
//! SAML: set up through its admin API, then driven as a browser would be,
//! through its login form and the form that posts its response back.

use std::collections::HashMap;

use reqwest::Method;
use reqwest::StatusCode;
use reqwest::header;
use serde_json::Value;
use serde_json::json;

/// The realm the tests make.
const REALM: &str = "leptoskit";
/// The admin the `saml interop` workflow starts Keycloak with.
const ADMIN: (&str, &str) = ("admin", "admin");

/// Keycloak, reached over `https`.
pub struct Keycloak {
	base: String,
	http: reqwest::Client,
}

/// How the app sends the browser to Keycloak with its request.
pub enum Sent {
	/// By redirect, to this URL.
	Redirect(String),
	/// By a form the app's page posts.
	Post {
		action: String,
		fields: Vec<(String, String)>,
	},
}

/// What Keycloak has the browser post back.
pub struct Posted {
	/// Where it posts.
	pub action: String,
	pub saml_response: String,
	pub relay_state: String,
}

/// How the app's client in Keycloak signs and names people.
pub struct ClientOptions {
	/// Sign the response.
	pub sign_response: bool,
	/// Sign the assertion.
	pub sign_assertion: bool,
	/// Name people by a persistent ID, with their address an attribute,
	/// rather than by their address.
	pub persistent: bool,
}

impl Keycloak {
	/// Keycloak at `base`, whose certificate is from the CA in the PEM file
	/// `ca`.
	pub fn new(base: &str, ca: &str) -> Self {
		let ca = std::fs::read(ca).unwrap_or_else(|error| panic!("{ca}: {error}"));
		let http = reqwest::Client::builder()
			.add_root_certificate(reqwest::Certificate::from_pem(&ca).expect("a PEM certificate"))
			.redirect(reqwest::redirect::Policy::none())
			.build()
			.expect("a client");
		Self {
			base: base.trim_end_matches('/').to_owned(),
			http,
		}
	}

	/// The realm's entity ID, which its responses are issued by.
	pub fn issuer(&self) -> String {
		format!("{}/realms/{REALM}", self.base)
	}

	/// The realm's metadata, as an organization's admin copies it.
	pub async fn metadata(&self) -> String {
		let response = self
			.http
			.get(format!("{}/protocol/saml/descriptor", self.issuer()))
			.send()
			.await
			.expect("Keycloak answers");
		assert_eq!(response.status(), StatusCode::OK);
		response.text().await.expect("the metadata")
	}

	/// Makes the realm, with `username` in it, who has the confirmed
	/// address `email` and signs in with `password`.
	pub async fn realm_with(&self, username: &str, email: &str, password: &str) {
		self.admin(
			Method::POST,
			"",
			Some(json!({ "realm": REALM, "enabled": true })),
		)
		.await;
		self.admin(
			Method::POST,
			&format!("/{REALM}/users"),
			Some(json!({
				"username": username,
				"email": email,
				"emailVerified": true,
				"enabled": true,
				"firstName": username,
				"lastName": "Example",
				"credentials": [{ "type": "password", "value": password, "temporary": false }],
			})),
		)
		.await;
	}

	/// Sets up the app as a client, `entity_id`, whose responses go to
	/// `acs`, in place of one set up before.
	pub async fn client(&self, entity_id: &str, acs: &str, options: &ClientOptions) {
		let entity: String = url::form_urlencoded::byte_serialize(entity_id.as_bytes()).collect();
		let found = self
			.admin(
				Method::GET,
				&format!("/{REALM}/clients?clientId={entity}"),
				None,
			)
			.await;

		for client in found.as_array().expect("a list of clients") {
			let id = client["id"].as_str().expect("a client's ID");
			self.admin(Method::DELETE, &format!("/{REALM}/clients/{id}"), None)
				.await;
		}

		let mappers = if options.persistent {
			json!([{
				"name": "email",
				"protocol": "saml",
				"protocolMapper": "saml-user-property-mapper",
				"config": {
					"user.attribute": "email",
					"attribute.name": "email",
					"friendly.name": "email",
					"attribute.nameformat": "Basic",
				},
			}])
		} else {
			json!([])
		};

		self.admin(
			Method::POST,
			&format!("/{REALM}/clients"),
			Some(json!({
				"clientId": entity_id,
				"protocol": "saml",
				"enabled": true,
				"redirectUris": [acs],
				"frontchannelLogout": false,
				"attributes": {
					"saml_assertion_consumer_url_post": acs,
					"saml.client.signature": "false",
					"saml.server.signature": options.sign_response.to_string(),
					"saml.assertion.signature": options.sign_assertion.to_string(),
					"saml.server.signature.keyinfo.ext": "false",
					"saml.signature.algorithm": "RSA_SHA256",
					"saml_signature_canonicalization_method": "http://www.w3.org/2001/10/xml-exc-c14n#",
					"saml.encrypt": "false",
					"saml.authnstatement": "true",
					"saml.force.post.binding": "true",
					"saml_name_id_format": if options.persistent { "persistent" } else { "email" },
					"saml_force_name_id_format": "true",
				},
				"protocolMappers": mappers,
			})),
		)
		.await;
	}

	/// Signs `username` in with `password`, from the request the app
	/// `sent`, and returns what Keycloak has the browser post back.
	pub async fn sign_in(&self, sent: Sent, username: &str, password: &str) -> Posted {
		let mut browser = Browser {
			http: &self.http,
			jar: HashMap::new(),
		};

		let login = match sent {
			Sent::Redirect(url) => browser.get(&url).await,
			Sent::Post { action, fields } => {
				let fields: Vec<_> = fields
					.iter()
					.map(|(name, value)| (name.as_str(), value.as_str()))
					.collect();
				browser.post(&action, &fields).await
			}
		};

		let form = tag(&login, "<form", "kc-form-login");
		let posting = browser
			.post(
				&value(form, "action", &login),
				&[
					("username", username),
					("password", password),
					("credentialId", ""),
				],
			)
			.await;
		let form = tag(&posting, "<form", "method=\"post\"");
		Posted {
			action: value(form, "action", &posting),
			saml_response: value(
				tag(&posting, "<input", "name=\"SAMLResponse\""),
				"value",
				&posting,
			),
			relay_state: value(
				tag(&posting, "<input", "name=\"RelayState\""),
				"value",
				&posting,
			),
		}
	}

	/// An admin token, for a minute.
	async fn token(&self) -> String {
		let body = url::form_urlencoded::Serializer::new(String::new())
			.append_pair("grant_type", "password")
			.append_pair("client_id", "admin-cli")
			.append_pair("username", ADMIN.0)
			.append_pair("password", ADMIN.1)
			.finish();
		let response = self
			.http
			.post(format!(
				"{}/realms/master/protocol/openid-connect/token",
				self.base
			))
			.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
			.body(body)
			.send()
			.await
			.expect("Keycloak answers");
		let status = response.status();
		let body: Value =
			serde_json::from_slice(&response.bytes().await.unwrap()).unwrap_or(Value::Null);
		assert_eq!(status, StatusCode::OK, "{body}");
		body["access_token"].as_str().expect("a token").to_owned()
	}

	/// Calls the admin API at `/admin/realms{path}`, with `body` as JSON,
	/// and returns its answer's JSON, or `null`.
	async fn admin(&self, method: Method, path: &str, body: Option<Value>) -> Value {
		let mut request = self
			.http
			.request(method.clone(), format!("{}/admin/realms{path}", self.base))
			.bearer_auth(self.token().await);

		if let Some(body) = body {
			request = request
				.header(header::CONTENT_TYPE, "application/json")
				.body(body.to_string());
		}

		let response = request.send().await.expect("Keycloak answers");
		let status = response.status();
		let bytes = response.bytes().await.unwrap();
		assert!(
			status.is_success(),
			"{method} {path}: {status} {}",
			String::from_utf8_lossy(&bytes)
		);
		serde_json::from_slice(&bytes).unwrap_or(Value::Null)
	}
}

/// A browser at Keycloak: its cookies, and redirects followed.
struct Browser<'a> {
	http: &'a reqwest::Client,
	jar: HashMap<String, String>,
}

impl Browser<'_> {
	async fn get(&mut self, url: &str) -> String {
		self.follow(self.http.get(url)).await
	}

	async fn post(&mut self, url: &str, fields: &[(&str, &str)]) -> String {
		let mut body = url::form_urlencoded::Serializer::new(String::new());

		for (name, value) in fields {
			body.append_pair(name, value);
		}

		self.follow(
			self.http
				.post(url)
				.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
				.body(body.finish()),
		)
		.await
	}

	/// Sends `request`, then follows redirects, and returns the page they
	/// end at.
	async fn follow(&mut self, mut request: reqwest::RequestBuilder) -> String {
		for _ in 0..10 {
			let cookies: Vec<_> = self
				.jar
				.iter()
				.map(|(name, value)| format!("{name}={value}"))
				.collect();

			if !cookies.is_empty() {
				request = request.header(header::COOKIE, cookies.join("; "));
			}

			let response = request.send().await.expect("Keycloak answers");

			for cookie in response.headers().get_all(header::SET_COOKIE) {
				let cookie = cookie.to_str().unwrap();
				let pair = cookie.split(';').next().unwrap();
				let (name, value) = pair.split_once('=').unwrap();
				self.jar
					.insert(name.trim().to_owned(), value.trim().to_owned());
			}

			let status = response.status();

			if status.is_redirection() {
				let location = response.headers()[header::LOCATION].to_str().unwrap();
				let next = response.url().join(location).unwrap();
				request = self.http.get(next);
				continue;
			}

			let page = response.text().await.unwrap();
			assert_eq!(status, StatusCode::OK, "{}", excerpt(&page));

			return page;
		}

		panic!("Keycloak redirected more than ten times");
	}
}

/// The first `start` tag in `page` that has `marker` in it.
fn tag<'a>(page: &'a str, start: &str, marker: &str) -> &'a str {
	let mut rest = page;

	while let Some(at) = rest.find(start) {
		let candidate = &rest[at..];
		let end = candidate.find('>').map_or(candidate.len(), |end| end + 1);
		let tag = &candidate[..end];

		if tag.contains(marker) {
			return tag;
		}

		rest = &candidate[end..];
	}

	panic!("no {start} with {marker} in {}", excerpt(page));
}

/// The value of the quoted attribute `name` in `tag`, unescaped.
fn value(tag: &str, name: &str, page: &str) -> String {
	let (_, after) = tag
		.split_once(&format!(" {name}=\""))
		.unwrap_or_else(|| panic!("no {name} in {tag}, in {}", excerpt(page)));
	after
		.split_once('"')
		.expect("a closing quote")
		.0
		.replace("&quot;", "\"")
		.replace("&#39;", "'")
		.replace("&#x27;", "'")
		.replace("&lt;", "<")
		.replace("&gt;", ">")
		.replace("&amp;", "&")
}

/// The start of a page, for a failure's message.
fn excerpt(page: &str) -> &str {
	let mut end = page.len().min(4000);

	while !page.is_char_boundary(end) {
		end -= 1;
	}

	&page[..end]
}
