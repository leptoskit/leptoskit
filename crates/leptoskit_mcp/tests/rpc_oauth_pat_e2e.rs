//! End-to-end SQLite integration tests for `leptoskit_mcp`:
//! - `#[mcp::tool]` + `#[mcp::hidden]` stacked over `#[api]` / `#[rpc::query|mutation]`
//! - Default `expose = "annotated"` vs `expose = "scoped"`
//! - Real `leptoskit_idp` OAuth 2.1 DCR flow with downgraded consent + step-up challenge
//! - Real `PersonalAccessToken` (`pat_...`) schema pack, `/mcp/tokens` HTTP management,
//!   verification, tailored PAT step-up message, and instant revocation
//! - Database RLS tenant isolation across two signed-in users

#![cfg(feature = "sqlite")]

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use axum::http::StatusCode;
use axum::http::header;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http_body_util::BodyExt;
use leptoskit_auth::Account;
use leptoskit_auth::Auth;
use leptoskit_auth::Keys;
use leptoskit_auth::Mailbox;
use leptoskit_auth::SignedIn;
use leptoskit_config::McpAuthMode;
use leptoskit_config::McpExpose;
use leptoskit_config::McpScopeVisibility;
use leptoskit_db::Db;
use leptoskit_db::Id;
use leptoskit_db::policy;
use leptoskit_db::table;
use leptoskit_idp::ClientRegistration;
use leptoskit_idp::ConsentRedirect;
use leptoskit_idp::Idp;
use leptoskit_idp::Registration;
use leptoskit_mcp::CreatedPersonalAccessToken;
use leptoskit_mcp::PersonalAccessTokenSummary;
use leptoskit_mcp::Server;
use leptoskit_rpc::api;
use leptoskit_rpc::server::RateLimit;
use serde::Deserialize;
use serde_json::Value;
use serde_json::json;
use sha2::Digest;
use sha2::Sha256;
use tower::ServiceExt;

const ORIGIN: &str = "https://notes.example";
const VERIFIER: &str = "mcp-e2e-pkce-verifier-with-plenty-of-entropy-123456";
const CALLBACK: &str = "https://client.example/callback";

leptoskit_mcp::levels! {
	#[default_cap = Read]
	pub enum NotesLevel {
		/// Read your notes.
		#[title = "Read only"]
		Read = "notes:read",
		/// Create and delete your notes.
		#[title = "Full control"]
		Write = "notes:write",
	}
}

#[table(name = "mcp_notes", index(owner_id))]
#[policy(select, |note, cx| note.owner_id.eq(cx.setting::<SignedIn>()))]
#[policy(insert, |note, cx| note.owner_id.eq(cx.setting::<SignedIn>()))]
pub struct McpNote {
	pub id: Id<Self>,
	#[db(on_delete = cascade)]
	pub owner_id: Id<Account>,
	pub title: String,
}

leptoskit_db::packs!(leptoskit_auth, leptoskit_idp, leptoskit_mcp);

/// List the signed-in person's notes.
#[leptoskit_mcp::tool(title = "List notes")]
#[api(agent, group = "notes", verb = "list", tag = "notes", scope = NotesLevel::Read)]
#[leptoskit_rpc::query]
pub async fn list_mcp_notes(cx: &leptoskit_rpc::QueryCx) -> leptoskit_rpc::Result<Vec<String>> {
	notes_for(cx).await
}

/// The browser reads the same rows using its session, without delegated scopes.
#[api]
#[leptoskit_rpc::query]
pub async fn browser_notes(cx: &leptoskit_rpc::QueryCx) -> leptoskit_rpc::Result<Vec<String>> {
	cx.require::<SignedIn>()?;
	notes_for(cx).await
}

async fn notes_for(cx: &leptoskit_rpc::QueryCx) -> leptoskit_rpc::Result<Vec<String>> {
	let rows = McpNote::query()
		.all(cx.db())
		.await
		.map_err(|e| leptoskit_rpc::Error::Server(e.to_string()))?;
	Ok(rows.into_iter().map(|row| row.title).collect())
}

/// Add a note owned by the signed-in person.
#[leptoskit_mcp::tool(title = "Add note")]
#[api(agent, group = "notes", verb = "add", tag = "notes", scope = NotesLevel::Write)]
#[leptoskit_rpc::mutation]
pub async fn add_mcp_note(
	cx: &leptoskit_rpc::MutationCx,
	title: String,
) -> leptoskit_rpc::Result<String> {
	let owner_id = cx.require::<SignedIn>()?.account;
	let row = NewMcpNote { owner_id, title }
		.insert(cx.tx())
		.await
		.map_err(|e| leptoskit_rpc::Error::Server(e.to_string()))?;
	Ok(row.title)
}

/// Publish a note after its owner approves the proposed title.
#[api(
	agent,
	group = "notes",
	verb = "publish",
	cli = true,
	mcp = false,
	scope = NotesLevel::Write,
	confirm = "Publish {title}?"
)]
#[leptoskit_rpc::mutation]
pub async fn publish_note(
	cx: &leptoskit_rpc::MutationCx,
	title: String,
) -> leptoskit_rpc::Result<String> {
	let owner_id = cx.require::<SignedIn>()?.account;
	Ok(NewMcpNote { owner_id, title }.insert(cx.tx()).await?.title)
}

/// Scoped RPC that is NOT annotated with `#[mcp::tool]` (hidden under default `annotated`).
#[api(tag = "notes", scope = NotesLevel::Read)]
#[leptoskit_rpc::query]
pub async fn unannotated_scoped_op(_cx: &leptoskit_rpc::QueryCx) -> leptoskit_rpc::Result<String> {
	Ok("visible-when-scoped".to_owned())
}

/// Scoped RPC explicitly hidden from MCP via `#[mcp::hidden]`.
#[leptoskit_mcp::hidden]
#[api(tag = "notes", scope = NotesLevel::Read)]
#[leptoskit_rpc::query]
pub async fn hidden_scoped_op(_cx: &leptoskit_rpc::QueryCx) -> leptoskit_rpc::Result<String> {
	Ok("never-exposed".to_owned())
}

/// Only a first-party session can run this operation.
#[api]
#[leptoskit_rpc::query]
pub async fn session_only(_cx: &leptoskit_rpc::QueryCx) -> leptoskit_rpc::Result<bool> {
	Ok(true)
}

/// A read token cannot supply the second permission.
#[api(scope = NotesLevel::Read, scope = NotesLevel::Write)]
#[leptoskit_rpc::query]
pub async fn both_scopes(_cx: &leptoskit_rpc::QueryCx) -> leptoskit_rpc::Result<bool> {
	Ok(true)
}

#[derive(Deserialize)]
struct TokenResponse {
	access_token: String,
}

struct E2eApp {
	router: Router,
	mcp: Server,
	mailbox: Mailbox,
}

impl E2eApp {
	async fn new(expose: McpExpose, visibility: McpScopeVisibility) -> Self {
		let db = Db::connect("sqlite::memory:").await.unwrap();
		leptoskit_db::testing::create_tables(&db).await.unwrap();

		let mailbox = Mailbox::new();
		let auth = Auth::builder(&db, Keys::single("test", [7; 32]))
			.app_name("Notes")
			.origin(ORIGIN)
			.mailer(mailbox.clone())
			.build()
			.unwrap();
		let idp = Idp::builder(&db, &auth)
			.scopes::<NotesLevel>()
			.consent_page("/connect")
			.dynamic_registration(Registration::default())
			.resource("/mcp")
			.build()
			.unwrap();
		let rpc = leptoskit_rpc::server::Server::new(db.clone())
			.identify(auth.clone())
			.cli_approvals()
			.rate_limit(RateLimit::new());
		let mcp = Server::from_rpc(&rpc)
			.name("notes-mcp")
			.site_url(ORIGIN)
			.expose(expose)
			.auth(McpAuthMode::IdpAndPat)
			.scope_visibility(visibility)
			.levels::<NotesLevel>()
			.idp(&idp)
			.build()
			.unwrap();

		let router =
			Router::new()
				.merge(mcp.router())
				.merge(auth.router())
				.merge(idp.router())
				.layer(auth.layer())
				.merge(rpc.router().layer(auth.layer()).layer(
					axum::middleware::from_fn_with_state(
						mcp.pat_service().unwrap().clone(),
						leptoskit_mcp::pat::authorize_rpc,
					),
				))
				.layer(idp.layer())
				.layer(mcp.layer());

		Self {
			router,
			mcp,
			mailbox,
		}
	}

	async fn sign_in(&self, email: &str) -> String {
		let sent = self
			.router
			.clone()
			.oneshot(
				Request::post("/auth/email/send")
					.header(header::CONTENT_TYPE, "application/json")
					.header(header::ORIGIN, ORIGIN)
					.body(Body::from(json!({ "email": email }).to_string()))
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(sent.status(), StatusCode::NO_CONTENT);
		let mail = self.mailbox.latest_to(email).unwrap();
		let code = mail.subject.rsplit(' ').next().unwrap().to_owned();
		let verify = self
			.router
			.clone()
			.oneshot(
				Request::post("/auth/email/verify")
					.header(header::CONTENT_TYPE, "application/json")
					.header(header::ORIGIN, ORIGIN)
					.body(Body::from(
						json!({ "email": email, "code": code }).to_string(),
					))
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(verify.status(), StatusCode::OK);
		verify.headers()[header::SET_COOKIE]
			.to_str()
			.unwrap()
			.split(';')
			.next()
			.unwrap()
			.to_owned()
	}

	async fn oauth_token(
		&self,
		cookie: &str,
		requested: &str,
		approved: Option<&[&str]>,
	) -> String {
		self.oauth_token_for(cookie, requested, approved, "https://notes.example/mcp")
			.await
	}

	async fn oauth_token_for(
		&self,
		cookie: &str,
		requested: &str,
		approved: Option<&[&str]>,
		resource: &str,
	) -> String {
		let reg_resp = self
			.router
			.clone()
			.oneshot(
				Request::post("/oauth/register")
					.header(header::CONTENT_TYPE, "application/json")
					.body(Body::from(
						json!({
							"client_name": "AI Client",
							"token_endpoint_auth_method": "none",
							"redirect_uris": [CALLBACK],
							"scope": "notes:read notes:write"
						})
						.to_string(),
					))
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(reg_resp.status(), StatusCode::CREATED);
		let client: ClientRegistration = serde_json::from_value(json_body(reg_resp).await).unwrap();

		let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(VERIFIER.as_bytes()));
		let auth_url = format!(
			"/oauth/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}&\
			 code_challenge={challenge}&code_challenge_method=S256&resource={}",
			client.client_id,
			url::form_urlencoded::byte_serialize(CALLBACK.as_bytes()).collect::<String>(),
			url::form_urlencoded::byte_serialize(requested.as_bytes()).collect::<String>(),
			url::form_urlencoded::byte_serialize(resource.as_bytes()).collect::<String>(),
		);
		let redirect = self
			.router
			.clone()
			.oneshot(
				Request::get(&auth_url)
					.header(header::COOKIE, cookie)
					.body(Body::empty())
					.unwrap(),
			)
			.await
			.unwrap();
		let loc = redirect.headers()[header::LOCATION].to_str().unwrap();
		let handle = url::Url::parse(&format!("{ORIGIN}{loc}"))
			.unwrap()
			.query_pairs()
			.find(|(k, _)| k == "request")
			.unwrap()
			.1
			.into_owned();

		let mut consent_body = json!({ "request": handle, "approve": true });

		if let Some(scopes) = approved {
			consent_body["scopes"] = json!(scopes);
		}

		let decided = self
			.router
			.clone()
			.oneshot(
				Request::post("/oauth/consent")
					.header(header::COOKIE, cookie)
					.header(header::CONTENT_TYPE, "application/json")
					.header(header::ORIGIN, ORIGIN)
					.body(Body::from(consent_body.to_string()))
					.unwrap(),
			)
			.await
			.unwrap();
		let consent_redirect: ConsentRedirect =
			serde_json::from_value(json_body(decided).await).unwrap();
		let code = url::Url::parse(&consent_redirect.redirect_to)
			.unwrap()
			.query_pairs()
			.find(|(k, _)| k == "code")
			.unwrap()
			.1
			.into_owned();

		let form = url::form_urlencoded::Serializer::new(String::new())
			.append_pair("grant_type", "authorization_code")
			.append_pair("code", &code)
			.append_pair("redirect_uri", CALLBACK)
			.append_pair("code_verifier", VERIFIER)
			.append_pair("client_id", &client.client_id)
			.append_pair("resource", resource)
			.finish();
		let tok_resp = self
			.router
			.clone()
			.oneshot(
				Request::post("/oauth/token")
					.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
					.body(Body::from(form))
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(tok_resp.status(), StatusCode::OK);
		let tokens: TokenResponse = serde_json::from_value(json_body(tok_resp).await).unwrap();
		tokens.access_token
	}

	async fn pat(&self, cookie: &str, scope: &str) -> CreatedPersonalAccessToken {
		let created = self
			.router
			.clone()
			.oneshot(
				Request::post("/mcp-tokens")
					.header(header::COOKIE, cookie)
					.header(header::CONTENT_TYPE, "application/json")
					.header(header::ORIGIN, ORIGIN)
					.body(Body::from(
						json!({"name":"CLI","scopes":[scope]}).to_string(),
					))
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(created.status(), StatusCode::CREATED);
		serde_json::from_value(json_body(created).await).unwrap()
	}

	async fn revoke_pat(&self, cookie: &str, pat: &CreatedPersonalAccessToken) {
		let revoked = self
			.router
			.clone()
			.oneshot(
				Request::delete(format!("/mcp-tokens/{}", pat.summary.id))
					.header(header::COOKIE, cookie)
					.header(header::ORIGIN, ORIGIN)
					.body(Body::empty())
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(revoked.status(), StatusCode::NO_CONTENT);
	}

	async fn browser_notes(&self, cookie: &str) -> Value {
		let response = self
			.router
			.clone()
			.oneshot(
				Request::post("/rpc/browser_notes")
					.header(header::COOKIE, cookie)
					.header(header::ORIGIN, ORIGIN)
					.header(header::CONTENT_TYPE, "application/json")
					.body(Body::from("{}"))
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(response.status(), StatusCode::OK);
		json_body(response).await
	}

	async fn mcp_call(&self, bearer: &str, payload: Value) -> (StatusCode, Value) {
		let resp = self
			.router
			.clone()
			.oneshot(
				Request::post("/mcp")
					.header(header::AUTHORIZATION, format!("Bearer {bearer}"))
					.header(header::CONTENT_TYPE, "application/json")
					.body(Body::from(payload.to_string()))
					.unwrap(),
			)
			.await
			.unwrap();
		let status = resp.status();
		let body = json_body(resp).await;
		(status, body)
	}
}

async fn json_body(resp: axum::response::Response) -> Value {
	let bytes = resp.into_body().collect().await.unwrap().to_bytes();
	serde_json::from_slice(&bytes).unwrap_or(Value::Null)
}

#[tokio::test]
async fn expose_policy_annotated_vs_scoped_respects_hidden() {
	let annotated = E2eApp::new(McpExpose::Annotated, McpScopeVisibility::All).await;
	let annotated_names: Vec<String> = annotated
		.mcp
		.manifest()
		.tools
		.into_iter()
		.map(|t| t.name)
		.collect();
	assert!(annotated_names.contains(&"list_mcp_notes".to_owned()));
	assert!(annotated_names.contains(&"add_mcp_note".to_owned()));
	assert!(!annotated_names.contains(&"unannotated_scoped_op".to_owned()));
	assert!(!annotated_names.contains(&"hidden_scoped_op".to_owned()));

	let scoped = E2eApp::new(McpExpose::Scoped, McpScopeVisibility::All).await;
	let scoped_names: Vec<String> = scoped
		.mcp
		.manifest()
		.tools
		.into_iter()
		.map(|t| t.name)
		.collect();
	assert!(scoped_names.contains(&"unannotated_scoped_op".to_owned()));
	assert!(!scoped_names.contains(&"hidden_scoped_op".to_owned()));
}

#[tokio::test]
async fn oauth_downgraded_consent_step_up_and_rls_isolation_work() {
	let app = E2eApp::new(McpExpose::Annotated, McpScopeVisibility::Filtered).await;
	let ada_cookie = app.sign_in("ada@example.com").await;
	let bob_cookie = app.sign_in("bob@example.com").await;

	// Ada downgrades consent from Read+Write to Read only.
	let ada_read = app
		.oauth_token(&ada_cookie, "notes:read notes:write", Some(&["notes:read"]))
		.await;
	let (status, listed) = app
		.mcp_call(
			&ada_read,
			json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }),
		)
		.await;
	assert_eq!(status, StatusCode::OK);
	let tool_names: Vec<&str> = listed["result"]["tools"]
		.as_array()
		.unwrap()
		.iter()
		.map(|t| t["name"].as_str().unwrap())
		.collect();
	assert_eq!(tool_names, vec!["list_mcp_notes"]);

	// Calling write tool with read-only OAuth token returns in-band OAuth step-up challenge.
	let (_, step_up) = app
		.mcp_call(
			&ada_read,
			json!({
				"jsonrpc": "2.0",
				"id": 2,
				"method": "tools/call",
				"params": { "name": "add_mcp_note", "arguments": { "title": "blocked" } }
			}),
		)
		.await;
	assert_eq!(step_up["result"]["isError"], true);
	assert!(
		step_up["result"]["content"][0]["text"]
			.as_str()
			.unwrap()
			.contains("Re-authorize")
	);
	assert!(
		step_up["result"]["_meta"]["mcp/www_authenticate"][0]
			.as_str()
			.unwrap()
			.contains("scope=\"notes:write\"")
	);

	// Ada and Bob both get Write tokens and add private notes; RLS isolates them!
	let ada_write = app
		.oauth_token(
			&ada_cookie,
			"notes:read notes:write",
			Some(&["notes:write"]),
		)
		.await;
	let bob_write = app
		.oauth_token(
			&bob_cookie,
			"notes:read notes:write",
			Some(&["notes:write"]),
		)
		.await;

	let (_, added_ada) = app
		.mcp_call(
			&ada_write,
			json!({
				"jsonrpc": "2.0",
				"id": 3,
				"method": "tools/call",
				"params": { "name": "add_mcp_note", "arguments": { "title": "Ada secret" } }
			}),
		)
		.await;
	assert_eq!(
		added_ada["result"]["structuredContent"]["result"],
		"Ada secret"
	);

	let (_, added_bob) = app
		.mcp_call(
			&bob_write,
			json!({
				"jsonrpc": "2.0",
				"id": 4,
				"method": "tools/call",
				"params": { "name": "add_mcp_note", "arguments": { "title": "Bob secret" } }
			}),
		)
		.await;
	assert_eq!(
		added_bob["result"]["structuredContent"]["result"],
		"Bob secret"
	);

	// Write token cumulatively satisfies Read tool and sees ONLY the owner's rows via RLS!
	let (_, ada_notes) = app
		.mcp_call(
			&ada_write,
			json!({
				"jsonrpc": "2.0",
				"id": 5,
				"method": "tools/call",
				"params": { "name": "list_mcp_notes", "arguments": {} }
			}),
		)
		.await;
	assert_eq!(
		ada_notes["result"]["structuredContent"]["result"],
		json!(["Ada secret"])
	);

	let (_, bob_notes) = app
		.mcp_call(
			&bob_write,
			json!({
				"jsonrpc": "2.0",
				"id": 6,
				"method": "tools/call",
				"params": { "name": "list_mcp_notes", "arguments": {} }
			}),
		)
		.await;
	assert_eq!(
		bob_notes["result"]["structuredContent"]["result"],
		json!(["Bob secret"])
	);
}

#[tokio::test]
async fn personal_access_token_lifecycle_and_revocation_work() {
	let app = E2eApp::new(McpExpose::Annotated, McpScopeVisibility::All).await;
	let ada_cookie = app.sign_in("ada-pat@example.com").await;

	// 1. Mint a read-only PAT via first-party session cookie.
	let create_resp = app
		.router
		.clone()
		.oneshot(
			Request::post("/mcp-tokens")
				.header(header::COOKIE, &ada_cookie)
				.header(header::CONTENT_TYPE, "application/json")
				.header(header::ORIGIN, ORIGIN)
				.body(Body::from(
					json!({ "name": "Grok API", "scopes": ["notes:read"], "expiresInDays": 30 })
						.to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(create_resp.status(), StatusCode::CREATED);
	let created: CreatedPersonalAccessToken =
		serde_json::from_value(json_body(create_resp).await).unwrap();
	assert!(created.token.starts_with("pat_"));
	assert_eq!(created.summary.name, "Grok API");

	// 2. Listing PATs never exposes the raw token.
	let list_resp = app
		.router
		.clone()
		.oneshot(
			Request::get("/mcp-tokens")
				.header(header::COOKIE, &ada_cookie)
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(list_resp.status(), StatusCode::OK);
	let list_val = json_body(list_resp).await;
	assert!(!list_val.to_string().contains(&created.token));
	let summaries: Vec<PersonalAccessTokenSummary> = serde_json::from_value(list_val).unwrap();
	assert_eq!(summaries.len(), 1);

	// 3. PAT calls read tool cleanly and receives a tailored PAT step-up message on write tool.
	let (status, read_res) = app
		.mcp_call(
			&created.token,
			json!({
				"jsonrpc": "2.0",
				"id": 1,
				"method": "tools/call",
				"params": { "name": "list_mcp_notes", "arguments": {} }
			}),
		)
		.await;
	assert_eq!(status, StatusCode::OK);
	assert_eq!(read_res["result"]["structuredContent"]["result"], json!([]));

	let (_, pat_denied) = app
		.mcp_call(
			&created.token,
			json!({
				"jsonrpc": "2.0",
				"id": 2,
				"method": "tools/call",
				"params": { "name": "add_mcp_note", "arguments": { "title": "nope" } }
			}),
		)
		.await;
	assert_eq!(pat_denied["result"]["isError"], true);
	assert!(
		pat_denied["result"]["content"][0]["text"]
			.as_str()
			.unwrap()
			.contains("Personal Access Token")
	);

	// 4. A PAT cannot mint or manage other PATs.
	let pat_mint_attempt = app
		.router
		.clone()
		.oneshot(
			Request::post("/mcp-tokens")
				.header(header::AUTHORIZATION, format!("Bearer {}", created.token))
				.header(header::CONTENT_TYPE, "application/json")
				.body(Body::from(
					json!({ "name": "Escalated", "scopes": ["notes:write"] }).to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(pat_mint_attempt.status(), StatusCode::UNAUTHORIZED);

	// 5. Instant revocation via DELETE /mcp-tokens/{id} makes the PAT fail with 401 immediately.
	let revoke_resp = app
		.router
		.clone()
		.oneshot(
			Request::delete(format!("/mcp-tokens/{}", created.summary.id))
				.header(header::COOKIE, &ada_cookie)
				.header(header::ORIGIN, ORIGIN)
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(revoke_resp.status(), StatusCode::NO_CONTENT);

	let (revoked_status, _) = app
		.mcp_call(
			&created.token,
			json!({ "jsonrpc": "2.0", "id": 3, "method": "ping" }),
		)
		.await;
	assert_eq!(revoked_status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn rpc_pat_checks_every_scope_and_never_falls_back_to_the_cookie() {
	let app = E2eApp::new(McpExpose::Annotated, McpScopeVisibility::All).await;
	let ada = app.sign_in("ada-rpc@example.com").await;
	let bob = app.sign_in("bob-rpc@example.com").await;
	let pat = app.pat(&ada, "notes:read").await;
	let writer = app.pat(&ada, "notes:write").await;

	let rpc = |name: &str, token: Option<&str>, cookie: &str| {
		let mut request = Request::post(format!("/rpc/{name}"))
			.header(header::COOKIE, cookie)
			.header(header::ORIGIN, ORIGIN)
			.header(header::CONTENT_TYPE, "application/json");

		if let Some(token) = token {
			request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
		}
		let body = if name == "add_mcp_note" {
			r#"{"title":"Ada only"}"#
		} else {
			"{}"
		};

		app.router
			.clone()
			.oneshot(request.body(Body::from(body)).unwrap())
	};
	assert_eq!(
		rpc("add_mcp_note", Some(&writer.token), &bob)
			.await
			.unwrap()
			.status(),
		StatusCode::OK
	);
	assert_eq!(
		rpc("session_only", None, &bob).await.unwrap().status(),
		StatusCode::OK
	);
	let read = rpc("list_mcp_notes", Some(&pat.token), &bob).await.unwrap();
	assert_eq!(read.status(), StatusCode::OK);
	assert_eq!(json_body(read).await, json!(["Ada only"]));

	for name in ["session_only", "both_scopes", "add_mcp_note"] {
		assert_eq!(
			rpc(name, Some(&pat.token), &bob).await.unwrap().status(),
			StatusCode::FORBIDDEN
		);
	}

	for unknown in ["pat_unknown_and_not_a_real_token", "unknown"] {
		assert_eq!(
			rpc("list_mcp_notes", Some(unknown), &bob)
				.await
				.unwrap()
				.status(),
			StatusCode::UNAUTHORIZED
		);
	}

	app.revoke_pat(&ada, &pat).await;
	assert_eq!(
		rpc("list_mcp_notes", Some(&pat.token), &bob)
			.await
			.unwrap()
			.status(),
		StatusCode::UNAUTHORIZED
	);
}

fn build_notes_cli(dir: &std::path::Path) -> std::path::PathBuf {
	use std::path::PathBuf;

	use leptoskit_rpc::spec::SpecOptions;
	use leptoskit_rpc_codegen::GenerateOptions;
	use leptoskit_rpc_codegen::Scaffold;
	use leptoskit_rpc_codegen::TargetLanguage;

	let spec = leptoskit_rpc::spec::collect(&SpecOptions::new("Notes", "0.1.0")).unwrap();
	spec.generate_app_cli(&GenerateOptions::new(TargetLanguage::Cli, "notes-cli"))
		.unwrap()
		.write_to(dir, Scaffold::Full)
		.unwrap();
	let build = std::process::Command::new("cargo")
		.args(["build", "--message-format=json-render-diagnostics"])
		.current_dir(dir)
		.output()
		.unwrap();
	assert!(
		build.status.success(),
		"{}",
		String::from_utf8_lossy(&build.stderr)
	);
	String::from_utf8(build.stdout)
		.unwrap()
		.lines()
		.filter_map(|line| serde_json::from_str::<Value>(line).ok())
		.filter(|event| {
			event["reason"] == "compiler-artifact" && event["target"]["name"] == "notes-cli"
		})
		.find_map(|event| event["executable"].as_str().map(PathBuf::from))
		.expect("Cargo reported the notes-cli executable")
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "builds and runs a generated CLI against the SQLite app"]
async fn generated_cli_uses_scoped_pat_for_rpc() {
	let dir = tempfile::tempdir().unwrap();
	let binary = build_notes_cli(dir.path());
	let app = E2eApp::new(McpExpose::Annotated, McpScopeVisibility::All).await;
	let ada = app.sign_in("ada-cli@example.com").await;
	let bob = app.sign_in("bob-cli@example.com").await;
	let reader = app.pat(&ada, "notes:read").await;
	let writer = app.pat(&ada, "notes:write").await;
	let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();

	let origin = format!("http://{}", listener.local_addr().unwrap());
	// Simulate an ambient session on every CLI request. Only the bearer
	// may determine whose rows are visible, even after revocation.
	let cookie = header::HeaderValue::from_str(&bob).unwrap();
	let router = app.router.clone().layer(axum::middleware::map_request(
		move |mut request: Request<Body>| {
			request.headers_mut().insert(header::COOKIE, cookie.clone());
			async move { request }
		},
	));
	let server = tokio::spawn(async move {
		axum::serve(listener, router).await.unwrap();
	});

	let run = |pat: &CreatedPersonalAccessToken, args: &[&str], exit: i32| {
		let output = std::process::Command::new(&binary)
			.args(["--server-url", &origin, "notes"])
			.args(args)
			.env("XDG_CONFIG_HOME", dir.path())
			.env("NOTES_CLI_TOKEN", &pat.token)
			.env("NOTES_CLI_TOKEN_ORIGIN", &origin)
			.output()
			.unwrap();
		let stdout = String::from_utf8(output.stdout).unwrap();
		let stderr = String::from_utf8(output.stderr).unwrap();
		assert!(!stdout.contains(&pat.token) && !stderr.contains(&pat.token));
		assert_eq!(output.status.code(), Some(exit), "{args:?} {stderr}");

		if exit == 0 {
			Ok(serde_json::from_str::<Value>(&stdout).unwrap())
		} else {
			assert!(stdout.is_empty());
			Err(stderr)
		}
	};
	assert_eq!(
		run(&writer, &["add", "--title", "Ada only"], 0).unwrap(),
		"Ada only"
	);
	assert!(
		run(&reader, &["add", "--title", "refused"], 4)
			.unwrap_err()
			.contains("HTTP 403")
	);
	let notes = run(&reader, &["list"], 0).unwrap();

	assert_eq!(notes, json!(["Ada only"]));
	let (status, listed) = app
		.mcp_call(
			&reader.token,
			json!({
				"jsonrpc": "2.0", "id": 1, "method": "tools/call",
				"params": {"name": "list_mcp_notes", "arguments": {}}
			}),
		)
		.await;
	assert_eq!(status, StatusCode::OK);
	assert_eq!(listed["result"]["structuredContent"]["result"], notes);
	assert_eq!(app.browser_notes(&ada).await, notes);
	assert_eq!(app.browser_notes(&bob).await, json!([]));

	let publish = ["publish", "--title", "Reviewed", "--json"];
	let stderr = run(&writer, &publish, 7).unwrap_err();
	let challenge: Value = serde_json::from_str(&stderr).unwrap();
	let error = &challenge["error"];
	assert_eq!(error["code"], "approval_required");
	let id = error["approval_id"].as_str().unwrap();
	let path = format!("/rpc/-/approvals/{id}");
	assert_eq!(error["review_url"], format!("{origin}{path}"));

	let html = app.review_page(&path, &ada).await;
	assert!(html.contains("Publish Reviewed?"));
	assert_eq!(
		app.review(&path, &ada, Some(approval_nonce(&html)))
			.await
			.status(),
		StatusCode::OK
	);
	assert_eq!(app.browser_notes(&ada).await, notes);

	let retry = ["publish", "--title", "Reviewed", "--json", "--approval", id];
	assert_eq!(
		run(&writer, &retry, 0).unwrap(),
		json!({"ok": true, "result": "Reviewed"})
	);
	let replay = run(&writer, &retry, 4).unwrap_err();
	assert_eq!(
		serde_json::from_str::<Value>(&replay).unwrap()["error"]["code"],
		"forbidden"
	);
	let saved = app.browser_notes(&ada).await;
	let saved = saved.as_array().unwrap();
	assert_eq!(saved.len(), 2);
	assert!(saved.contains(&json!("Reviewed")));

	assert_eq!(app.browser_notes(&bob).await, json!([]));

	app.revoke_pat(&ada, &reader).await;
	assert!(run(&reader, &["list"], 3).unwrap_err().contains("HTTP 401"));
	server.abort();
}

/// A service calling this route must never inherit the accompanying cookie.
#[api(scope = NotesLevel::Read)]
#[leptoskit_rpc::query]
pub async fn has_person(cx: &leptoskit_rpc::QueryCx) -> leptoskit_rpc::Result<bool> {
	Ok(cx.get::<SignedIn>().is_some())
}

#[tokio::test]
async fn rpc_pat_middleware_preserves_verified_user_and_service_grants() {
	let app = E2eApp::new(McpExpose::Annotated, McpScopeVisibility::All).await;
	let cookie = app.sign_in("user-rpc@example.com").await;
	let user = app
		.oauth_token_for(&cookie, "notes:read", None, ORIGIN)
		.await;
	let mcp = app.oauth_token(&cookie, "notes:read", None).await;
	let registration = app
		.router
		.clone()
		.oneshot(
			Request::post("/oauth/register")
				.header(header::CONTENT_TYPE, "application/json")
				.body(Body::from(
					json!({
						"grant_types":["client_credentials"],
						"response_types":[],
						"token_endpoint_auth_method":"client_secret_post",
						"scope":"notes:read",
					})
					.to_string(),
				))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(registration.status(), StatusCode::CREATED);
	let client: ClientRegistration = serde_json::from_value(json_body(registration).await).unwrap();
	let form = url::form_urlencoded::Serializer::new(String::new())
		.append_pair("grant_type", "client_credentials")
		.append_pair("client_id", &client.client_id)
		.append_pair("client_secret", client.client_secret.as_deref().unwrap())
		.finish();

	let response = app
		.router
		.clone()
		.oneshot(
			Request::post("/oauth/token")
				.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
				.body(Body::from(form))
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(response.status(), StatusCode::OK);
	let service: TokenResponse = serde_json::from_value(json_body(response).await).unwrap();
	let call = |token: &str| {
		app.router.clone().oneshot(
			Request::post("/rpc/has_person")
				.header(header::COOKIE, &cookie)
				.header(header::AUTHORIZATION, format!("Bearer {token}"))
				.header(header::CONTENT_TYPE, "application/json")
				.body(Body::from("{}"))
				.unwrap(),
		)
	};
	assert_eq!(json_body(call(&user).await.unwrap()).await, json!(true));
	assert_eq!(
		json_body(call(&service.access_token).await.unwrap()).await,
		json!(false)
	);
	assert_eq!(call(&mcp).await.unwrap().status(), StatusCode::UNAUTHORIZED);
}

impl E2eApp {
	async fn publish(
		&self,
		token: &str,
		title: &str,
		approval: Option<&str>,
	) -> axum::response::Response {
		let mut request = Request::post("/rpc/publish_note")
			.header(header::CONTENT_TYPE, "application/json")
			.header(header::AUTHORIZATION, format!("Bearer {token}"));

		if let Some(id) = approval {
			request = request.header("LeptosKit-Approval", id);
		}

		self.router
			.clone()
			.oneshot(
				request
					.body(Body::from(json!({"title": title}).to_string()))
					.unwrap(),
			)
			.await
			.unwrap()
	}

	async fn review(
		&self,
		path: &str,
		cookie: &str,
		approve: Option<&str>,
	) -> axum::response::Response {
		let (request, body) = match approve {
			Some(nonce) => (
				Request::post(path)
					.header(header::CONTENT_TYPE, "application/x-www-form-urlencoded"),
				Body::from(format!("approve={nonce}")),
			),
			None => (Request::get(path), Body::empty()),
		};

		self.router
			.clone()
			.oneshot(
				request
					.header(header::ORIGIN, ORIGIN)
					.header(header::COOKIE, cookie)
					.body(body)
					.unwrap(),
			)
			.await
			.unwrap()
	}

	async fn review_page(&self, path: &str, cookie: &str) -> String {
		let page = self.review(path, cookie, None).await;
		assert_eq!(page.status(), StatusCode::OK);
		assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
		String::from_utf8(
			page.into_body()
				.collect()
				.await
				.unwrap()
				.to_bytes()
				.to_vec(),
		)
		.unwrap()
	}

	async fn notes(&self, cookie: &str) -> Value {
		let response = self
			.router
			.clone()
			.oneshot(
				Request::post("/rpc/list_mcp_notes")
					.header(header::COOKIE, cookie)
					.header(header::ORIGIN, ORIGIN)
					.body(Body::from("{}"))
					.unwrap(),
			)
			.await
			.unwrap();
		assert_eq!(response.status(), StatusCode::OK);
		json_body(response).await
	}
}

fn approval_nonce(html: &str) -> &str {
	html.split_once("name=\"approve\" value=\"")
		.unwrap()
		.1
		.split('"')
		.next()
		.unwrap()
}

#[tokio::test]
async fn only_the_grant_owner_can_approve_one_exact_cli_write() {
	let app = E2eApp::new(McpExpose::Annotated, McpScopeVisibility::Filtered).await;
	let ada = app.sign_in("ada@notes.example").await;
	let bob = app.sign_in("bob@notes.example").await;
	let token = app
		.oauth_token_for(
			&ada,
			"notes:read notes:write",
			Some(&["notes:write"]),
			ORIGIN,
		)
		.await;
	let title = "A note <script>alert(1)</script>";
	let response = app.publish(&token, title, None).await;
	assert_eq!(response.status(), StatusCode::PRECONDITION_REQUIRED);
	let challenge = json_body(response).await;

	assert_eq!(challenge["code"], "approval_required");
	assert_eq!(challenge["expires_in"], 300);
	let id = challenge["approval_id"].as_str().unwrap();
	assert_eq!(id.len(), 32);
	let path = challenge["approval_path"].as_str().unwrap();
	assert_eq!(path, format!("/rpc/-/approvals/{id}"));

	for invalid in [id, "yes", "00000000000000000000000000000000"] {
		assert_eq!(
			app.publish(&token, title, Some(invalid)).await.status(),
			StatusCode::FORBIDDEN
		);
	}

	assert_eq!(
		app.review(path, &bob, None).await.status(),
		StatusCode::FORBIDDEN
	);
	let bearer = app
		.router
		.clone()
		.oneshot(
			Request::get(path)
				.header(header::AUTHORIZATION, format!("Bearer {token}"))
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(bearer.status(), StatusCode::FORBIDDEN);
	let html = app.review_page(path, &ada).await;
	assert!(html.contains("Publish A note &lt;script&gt;"));
	assert!(html.contains("publish_note"));
	assert!(html.contains("A note &lt;script&gt;"));
	assert!(!html.contains("<script>"));

	let nonce = approval_nonce(&html);
	assert_eq!(
		app.review(path, &ada, Some(id)).await.status(),
		StatusCode::FORBIDDEN
	);
	assert_eq!(
		app.review(path, &bob, Some(nonce)).await.status(),
		StatusCode::FORBIDDEN
	);
	assert_eq!(
		app.review(path, &ada, Some(nonce)).await.status(),
		StatusCode::OK
	);
	assert_eq!(
		app.review(path, &ada, Some(nonce)).await.status(),
		StatusCode::FORBIDDEN
	);

	let other = app
		.oauth_token_for(
			&ada,
			"notes:read notes:write",
			Some(&["notes:write"]),
			ORIGIN,
		)
		.await;
	assert_eq!(
		app.publish(&other, title, Some(id)).await.status(),
		StatusCode::FORBIDDEN
	);
	assert_eq!(
		app.publish(&token, "different", Some(id)).await.status(),
		StatusCode::FORBIDDEN
	);
	assert_eq!(app.notes(&ada).await, json!([]));
	assert_eq!(
		app.publish(&token, title, Some(id)).await.status(),
		StatusCode::OK
	);
	assert_eq!(
		app.publish(&token, title, Some(id)).await.status(),
		StatusCode::FORBIDDEN
	);
	assert_eq!(app.notes(&ada).await, json!([title]));
	assert_eq!(app.notes(&bob).await, json!([]));
}
