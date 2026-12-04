//! Apps that name themselves by a URL: Client ID Metadata Documents
//! (draft-ietf-oauth-client-id-metadata-document), the way MCP clients
//! sign in.
//!
//! An app sends `client_id=https://app.example/oauth/client.json`, and the
//! provider fetches that document, which says what the app is called, where
//! it may send people back, and how it proves who it is. Nobody registers
//! it first, and its client ID works with every provider that takes them.
//! The provider keeps what the document said as an app of its own, fetches
//! it again once it's stale, and shows the consent screen the document's
//! host, since that host is all that vouches for the name.
//!
//! Fetching a URL anyone can name is a way into the provider's own network,
//! so by default the provider connects only to public addresses, follows
//! no redirects, reads at most 5 KB, and gives up after five seconds.

use std::fmt;
use std::future::Future;
use std::net::IpAddr;
use std::net::Ipv4Addr;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use leptoskit_db::Timestamp;
use serde_json::Value;
use url::Url;

use crate::Client;
use crate::ClientAuth;
use crate::ClientMetadata;
use crate::GrantType;
use crate::Idp;
use crate::IdpError;
use crate::NewClient;
use crate::NewClientSpec;
use crate::Result;
use crate::registration;

/// The most of a metadata document the provider reads (§8.7).
pub(crate) const DOCUMENT_LIMIT: usize = 5 * 1024;
/// The most of the key set at a document's `jwks_uri` the provider reads.
pub(crate) const KEYS_LIMIT: usize = 64 * 1024;
/// How long a document is kept when its `Cache-Control` doesn't say.
const FRESH_BY_DEFAULT: Duration = Duration::from_hours(1);
/// The least and the most time a document is kept, whatever its
/// `Cache-Control` says: often enough that a changed key or address takes
/// effect within a day, and seldom enough that apps' hosts aren't asked on
/// every token refresh.
const FRESH_AT_LEAST: Duration = Duration::from_mins(5);
const FRESH_AT_MOST: Duration = Duration::from_hours(24);
/// The longest client ID the provider keeps.
const LONGEST_CLIENT_ID: usize = 2048;

/// Which apps may name themselves by the URL of their metadata document,
/// for [`IdpBuilder::client_documents`](crate::IdpBuilder::client_documents).
#[derive(Clone)]
pub struct ClientDocuments {
	hosts: Vec<String>,
	fetch: Option<Arc<dyn FetchDocument>>,
}

impl ClientDocuments {
	/// Apps whose document is on any host.
	pub fn from_anywhere() -> Self {
		Self {
			hosts: Vec::new(),
			fetch: None,
		}
	}

	/// Only apps whose document is on one of `hosts`: `claude.ai` for that
	/// host, or `*.example.com` for every host under `example.com`.
	pub fn from_hosts<H: Into<String>>(hosts: impl IntoIterator<Item = H>) -> Self {
		Self {
			hosts: hosts
				.into_iter()
				.map(|host| host.into().trim().to_ascii_lowercase())
				.collect(),
			fetch: None,
		}
	}

	/// Fetches documents with `fetch` instead of straight from each app's
	/// host: through an egress proxy, say, or from fixed documents in tests.
	/// `fetch` then decides which addresses it may reach.
	#[must_use]
	pub fn fetch_with(mut self, fetch: impl FetchDocument) -> Self {
		self.fetch = Some(Arc::new(fetch));
		self
	}

	/// The hosts apps' documents may be on; empty for any.
	pub fn hosts(&self) -> &[String] {
		&self.hosts
	}
}

impl fmt::Debug for ClientDocuments {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("ClientDocuments")
			.field("hosts", &self.hosts)
			.field("fetch_with", &self.fetch.is_some())
			.finish()
	}
}

/// What fetching a document needs: the answer to a `GET`.
type Fetching<'a> = Pin<Box<dyn Future<Output = std::result::Result<Fetched, String>> + Send + 'a>>;

/// Fetches an app's metadata document, or the key set its `jwks_uri`
/// points to. A closure taking the URL and the limit, and returning a
/// future of a [`Fetched`] or why it couldn't, is one.
pub trait FetchDocument: Send + Sync + 'static {
	/// `GET`s `url`, reading at most `limit` bytes of its body and one more,
	/// so a body that's too long shows.
	fn fetch<'a>(&'a self, url: &'a str, limit: usize) -> Fetching<'a>;
}

impl<F, Fut> FetchDocument for F
where
	F: Fn(String, usize) -> Fut + Send + Sync + 'static,
	Fut: Future<Output = std::result::Result<Fetched, String>> + Send + 'static,
{
	fn fetch<'a>(&'a self, url: &'a str, limit: usize) -> Fetching<'a> {
		Box::pin(self(url.to_owned(), limit))
	}
}

/// A fetched document: the answer to a `GET`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
	/// The HTTP status: only `200` is a document.
	pub status: u16,
	/// How long it may be kept, from its `Cache-Control`: zero for
	/// `no-store` or `no-cache`, and `None` when it doesn't say.
	pub max_age: Option<Duration>,
	/// Its body, cut at the limit it was fetched with, plus one byte.
	pub body: Vec<u8>,
}

impl Fetched {
	/// A `200` with `body`, and nothing said about caching.
	pub fn ok(body: impl Into<Vec<u8>>) -> Self {
		Self {
			status: 200,
			max_age: None,
			body: body.into(),
		}
	}
}

/// Client documents as the built provider uses them.
pub(crate) struct Documents {
	hosts: Vec<String>,
	fetch: Arc<dyn FetchDocument>,
	/// Whether the provider runs on this machine, for development: then a
	/// document may be on it too, over `http`.
	local: bool,
}

impl Documents {
	/// Checks the hosts, and makes the fetcher, for a provider at `issuer`.
	pub(crate) fn new(documents: ClientDocuments, issuer: &str) -> Result<Self> {
		for host in &documents.hosts {
			let name = host.strip_prefix("*.").unwrap_or(host);
			let valid = !name.is_empty()
				&& !name.starts_with('.')
				&& name
					.chars()
					.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'));

			if !valid {
				return Err(IdpError::Config(format!(
					"`{host}` isn't a host for client documents: name one, such as `claude.ai`, or \
					 every host under a domain, such as `*.example.com`"
				)));
			}
		}

		let local = Url::parse(issuer).is_ok_and(|url| is_on_device(&url));
		let fetch = match documents.fetch {
			Some(fetch) => fetch,
			None => Arc::new(Web::new(local)?),
		};

		Ok(Self {
			hosts: documents.hosts,
			fetch,
			local,
		})
	}

	/// Whether an app on `host` may name itself by its document.
	fn allows(&self, host: &str) -> bool {
		self.hosts.is_empty()
			|| self
				.hosts
				.iter()
				.any(|pattern| match pattern.strip_prefix("*.") {
					Some(domain) => host
						.strip_suffix(domain)
						.is_some_and(|sub| sub.len() > 1 && sub.ends_with('.')),
					None => pattern == host,
				})
	}
}

impl Idp {
	/// Whether apps may name themselves by the URL of their metadata
	/// document.
	pub fn has_client_documents(&self) -> bool {
		self.inner.documents.is_some()
	}

	/// The app a request names: one registered here, or one that names
	/// itself by its document's URL, as that document says, fetched again
	/// when what the provider kept is stale. `None` for no such app.
	///
	/// # Errors
	///
	/// `invalid_client` for a document the provider can't fetch or use, or
	/// on a host it doesn't take apps from; or when the database fails.
	pub(crate) async fn requesting_client(&self, client_id: &str) -> Result<Option<Client>> {
		if !names_a_document(client_id) {
			return self.client(client_id).await;
		}

		let Some(documents) = &self.inner.documents else {
			return Ok(None);
		};
		let url = document_url(client_id, documents.local)?;
		let host = url.host_str().unwrap_or_default();

		if !documents.allows(host) {
			return Err(IdpError::oauth(
				"invalid_client",
				format!("apps from {host} can't sign in here"),
			));
		}

		let stored = self.client(client_id).await?;

		if let Some(client) = &stored
			&& client
				.document_refresh_at
				.is_some_and(|at| at > leptoskit_db::now())
		{
			return Ok(stored);
		}

		let (spec, fresh) = self.read_document(documents, &url).await?;
		let refresh_at = leptoskit_db::now()
			+ chrono::Duration::from_std(fresh).unwrap_or_else(|_| chrono::Duration::hours(1));
		self.keep_document_client(stored, client_id, spec, refresh_at)
			.await
			.map(Some)
	}

	/// Fetches and checks the document at `url`, and returns the app it
	/// describes and how long to keep it.
	async fn read_document(
		&self,
		documents: &Documents,
		url: &Url,
	) -> Result<(NewClientSpec, Duration)> {
		let refused = |why: String| unusable(url, &why);
		let fetched = documents
			.fetch
			.fetch(url.as_str(), DOCUMENT_LIMIT)
			.await
			.map_err(|why| refused(format!("couldn't be fetched: {why}")))?;

		if fetched.status != 200 {
			return Err(refused(format!("answered {}, not 200", fetched.status)));
		}

		if fetched.body.len() > DOCUMENT_LIMIT {
			return Err(refused("is larger than 5 KB".to_owned()));
		}

		let metadata: ClientMetadata = serde_json::from_slice(&fetched.body)
			.map_err(|error| refused(format!("isn't client metadata as JSON: {error}")))?;

		if metadata.client_id.as_deref() != Some(url.as_str()) {
			return Err(refused(format!(
				"must name its own URL as its client_id, `{url}`"
			)));
		}

		if metadata.client_secret.is_some()
			|| metadata.client_secret_expires_at.is_some()
			|| metadata.registration_access_token.is_some()
			|| metadata.registration_client_uri.is_some()
		{
			return Err(refused(
				"can't hold a secret or a registration: anyone can read it".to_owned(),
			));
		}

		let keys = match (&metadata.jwks, &metadata.jwks_uri) {
			(Some(_), Some(_)) => {
				return Err(refused(
					"names its keys twice: give jwks or jwks_uri, not both".to_owned(),
				));
			}

			(None, Some(jwks_uri)) => {
				Some(self.read_keys(documents, jwks_uri).await.map_err(refused)?)
			}
			(jwks, None) => jwks.clone(),
		};

		// What the registration checks say, they say of the document.
		let spec = self
			.document_spec(url, &metadata, keys)
			.and_then(|spec| self.check_spec(&spec).map(|_| spec))
			.map_err(|error| match error {
				IdpError::OAuth { code, description } if code != "invalid_client" => {
					refused(format!("isn't usable: {description}"))
				}
				other => other,
			})?;
		let fresh = fetched
			.max_age
			.unwrap_or(FRESH_BY_DEFAULT)
			.clamp(FRESH_AT_LEAST, FRESH_AT_MOST);
		Ok((spec, fresh))
	}

	/// The key set at a document's `jwks_uri`.
	async fn read_keys(
		&self,
		documents: &Documents,
		jwks_uri: &str,
	) -> std::result::Result<Value, String> {
		let secure = Url::parse(jwks_uri)
			.is_ok_and(|url| url.scheme() == "https" || (documents.local && is_on_device(&url)));

		if !secure {
			return Err(format!("names a jwks_uri that isn't https, `{jwks_uri}`"));
		}

		let fetched = documents
			.fetch
			.fetch(jwks_uri, KEYS_LIMIT)
			.await
			.map_err(|why| format!("names keys at {jwks_uri} that couldn't be fetched: {why}"))?;

		if fetched.status != 200 {
			return Err(format!(
				"names keys at {jwks_uri}, which answered {}, not 200",
				fetched.status
			));
		}

		if fetched.body.len() > KEYS_LIMIT {
			return Err(format!("names keys at {jwks_uri} larger than 64 KB"));
		}

		serde_json::from_slice(&fetched.body)
			.map_err(|error| format!("names keys at {jwks_uri} that aren't JSON: {error}"))
	}

	/// The app a document describes. It may ask for the scopes it lists
	/// that this provider offers, or any it offers when it lists none; it
	/// can't act as itself, since nobody here registered it.
	fn document_spec(
		&self,
		url: &Url,
		metadata: &ClientMetadata,
		keys: Option<Value>,
	) -> Result<NewClientSpec> {
		let invalid = |why: String| unusable(url, &why);
		let auth_method = match metadata.token_endpoint_auth_method.as_deref() {
			None | Some("none") => ClientAuth::None,
			Some("private_key_jwt") => ClientAuth::PrivateKeyJwt,
			Some(other) => {
				return Err(invalid(format!(
					"says it authenticates with `{other}`, which needs a secret: use `none`, or \
					 `private_key_jwt` with its public keys"
				)));
			}
		};
		let grant_types = registration::grant_types(metadata)?;

		if grant_types.contains(&GrantType::ClientCredentials) {
			return Err(invalid(
				"asks to act as itself, which only an app registered here may".to_owned(),
			));
		}

		let scopes = match metadata.scope.as_deref() {
			Some(listed) => {
				let offered: Vec<String> = crate::tokens::split_scopes(listed)
					.into_iter()
					.filter(|scope| self.knows_scope(scope))
					.collect();

				if offered.is_empty() {
					return Err(invalid(format!(
						"lists the scopes `{listed}`, none of which this app offers"
					)));
				}

				offered
			}

			None => self
				.inner
				.scopes
				.iter()
				.map(|scope| scope.name.clone())
				.collect(),
		};

		let redirect_uris = registration::checked_redirect_uris(&metadata.redirect_uris)?;
		let host = url.host_str().unwrap_or_default();
		let name = metadata
			.client_name
			.as_deref()
			.map(str::trim)
			.filter(|name| !name.is_empty())
			.unwrap_or(host)
			.chars()
			.take(100)
			.collect();

		Ok(NewClientSpec {
			name,
			redirect_uris,
			post_logout_redirect_uris: metadata.post_logout_redirect_uris.clone(),
			scopes,
			auth_method,
			id_token_alg: self.id_token_alg(metadata)?,
			grant_types,
			jwks: keys,
			first_party: false,
			introspection: false,
			dpop_bound: metadata.dpop_bound_access_tokens,
		})
	}

	/// Keeps the app a document describes: added the first time, changed in
	/// place after, so everyone's grants and its pairwise subjects carry on.
	async fn keep_document_client(
		&self,
		stored: Option<Client>,
		client_id: &str,
		spec: NewClientSpec,
		refresh_at: Timestamp,
	) -> Result<Client> {
		let name = self.check_spec(&spec)?;

		let Some(client) = stored else {
			let added = NewClient {
				client_id: client_id.to_owned(),
				name,
				auth_method: spec.auth_method,
				secret_hash: None,
				jwks: spec.jwks.map(leptoskit_db::Json),
				grant_types: leptoskit_db::Json(crate::clients::dedupe(spec.grant_types)),
				id_token_alg: spec.id_token_alg,
				redirect_uris: leptoskit_db::Json(crate::clients::dedupe(spec.redirect_uris)),
				post_logout_redirect_uris: leptoskit_db::Json(crate::clients::dedupe(
					spec.post_logout_redirect_uris,
				)),
				scopes: leptoskit_db::Json(crate::clients::dedupe(spec.scopes)),
				first_party: false,
				introspection: false,
				subject_salt: crate::secrets::random::<32>()?.to_vec(),
				owner_id: None,
				dpop_bound: spec.dpop_bound,
				registration_hash: None,
				document_refresh_at: Some(refresh_at),
			}
			.insert(&self.inner.db)
			.await;

			return match added {
				Ok(client) => Ok(client),
				// Another request added it first.
				Err(error) if error.is_conflict() => self
					.client(client_id)
					.await?
					.ok_or_else(IdpError::invalid_client),
				Err(error) => Err(error.into()),
			};
		};

		let tx = self.inner.db.begin().await?;
		let result = async {
			registration::change_client(&tx, &client, spec, name, None).await?;
			Client::update()
				.filter(|row| row.id.eq(client.id))
				.set(|row| row.document_refresh_at, Some(refresh_at))
				.run(&tx)
				.await?;
			Client::find(&tx, client.id)
				.await?
				.ok_or_else(IdpError::invalid_client)
		}
		.await;
		crate::tokens::finish(tx, result).await
	}

	/// For an app that names itself by its document's URL, that URL's host,
	/// such as `claude.ai`: what vouches for its name.
	pub(crate) fn site_of(client: &Client) -> Option<String> {
		client.document_refresh_at?;
		Url::parse(&client.client_id)
			.ok()
			.and_then(|url| url.host_str().map(str::to_owned))
	}
}

/// `invalid_client`, for the document at `url`.
fn unusable(url: &Url, why: &str) -> IdpError {
	IdpError::oauth(
		"invalid_client",
		format!("the app's metadata document at {url} {why}"),
	)
}

/// Whether a client ID is a URL, as an app naming itself by its document
/// sends: the provider's own client IDs never are.
pub(crate) fn names_a_document(client_id: &str) -> bool {
	client_id.starts_with("https://") || client_id.starts_with("http://")
}

/// The URL of the document a client ID names, checked (§3): `https`, with
/// no fragment or user, and written the one way the URL standard writes
/// it, so one app has one client ID. On a provider running on this
/// machine, `http` to it works too.
///
/// # Errors
///
/// `invalid_client` for any other.
pub(crate) fn document_url(client_id: &str, local: bool) -> Result<Url> {
	let refused = |why: &str| {
		IdpError::oauth(
			"invalid_client",
			format!("the client_id `{client_id}` {why}"),
		)
	};

	if client_id.len() > LONGEST_CLIENT_ID {
		return Err(refused("is longer than 2048 characters"));
	}

	let url = Url::parse(client_id).map_err(|_| refused("isn't a URL"))?;

	if url.as_str() != client_id {
		return Err(refused(&format!(
			"must be written as `{url}`: a lowercase host, no default port, and no `.` or `..` \
			 segments"
		)));
	}

	if url.fragment().is_some() || !url.username().is_empty() || url.password().is_some() {
		return Err(refused("can't have a fragment, a user or a password"));
	}

	let secure = url.scheme() == "https" || (local && is_on_device(&url));

	if !secure || url.host_str().is_none() {
		return Err(refused("must be an https URL"));
	}

	Ok(url)
}

/// Whether `url` is on this machine.
pub(crate) fn is_on_device(url: &Url) -> bool {
	match url.host() {
		Some(url::Host::Domain(domain)) => domain == "localhost",
		Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
		Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
		None => false,
	}
}

/// Whether the provider may connect to `ip` for a document: a public
/// address, never a special-use one (RFC 6890), unless the provider itself
/// runs on this machine and `ip` is this machine too.
pub(crate) fn may_connect(ip: IpAddr, local: bool) -> bool {
	is_public(ip) || (local && ip.to_canonical().is_loopback())
}

fn is_public(ip: IpAddr) -> bool {
	match ip.to_canonical() {
		IpAddr::V4(ip) => is_public_v4(ip),
		IpAddr::V6(ip) => {
			let s = ip.segments();
			let special = s[..6] == [0; 6]
				// NAT64, which reaches IPv4 addresses that may be private.
				|| (s[0] == 0x64 && s[1] == 0xff9b)
				// Discard-only.
				|| (s[0] == 0x100 && s[1..4] == [0; 3])
				// IETF protocol assignments, Teredo among them.
				|| (s[0] == 0x2001 && s[1] < 0x200)
				// Documentation.
				|| (s[0] == 0x2001 && s[1] == 0xdb8)
				|| (s[0] == 0x3fff && s[1] < 0x1000)
				// 6to4, which reaches IPv4 addresses that may be private.
				|| s[0] == 0x2002
				// Unique local, link-local, the old site-local, multicast.
				|| (s[0] & 0xfe00) == 0xfc00
				|| (s[0] & 0xffc0) == 0xfe80
				|| (s[0] & 0xffc0) == 0xfec0
				|| (s[0] & 0xff00) == 0xff00;
			!special
		}
	}
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
	let [a, b, c, _] = ip.octets();
	let special = a == 0
		|| a == 10
		|| a == 127
		// Multicast, reserved, and broadcast.
		|| a >= 224
		// Shared address space, for carrier-grade NAT.
		|| (a == 100 && (64..128).contains(&b))
		|| (a == 169 && b == 254)
		|| (a == 172 && (16..32).contains(&b))
		|| (a == 192 && b == 168)
		// IETF protocol assignments, documentation, and the 6to4 relay.
		|| (a == 192 && b == 0 && (c == 0 || c == 2))
		|| (a == 192 && b == 88 && c == 99)
		// Benchmarking, and documentation.
		|| (a == 198 && (b == 18 || b == 19))
		|| (a == 198 && b == 51 && c == 100)
		|| (a == 203 && b == 0 && c == 113);
	!special
}

/// How long `Cache-Control` says a document may be kept.
fn max_age(cache_control: &str) -> Option<Duration> {
	let mut age = None;

	for directive in cache_control.split(',') {
		let directive = directive.trim().to_ascii_lowercase();

		if directive == "no-store" || directive == "no-cache" {
			return Some(Duration::ZERO);
		}

		if let Some(seconds) = directive.strip_prefix("max-age=") {
			age = seconds
				.trim_matches('"')
				.parse::<u64>()
				.ok()
				.map(Duration::from_secs);
		}
	}

	age
}

/// Fetches documents straight from apps' hosts, connecting only to public
/// addresses: the name is resolved here and only its public addresses are
/// used, so it can't resolve to a public address when checked and a
/// private one when connecting. No proxy, since a proxy would resolve it
/// again.
struct Web {
	client: reqwest::Client,
	local: bool,
}

impl Web {
	fn new(local: bool) -> Result<Self> {
		let client = reqwest::Client::builder()
			.redirect(reqwest::redirect::Policy::none())
			.no_proxy()
			.connect_timeout(Duration::from_secs(3))
			.timeout(Duration::from_secs(5))
			.dns_resolver(Arc::new(PublicOnly { local }))
			.user_agent(concat!("leptoskit-idp/", env!("CARGO_PKG_VERSION")))
			.build()
			.map_err(|error| {
				IdpError::Config(format!(
					"can't make the client that fetches apps' documents: {error}"
				))
			})?;
		Ok(Self { client, local })
	}

	async fn get(&self, url: &str, limit: usize) -> std::result::Result<Fetched, String> {
		let parsed = Url::parse(url).map_err(|_| "it isn't a URL".to_owned())?;
		let literal = match parsed.host() {
			Some(url::Host::Ipv4(ip)) => Some(IpAddr::V4(ip)),
			Some(url::Host::Ipv6(ip)) => Some(IpAddr::V6(ip)),
			Some(url::Host::Domain(_)) => None,
			None => return Err("it has no host".to_owned()),
		};

		// An address in the URL isn't resolved, so it's checked here.
		if literal.is_some_and(|ip| !may_connect(ip, self.local)) {
			return Err("its address isn't a public one".to_owned());
		}

		let mut response = self
			.client
			.get(parsed)
			.header(reqwest::header::ACCEPT, "application/json")
			.send()
			.await
			.map_err(|error| describe(&error))?;
		let status = response.status().as_u16();
		let max_age = response
			.headers()
			.get(reqwest::header::CACHE_CONTROL)
			.and_then(|value| value.to_str().ok())
			.and_then(max_age);
		let mut body = Vec::new();

		while let Some(chunk) = response.chunk().await.map_err(|error| describe(&error))? {
			let room = limit + 1 - body.len();
			body.extend_from_slice(&chunk[..chunk.len().min(room)]);

			if body.len() > limit {
				break;
			}
		}

		Ok(Fetched {
			status,
			max_age,
			body,
		})
	}
}

impl FetchDocument for Web {
	fn fetch<'a>(&'a self, url: &'a str, limit: usize) -> Fetching<'a> {
		Box::pin(self.get(url, limit))
	}
}

/// Why a fetch failed, as plainly as reqwest's errors allow.
fn describe(error: &reqwest::Error) -> String {
	if error.is_timeout() {
		return "it took longer than five seconds".to_owned();
	}

	let mut why = Vec::new();
	let mut source: Option<&dyn std::error::Error> = Some(error);

	while let Some(cause) = source {
		let text = cause.to_string();

		if !why.iter().any(|known: &String| known.contains(&text)) {
			why.push(text);
		}

		source = cause.source();
	}

	why.join(": ")
}

/// Resolves names to their public addresses only.
struct PublicOnly {
	local: bool,
}

impl reqwest::dns::Resolve for PublicOnly {
	fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
		let local = self.local;

		Box::pin(async move {
			let host = name.as_str().to_owned();
			let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
				.await?
				.filter(|address| may_connect(address.ip(), local))
				.collect();

			if addresses.is_empty() {
				return Err(format!("{host} has no public address").into());
			}

			let addresses: reqwest::dns::Addrs = Box::new(addresses.into_iter());
			Ok(addresses)
		})
	}
}

#[cfg(test)]
mod tests {
	use std::net::Ipv6Addr;

	use super::*;

	#[test]
	fn only_public_addresses_are_fetched_from() {
		for public in [
			"93.184.215.14",
			"1.1.1.1",
			"2606:4700:4700::1111",
			"::ffff:8.8.8.8",
		] {
			let ip: IpAddr = public.parse().expect("an address");
			assert!(may_connect(ip, false), "{public}");
		}

		for special in [
			"0.0.0.0",
			"10.1.2.3",
			"100.64.0.1",
			"127.0.0.1",
			"169.254.169.254",
			"172.16.0.1",
			"172.31.255.255",
			"192.0.0.8",
			"192.0.2.1",
			"192.168.1.1",
			"198.18.0.1",
			"198.51.100.1",
			"203.0.113.1",
			"224.0.0.1",
			"240.0.0.1",
			"255.255.255.255",
			"::",
			"::1",
			"::ffff:127.0.0.1",
			"::ffff:169.254.169.254",
			"::10.0.0.1",
			"64:ff9b::a00:1",
			"2001::1",
			"2001:db8::1",
			"2002:a00:1::1",
			"fc00::1",
			"fd12:3456::1",
			"fe80::1",
			"ff02::1",
		] {
			let ip: IpAddr = special.parse().expect("an address");
			assert!(!may_connect(ip, false), "{special}");
		}
	}

	#[test]
	fn a_provider_on_this_machine_may_fetch_from_it() {
		assert!(may_connect(IpAddr::V4(Ipv4Addr::LOCALHOST), true));
		assert!(may_connect(IpAddr::V6(Ipv6Addr::LOCALHOST), true));
		assert!(!may_connect("10.0.0.1".parse().expect("an address"), true));
	}

	#[test]
	fn client_ids_are_https_urls_written_one_way() {
		let ok = "https://app.example/oauth/client.json";
		assert_eq!(
			document_url(ok, false).map(String::from).ok(),
			Some(ok.to_owned())
		);
		assert!(document_url("http://localhost:3000/client.json", true).is_ok());

		for refused in [
			"http://app.example/client.json",
			"http://localhost:3000/client.json",
			"https://App.Example/client.json",
			"https://app.example:443/client.json",
			"https://app.example/a/../client.json",
			"https://app.example/client.json#top",
			"https://ana@app.example/client.json",
			"https://app.example",
		] {
			assert!(document_url(refused, false).is_err(), "{refused}");
		}

		let long = format!("https://app.example/{}", "a".repeat(2048));
		assert!(document_url(&long, false).is_err());
	}

	#[test]
	fn hosts_are_named_or_a_domain_and_everything_under_it() {
		let documents = |hosts: &[&str]| Documents {
			hosts: hosts.iter().map(|host| (*host).to_owned()).collect(),
			fetch: Arc::new(|_: String, _: usize| async {
				Err::<Fetched, _>("offline".to_owned())
			}),
			local: false,
		};

		assert!(documents(&[]).allows("anything.example"));
		let some = documents(&["claude.ai", "*.example.com"]);
		assert!(some.allows("claude.ai"));
		assert!(some.allows("app.example.com"));
		assert!(some.allows("a.b.example.com"));
		assert!(!some.allows("example.com"));
		assert!(!some.allows("badexample.com"));
		assert!(!some.allows("evil.claude.ai"));
	}

	#[tokio::test]
	async fn the_web_fetcher_reads_little_and_follows_nothing() {
		use axum::Router;
		use axum::http::header::CACHE_CONTROL;
		use axum::response::Redirect;
		use axum::routing::get;

		let document = r#"{"client_id":"http://127.0.0.1/client.json"}"#;
		let router = Router::new()
			.route(
				"/client.json",
				get(move || async move { ([(CACHE_CONTROL, "public, max-age=600")], document) }),
			)
			.route(
				"/moved",
				get(|| async { Redirect::temporary("/client.json") }),
			)
			.route("/big", get(|| async { "x".repeat(10_000) }));
		let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
		let port = listener.local_addr().unwrap().port();
		tokio::spawn(async move { axum::serve(listener, router).await });

		// A provider on this machine, in development, reaches it.
		let here = Web::new(true).unwrap();
		let fetched = here
			.get(
				&format!("http://127.0.0.1:{port}/client.json"),
				DOCUMENT_LIMIT,
			)
			.await
			.unwrap();
		assert_eq!(fetched.status, 200);
		assert_eq!(fetched.max_age, Some(Duration::from_secs(600)));
		assert_eq!(fetched.body, document.as_bytes());
		let named = here
			.get(
				&format!("http://localhost:{port}/client.json"),
				DOCUMENT_LIMIT,
			)
			.await
			.unwrap();
		assert_eq!(named.status, 200);

		// It follows no redirect, and reads one byte past the limit.
		let moved = here
			.get(&format!("http://127.0.0.1:{port}/moved"), DOCUMENT_LIMIT)
			.await
			.unwrap();
		assert_eq!(moved.status, 307);
		let big = here
			.get(&format!("http://127.0.0.1:{port}/big"), DOCUMENT_LIMIT)
			.await
			.unwrap();
		assert_eq!(big.body.len(), DOCUMENT_LIMIT + 1);

		// A provider anywhere else connects to none of it, by address or by
		// name.
		let elsewhere = Web::new(false).unwrap();
		let by_address = elsewhere
			.get(
				&format!("http://127.0.0.1:{port}/client.json"),
				DOCUMENT_LIMIT,
			)
			.await
			.unwrap_err();
		assert_eq!(by_address, "its address isn't a public one");
		let by_name = elsewhere
			.get(
				&format!("http://localhost:{port}/client.json"),
				DOCUMENT_LIMIT,
			)
			.await
			.unwrap_err();
		assert!(
			by_name.contains("localhost has no public address"),
			"{by_name}"
		);
	}

	#[test]
	fn cache_control_says_how_long_to_keep_a_document() {
		assert_eq!(
			max_age("public, max-age=600"),
			Some(Duration::from_secs(600))
		);
		assert_eq!(max_age("no-store"), Some(Duration::ZERO));
		assert_eq!(max_age("No-Cache, max-age=600"), Some(Duration::ZERO));
		assert_eq!(max_age("public"), None);
	}
}
