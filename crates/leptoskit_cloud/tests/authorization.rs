//! The authorisation matrix, from the table in `access::OPERATIONS`: every
//! operation, called by a person with each role, by that person through
//! the CLI, by someone with a role on one project beside it, by a token
//! each role made with each scope it may give, bound to a project and not,
//! and by nobody, is answered exactly as the table says. The operations the server serves must be the table's, so a new
//! operation without a decided permission fails here.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::collections::BTreeSet;

use leptoskit_cloud::access::OPERATIONS;
use leptoskit_cloud::access::Permission;
use leptoskit_cloud::access::ProjectRole;
use leptoskit_cloud::access::Requirement;
use leptoskit_cloud::access::Role;
use leptoskit_cloud::access::TokenScope;
use serde_json::Value;
use serde_json::json;
use support::App;
use support::As;
use support::shipping;

/// Every operation the server serves has a row in the table, and every row
/// is served: the inventory is what the server's router mounts, the
/// toolkit's own `rpc.*` operations included, with nothing filtered out.
#[test]
fn the_table_names_every_served_operation() {
	let served: BTreeSet<String> = leptoskit_rpc::server::registrations_in(None)
		.expect("no two operations share a name")
		.iter()
		.map(|registration| registration.name.to_owned())
		.collect();
	let table: BTreeSet<String> = OPERATIONS
		.iter()
		.map(|(name, _)| (*name).to_owned())
		.collect();
	assert_eq!(
		served, table,
		"every served operation needs a row in access::OPERATIONS"
	);
}

/// The OpenAPI document publishes the same operations: none is served
/// without being described, or described without being served.
#[tokio::test]
async fn the_openapi_document_publishes_what_is_served() {
	let app = support::app().await;
	let spec = app.get("/openapi.json", As::Nobody).await;
	let spec = spec.expect(200).json();
	let published: BTreeSet<String> = spec["paths"]
		.as_object()
		.expect("paths")
		.keys()
		.filter_map(|path| path.strip_prefix("/rpc/"))
		.map(ToOwned::to_owned)
		.collect();
	let served: BTreeSet<String> = leptoskit_rpc::server::registrations_in(None)
		.expect("no two operations share a name")
		.iter()
		.map(|registration| registration.name.to_owned())
		.collect();
	assert!(
		published.is_subset(&served),
		"published but not served: {:?}",
		published.difference(&served).collect::<Vec<_>>()
	);
}

/// Who the matrix calls as: always for a member with a role.
#[derive(Clone, Copy, Debug)]
enum Caller {
	/// The member, signed in with a session.
	Person(Role),
	/// The member, signed in with a session, who was also given a role on
	/// the project `web`.
	OnWeb(Role, ProjectRole),
	/// The member, through the first-party CLI's device-flow access token.
	Cli(Role),
	/// An API token the member made, with one scope, bound to the project
	/// `web` or to none. Only owners and admins make tokens, so a member
	/// with another role made it as an owner and was demoted since, which
	/// is how such a token comes to be.
	Token {
		maker: Role,
		scope: TokenScope,
		bound: bool,
	},
}

impl Caller {
	/// The role of the member the caller acts for.
	const fn role(self) -> Role {
		match self {
			Self::Person(role)
			| Self::OnWeb(role, _)
			| Self::Cli(role)
			| Self::Token { maker: role, .. } => role,
		}
	}

	/// What the caller is on the project `web`.
	const fn on_web(self) -> Option<ProjectRole> {
		let given = match self {
			Self::OnWeb(_, given) => Some(given),
			Self::Person(_) | Self::Cli(_) | Self::Token { .. } => None,
		};

		ProjectRole::stronger(self.role().in_projects(), given)
	}

	/// Whether the caller deletes `web`, last, since they can't delete any
	/// other project: a token bound to it can't, nor can someone who is
	/// only an admin there.
	const fn deletes_web(self) -> bool {
		matches!(self, Self::Token { bound: true, .. } | Self::OnWeb(..))
	}

	/// How the toolkit's own `rpc.*` operations see the caller.
	const fn who(self) -> Who {
		match self {
			Self::Person(_) | Self::OnWeb(..) => Who::Person,
			Self::Cli(_) => Who::Cli,
			Self::Token { .. } => Who::Token,
		}
	}

	/// Every token the matrix calls with: each role, with each scope, bound
	/// and unbound (environment-bound scopes `test_data` and `test_canary`
	/// are always bound to a project and environment).
	fn tokens() -> Vec<Self> {
		let mut tokens = Vec::new();

		for maker in Role::ALL {
			for scope in TokenScope::ALL {
				let bounds: &[bool] = if scope.requires_environment() {
					&[true]
				} else {
					&[false, true]
				};

				for &bound in bounds {
					tokens.push(Self::Token {
						maker,
						scope,
						bound,
					});
				}
			}
		}

		tokens
	}
}

/// How the toolkit's own `rpc.*` operations see a caller. They know
/// nothing of the cloud's organisations or tokens: a session is its person,
/// an API token is nobody, and the CLI's access token is refused by the
/// OAuth layer, since it is only for the cloud's operations.
#[derive(Clone, Copy, Debug)]
enum Who {
	Nobody,
	Person,
	Cli,
	Token,
}

/// What a call should get.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Outcome {
	/// An answer with this status, whatever it says.
	Answered(u16),
	/// An answer with this status and exactly this body.
	Body(u16, &'static str),
	/// A refusal with this status, whose message starts with this code.
	Refused(u16, &'static str),
}

impl Outcome {
	fn matches(self, answer: &support::Answer) -> bool {
		match self {
			Self::Answered(status) => answer.status == status,
			Self::Body(status, body) => answer.status == status && answer.text == body,
			Self::Refused(status, code) => {
				answer.status == status && answer.message().starts_with(code)
			}
		}
	}
}

/// What the table, with the roles' and scopes' predicates, says `caller`
/// gets from `operation`, in the order the server checks: whether they see
/// the project, a token for what only a person may do, then the member's
/// role, then the token's scopes, then its project binding.
fn expected(caller: Caller, operation: &str, requirement: Requirement) -> Outcome {
	let token = match caller {
		Caller::Token { scope, bound, .. } => Some((scope, bound)),
		Caller::Person(_) | Caller::OnWeb(..) | Caller::Cli(_) => None,
	};

	let permission = match requirement {
		Requirement::Builtin => return builtin(operation, caller.who()),
		Requirement::Worker => return Outcome::Refused(403, "worker_required"),

		Requirement::Operator | Requirement::Person if token.is_some() => {
			return Outcome::Refused(403, "person_required");
		}
		Requirement::Operator => return Outcome::Refused(403, "operator_required"),
		// The matrix's invitation and cloud invite are nobody's: a person gets
		// as far as finding that out.
		Requirement::Person if matches!(operation, "accept_invitation" | "redeem_cloud_invite") => {
			return Outcome::Answered(404);
		}

		// Nor has it a relay: see `Scope` below.
		Requirement::Person if operation == "open_review" => {
			return Outcome::Refused(409, "reviews_unavailable");
		}

		// The matrix's control plane isn't invite-only, so it has no
		// waitlist.
		Requirement::Person if operation == "join_waitlist" => {
			return Outcome::Refused(409, "waitlist_closed");
		}

		// A pairing code is its own credential: whoever holds the fixture's
		// pairs a worker with it.
		Requirement::Pairing | Requirement::SignedIn | Requirement::Person => {
			return Outcome::Answered(200);
		}
		// The matrix's control plane has no relay: a caller who may share a
		// review gets as far as finding that out.
		Requirement::Scope(permission) => {
			return match token {
				Some((scope, _)) if !scope.allows(permission) => {
					Outcome::Refused(403, "insufficient_scope")
				}

				_ => Outcome::Refused(409, "reviews_unavailable"),
			};
		}
		Requirement::Organization(permission) | Requirement::Project(permission) => permission,
	};

	if matches!(requirement, Requirement::Project(_)) && caller.on_web().is_none() {
		return Outcome::Refused(404, "project_not_found");
	}

	if token.is_some() && permission.requires_person() {
		return Outcome::Refused(403, "person_required");
	}

	let allowed = match requirement {
		Requirement::Project(_) if permission.is_project_level() => {
			caller.on_web().is_some_and(|role| role.allows(permission))
		}

		_ => caller.role().allows(permission),
	};

	if !allowed {
		return Outcome::Refused(403, "insufficient_role");
	}

	match token {
		Some((scope, _)) if !scope.allows(permission) => {
			Outcome::Refused(403, "insufficient_scope")
		}

		Some((_, true)) if !permission.reaches_project_tokens() => {
			Outcome::Refused(403, "project_token")
		}

		// The fixture's production has its first deployment under way: a
		// caller who may roll back gets as far as finding that out.
		_ if operation == "rollback" => Outcome::Refused(409, "deployment_in_flight"),
		// The fixture's DNS holds no challenge record: a caller who may
		// verify gets as far as finding that out.
		_ if operation == "verify_domain" => Outcome::Refused(409, "domain_not_verified"),
		// The fixture's staging has no database, and so no backup: a caller
		// who may take or restore one gets as far as finding that out.
		// The matrix's control plane has no price catalogue: a caller who
		// may set a cap gets as far as finding that out.
		_ if operation == "set_spend_cap" || operation == "estimate" => {
			Outcome::Refused(409, "unpriced")
		}

		// It takes no payment either: a caller who may manage the bill gets
		// as far as finding that out.
		_ if matches!(
			operation,
			"checkout"
				| "portal" | "solana_subscription_prepare"
				| "solana_subscription_verify"
				| "solana_subscription_cancel_prepare"
				| "solana_subscription_resume_prepare"
		) =>
		{
			Outcome::Refused(409, "payments_unavailable")
		}

		_ if operation == "create_backup" => Outcome::Refused(409, "no_database"),

		_ if operation == "restore_backup" => Outcome::Refused(404, "backup_not_found"),
		_ if matches!(
			operation,
			"publish_codepush_release" | "publish_native_release"
		) =>
		{
			Outcome::Refused(404, "upload_not_found")
		}

		_ if operation == "set_native_release_rollout" => {
			Outcome::Refused(404, "release_not_found")
		}

		_ => Outcome::Answered(200),
	}
}

/// A 32-pixel clear square, the smallest picture the cloud keeps, in base64.
const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAACAAAAAgCAYAAABzenr0AAAAGklEQVR42u3BAQEAAACCIP+vbkhAAQAAAO8GECAAAcm1w7EAAAAASUVORK5CYII=";

/// What the toolkit's own operations answer `who`. They reach no
/// organisation, so roles, scopes, and bindings change nothing, and they
/// find nothing: the cloud writes no notices and enqueues no jobs, and it
/// forwards nobody's identity to a service.
fn builtin(operation: &str, who: Who) -> Outcome {
	if matches!(who, Who::Cli) {
		return Outcome::Body(403, r#"{"error":"insufficient_scope"}"#);
	}

	match operation {
		"rpc.inbox" => Outcome::Body(200, r#"{"notices":[],"unread":0}"#),
		"rpc.mark_read" => Outcome::Refused(404, "no such notice"),
		"rpc.mark_all_read" if matches!(who, Who::Person) => Outcome::Body(200, "0"),
		"rpc.mark_all_read" => Outcome::Refused(401, "sign in to read your notices"),
		"rpc.job_status" | "rpc.cancel_job" => Outcome::Refused(404, "no such job"),
		"rpc.service_token" => Outcome::Body(200, "null"),
		other => panic!("`{other}` has no expected answer in the matrix: add one"),
	}
}

/// One organisation set up for one caller, with something for every
/// operation to act on.
struct Fixture {
	app: App,
	owner: String,
	organization: String,
	web_id: uuid::Uuid,
	/// The caller's credential: a session cookie, or a bearer value.
	credential: String,
	caller: Caller,
	extra_account: String,
	/// A contributor's account, with no role on any project.
	contributor_account: String,
	pending_invitation: String,
	token_id: String,
	/// A live pairing code for a build worker.
	pairing_code: String,
	/// An archive begun and uploaded, waiting for `complete_upload`.
	pending_digest: String,
	/// An archive ready to deploy.
	ready_digest: String,
	/// A publish of production, queued.
	publication: String,
}

/// What [`Arranging::shipping`] made.
struct Shipping {
	pairing_code: String,
	pending_digest: String,
	ready_digest: String,
	/// A publish of production, queued.
	publication: String,
}

/// An organisation being arranged, as its owner sees it.
#[derive(Clone, Copy)]
struct Arranging<'a> {
	app: &'a App,
	owner: &'a str,
	organization: &'a str,
}

impl Arranging<'_> {
	fn as_owner(&self) -> As<'_> {
		As::Session(self.owner)
	}

	/// The projects `web` and `doomed`, and on `web` the environments
	/// `staging` and `doomed-env`, for the project operations to act on.
	async fn projects(self) -> uuid::Uuid {
		let web = self
			.app
			.project(self.as_owner(), self.organization, "web")
			.await;
		self.app
			.project(self.as_owner(), self.organization, "doomed")
			.await;

		for name in ["staging", "doomed-env"] {
			self.app
				.call(
					"create_environment",
					json!({
						"organization": self.organization,
						"project": "web",
						"name": name,
						"kind": "staging",
					}),
					self.as_owner(),
				)
				.await
				.expect(200);
		}

		serde_json::from_value(web["project"]["id"].clone()).expect("web's project ID")
	}

	/// A cluster for `web` to run on, a pairing code, an archive waiting to be
	/// completed, and one ready, deployed to `web`'"'"'s production as #1,
	/// which stays queued: no worker takes it.
	async fn shipping(self) -> Shipping {
		let ops = shipping::operator(self.app).await;
		shipping::register_cluster(self.app, &ops, "eu-one").await;
		let issued = self
			.app
			.call(
				"issue_pairing",
				json!({ "role": "build" }),
				As::Session(&ops),
			)
			.await;
		let pairing_code = issued.expect(200).json()["code"]
			.as_str()
			.expect("a code")
			.to_owned();
		let ready_digest = shipping::upload(
			self.app,
			self.as_owner(),
			self.organization,
			"web",
			b"ready",
		)
		.await;
		let pending = b"pending";
		let began =
			shipping::begin(self.app, self.as_owner(), self.organization, "web", pending).await;

		let ticket = began.expect(200).json()["ticket"].clone();
		assert_eq!(shipping::put(self.app, &ticket, pending).await, 200);
		self.app
			.call(
				"deploy",
				json!({
					"organization": self.organization,
					"project": "web",
					"environment": "production",
					"source": { "kind": "upload", "archive": ready_digest },
				}),
				self.as_owner(),
			)
			.await
			.expect(200);
		let publication = self
			.app
			.call(
				"publish",
				json!({
					"organization": self.organization,
					"project": "web",
					"environment": "production",
					"archive": ready_digest,
					"stores": ["firefox"],
				}),
				self.as_owner(),
			)
			.await
			.expect(200)
			.json()["id"]
			.as_str()
			.expect("an id")
			.to_owned();

		Shipping {
			pairing_code,
			publication,
			pending_digest: shipping::digest_of(pending),
			ready_digest,
		}
	}

	/// Invites someone as a viewer, and returns the invitation's ID.
	async fn pending_invitation(self) -> String {
		self.app
			.invite(
				self.as_owner(),
				self.organization,
				"pending@example.com",
				"viewer",
			)
			.await;
		self.app
			.call(
				"invitations",
				json!({ "organization": self.organization }),
				self.as_owner(),
			)
			.await
			.json()[0]["id"]
			.as_str()
			.expect("an invitation")
			.to_owned()
	}

	/// A session for someone with `role`: the owner's, or a member who joins
	/// with it.
	async fn member(self, role: Role) -> String {
		if role == Role::Owner {
			return self.owner.to_owned();
		}

		self.app
			.join(
				self.as_owner(),
				self.organization,
				"member@example.com",
				role.as_str(),
			)
			.await
	}

	/// `caller`'s credential: a session cookie, or a bearer value.
	async fn credential(self, caller: Caller) -> String {
		match caller {
			Caller::Person(role) => self.member(role).await,
			Caller::OnWeb(role, on_web) => {
				let member = self.member(role).await;
				self.app
					.call(
						"set_project_access",
						json!({
							"organization": self.organization,
							"project": "web",
							"person": "member@example.com",
							"role": on_web.as_str(),
						}),
						self.as_owner(),
					)
					.await
					.expect(200);
				member
			}
			Caller::Cli(role) => {
				let member = self.member(role).await;
				self.app.cli_access(&member).await
			}
			Caller::Token {
				maker,
				scope,
				bound,
			} => self.token(maker, scope, bound).await,
		}
	}

	/// A token with `scope` whose maker has `maker`'s role now. Only owners
	/// and admins make tokens, so its maker makes it as an owner and is
	/// given `maker`'s role afterwards.
	async fn token(self, maker: Role, scope: TokenScope, bound: bool) -> String {
		let session = if maker == Role::Owner {
			self.owner.to_owned()
		} else {
			self.app
				.join(
					self.as_owner(),
					self.organization,
					"member@example.com",
					"owner",
				)
				.await
		};

		let (value, _) = if scope.requires_environment() {
			let env_name = if scope == TokenScope::TestCanary {
				"production"
			} else {
				"staging"
			};

			let created = self
				.app
				.call(
					"create_test_mcp_token",
					json!({
						"organization": self.organization,
						"project": "web",
						"environment": env_name,
						"name": format!("matrix-{}-{env_name}", scope.name()),
						"expires_in_hours": 24,
					}),
					As::Session(&session),
				)
				.await
				.expect(200)
				.json();
			(
				created["value"].as_str().expect("a value").to_owned(),
				created["token"]["id"].as_str().expect("an id").to_owned(),
			)
		} else {
			self.app
				.token(
					As::Session(&session),
					self.organization,
					&[scope.name()],
					bound.then_some("web"),
				)
				.await
		};

		if maker != Role::Owner {
			let account = self.app.account(As::Session(&session)).await;
			self.app
				.call(
					"set_member_role",
					json!({
						"organization": self.organization,
						"account": account,
						"role": maker.as_str(),
					}),
					self.as_owner(),
				)
				.await
				.expect(200);
		}

		value
	}
}

impl Fixture {
	async fn new(caller: Caller) -> Self {
		let app = support::app().await;
		let owner = app.sign_in("owner@example.com").await;
		let organization = app.personal(As::Session(&owner)).await;
		let arranging = Arranging {
			app: &app,
			owner: &owner,
			organization: &organization,
		};
		let web_id = arranging.projects().await;
		let extra = app
			.join(
				As::Session(&owner),
				&organization,
				"extra@example.com",
				"viewer",
			)
			.await;
		let extra_account = app.account(As::Session(&extra)).await;
		let contributor = app
			.join(
				As::Session(&owner),
				&organization,
				"contributor@example.com",
				"contributor",
			)
			.await;

		let contributor_account = app.account(As::Session(&contributor)).await;
		let pending_invitation = arranging.pending_invitation().await;

		let (_, token_id) = app
			.token(As::Session(&owner), &organization, &["read"], None)
			.await;
		let shipping = arranging.shipping().await;
		let credential = arranging.credential(caller).await;

		Self {
			app,
			owner,
			organization,
			web_id,
			credential,
			caller,
			extra_account,
			contributor_account,
			pending_invitation,
			token_id,
			pairing_code: shipping.pairing_code,
			pending_digest: shipping.pending_digest,
			ready_digest: shipping.ready_digest,
			publication: shipping.publication,
		}
	}

	fn as_caller(&self) -> As<'_> {
		match self.caller {
			Caller::Person(_) | Caller::OnWeb(..) => As::Session(&self.credential),
			Caller::Cli(_) | Caller::Token { .. } => As::Bearer(&self.credential),
		}
	}

	/// The organisation's ID, as an operator's quote names it.
	async fn organization_id(&self) -> uuid::Uuid {
		let slug = self.organization.as_str();
		leptoskit_auth::Organization::query()
			.filter(|row| row.slug.eq(slug))
			.one(&self.app.system())
			.await
			.expect("the organisation")
			.id
			.uuid()
	}

	/// Valid arguments for `operation`, so an allowed call succeeds.
	#[expect(
		clippy::too_many_lines,
		reason = "one arm per operation: the matrix's table of arguments"
	)]
	async fn args(&self, operation: &str) -> Value {
		let organization = self.organization.as_str();
		let doomed = if self.caller.deletes_web() {
			"web"
		} else {
			"doomed"
		};

		let nothing = "00000000-0000-0000-0000-000000000000";

		match operation {
			"rpc.inbox" => json!({ "limit": 10 }),
			"rpc.mark_read" | "rpc.job_status" | "rpc.cancel_job" => json!({ "id": nothing }),
			"set_organization_limits" => json!({"id": nothing, "previous": {}, "overrides": {}}),
			"admit_from_waitlist" => json!({ "entry": nothing }),
			"rpc.mark_all_read"
			| "whoami"
			| "organizations"
			| "claim"
			| "clusters"
			| "workers"
			| "jobs"
			| "plans"
			| "cloud_invites"
			| "plan_grants"
			| "operator_catalogue"
			| "set_price_catalogue"
			| "waitlist"
			| "join_waitlist"
			| "share_review"
			| "cluster_environments"
			| "notification_tenants"
			| "report_notifications"
			| "analytics_tenants"
			| "report_analytics"
			| "reconcile_solana_collections"
			| "solana_collectible_subscriptions" => json!({}),
			"rpc.service_token" => json!({ "service": "billing" }),
			"open_review" => json!({ "review": "r-abcdefghij234567klmn" }),
			"admit_reviewer" => json!({ "review": "r-abcdefghij234567klmn", "entry": "" }),
			"create_organization" => json!({ "slug": "new-team", "name": "New team" }),
			"accept_invitation" => json!({ "token": "0".repeat(64) }),
			"redeem_cloud_invite" => {
				json!({ "code": format!("lki_{}_{}", "0".repeat(8), "0".repeat(32)) })
			}
			"members"
			| "organization_limits"
			| "revoke_plan_grant"
			| "projects"
			| "invitations"
			| "tokens"
			| "in_flight"
			| "organization_access"
			| "solana_subscription_cancel_prepare"
			| "solana_subscription_resume_prepare"
			| "remove_organization_picture"
			| "apple_push_key"
			| "remove_apple_push_key" => {
				json!({ "organization": organization })
			}
			"invite_member" => {
				json!({ "organization": organization, "email": "new@example.com", "role": "viewer" })
			}
			"revoke_invitation" => {
				json!({ "organization": organization, "invitation": self.pending_invitation })
			}
			"set_member_role" => {
				json!({
					"organization": organization,
					"account": self.extra_account,
					"role": "developer",
				})
			}
			"remove_member" => {
				json!({ "organization": organization, "account": self.extra_account })
			}
			"set_project_collection" => json!({
				"organization": organization, "project": "web", "project_id": self.web_id, "revision": 0,
				"change": { "analytics": false, "crashes": false },
			}),
			// Whoever may take it back may give it, and gave it just before.
			"set_project_access" => {
				json!({
					"organization": organization,
					"project": "web",
					"person": self.contributor_account,
					"role": "viewer",
				})
			}
			"remove_project_access" => {
				json!({
					"organization": organization,
					"project": "web",
					"person": "contributor@example.com",
				})
			}
			// Only the name, so the slug the other rows name stays.
			"rename_organization" => json!({ "organization": organization, "name": "Renamed" }),
			"set_organization_picture" => json!({ "organization": organization, "png": PNG }),
			"set_apple_push_key" => {
				json!({
					"organization": organization,
					"team_id": "ABCDE12345",
					"key_id": "KEY1234567",
					"key": support::notifications::apple_key(9),
				})
			}
			"set_project_picture" | "suggest_project_picture" => {
				json!({ "organization": organization, "project": "web", "png": PNG })
			}
			"remove_project_picture" => json!({ "organization": organization, "project": "web" }),
			"create_token" => {
				json!({ "organization": organization, "name": "new", "scopes": ["read"] })
			}
			"revoke_token" => json!({ "organization": organization, "token": self.token_id }),
			"create_project" => {
				json!({ "organization": organization, "slug": "fresh", "name": "Fresh" })
			}
			"project" | "environments" | "deployments" | "project_access" => {
				json!({ "organization": organization, "project": "web" })
			}
			"delete_project" => {
				json!({ "organization": organization, "project": doomed, "confirm": doomed })
			}
			// Whoever may transfer a project just made `fresh`, and the
			// organisation it goes to. Everyone else is refused before
			// anything is asked of either.
			"transfer_project" => {
				let theirs = matches!(self.caller, Caller::Person(_) | Caller::Cli(_))
					&& self.caller.role().allows(Permission::TransferProject);
				let project = if theirs { "fresh" } else { "web" };
				json!({
					"organization": organization,
					"project": project,
					"to": "new-team",
					"confirm": project,
				})
			}
			"create_environment" => {
				json!({
					"organization": organization,
					"project": "web",
					"name": "fresh",
					"kind": "preview",
				})
			}
			"update_environment" => {
				let environments = self
					.app
					.call(
						"environments",
						json!({ "organization": organization, "project": "web" }),
						As::Session(&self.owner),
					)
					.await
					.json();
				let staging = environments
					.as_array()
					.expect("a list")
					.iter()
					.find(|environment| environment["name"] == "staging")
					.expect("staging")
					.clone();
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"revision": staging["revision"],
					"scale": { "app": { "size": "s", "min": 1, "max": 2, "sleep": "never" } },
				})
			}
			"delete_environment" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "doomed-env",
					"confirm": "doomed-env",
				})
			}
			"prepare_preview" => {
				json!({
					"organization": organization,
					"project": "web",
					"name": "pr-42",
					"from": "staging",
				})
			}
			"remove_preview" => {
				json!({ "organization": organization, "project": "web", "name": "pr-42" })
			}
			"environment_status" | "runtime_logs" | "preview_release" | "publications"
			| "wake_environment" => {
				json!({ "organization": organization, "project": "web", "environment": "production" })
			}
			"begin_upload" => {
				json!({
					"organization": organization,
					"project": "web",
					"digest": shipping::digest_of(b"fresh"),
					"size": 5,
				})
			}
			"complete_upload" => {
				json!({ "organization": organization, "project": "web", "digest": self.pending_digest })
			}
			"deploy" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"source": { "kind": "upload", "archive": self.ready_digest },
				})
			}
			"publish" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"archive": self.ready_digest,
					"stores": ["chrome"],
				})
			}
			"publication" | "publication_log" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "production",
					"id": self.publication,
				})
			}
			"begin_update_upload" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"kind": "codepush-bundle",
					"digest": shipping::digest_of(b"bundle"),
					"size": 6,
				})
			}
			"publish_codepush_release" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"app": "web",
					"channel": "production",
					"version": "1.0.0",
					"build": 1,
					"bundle_upload_id": nothing,
					"index_json": "{}",
					"signature_json": "{}",
				})
			}
			"codepush_releases" | "native_releases" | "update_retention" | "test_mcp_policy" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
				})
			}
			"prune_codepush_releases" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"app": "web",
					"channel": "production",
				})
			}
			"publish_native_release" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"channel": "stable",
					"manifest_json": "{}",
					"objects": [{
						"kind": "artifact",
						"target": "linux-x86_64",
						"filename": "app",
						"upload_id": nothing,
					}],
				})
			}
			"set_native_release_rollout" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"release_id": nothing,
					"rollout_percent": 50,
				})
			}
			"set_update_retention" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"codepush_keep_previous": 2,
					"native_keep_previous": 2,
				})
			}
			"prune_native_releases" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"channel": "stable",
				})
			}
			// Whoever may cancel may deploy, and deployed staging #1 just now.
			"cancel_deployment" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"number": 1,
				})
			}
			"rollback" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "production",
					"to": 1,
				})
			}
			"deployment" | "deployment_events" | "build_logs" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "production",
					"number": 1,
				})
			}
			"variables" | "secrets" | "domains" | "database" | "database_backups"
			| "notifications" | "analytics" | "test_notification" | "create_backup" => {
				json!({ "organization": organization, "project": "web", "environment": "staging" })
			}
			// Whoever may unset may set, and set these just before.
			"set_variable" | "set_secret" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"name": if operation == "set_variable" { "MATRIX_VARIABLE" } else { "MATRIX_SECRET" },
					"value": "matrix-value",
				})
			}
			"unset_variable" | "unset_secret" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"name": if operation == "unset_variable" { "MATRIX_VARIABLE" } else { "MATRIX_SECRET" },
				})
			}
			"attach_domain" | "verify_domain" | "detach_domain" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"hostname": "matrix.example.org",
				})
			}
			"configure_test_mcp" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"input": { "mode": "enabled" },
				})
			}
			"create_test_mcp_token" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"name": "matrix-test-token",
					"expires_in_hours": 24,
				})
			}
			"pair" => json!({ "code": self.pairing_code, "name": "matrix-worker" }),
			"renew" => json!({ "job": nothing }),
			"append_log" => json!({ "job": nothing, "attempt": 1, "seq": 0, "lines": ["hi"] }),
			"begin_image_upload" => {
				json!({
					"job": nothing,
					"attempt": 1,
					"blobs": [{ "digest": format!("sha256:{}", "0".repeat(64)), "size": 1 }],
				})
			}
			"complete_image_upload" => {
				json!({
					"job": nothing,
					"attempt": 1,
					"manifest": json!({
						"schemaVersion": 2,
						"config": { "digest": format!("sha256:{}", "0".repeat(64)), "size": 1 },
						"layers": [],
					})
					.to_string(),
				})
			}
			"finish" => {
				json!({
					"job": nothing,
					"attempt": 1,
					"outcome": { "kind": "release", "result": "applied" },
				})
			}
			"report_status" => {
				let named = json!({ "slug": "web", "id": nothing });
				json!({
					"environment": nothing,
					"observed": {
						"environment": { "organization": named, "project": named, "environment": named },
						"processes": [],
					},
				})
			}
			"report_status_batch" => json!({ "items": [] }),
			"restore_backup" => {
				json!({
					"organization": organization,
					"project": "web",
					"environment": "staging",
					"backup": nothing,
					"confirm": "web/staging",
				})
			}
			"usage" | "subscription" | "portal" => json!({ "organization": organization }),
			"checkout" | "grant_plan" => json!({ "organization": organization, "plan": "pro" }),
			"solana_subscription_prepare" | "solana_subscription_verify" => {
				json!({
					"organization": organization,
					"plan": "pro",
					"subscriber": "11111111111111111111111111111111",
				})
			}
			"estimate" => json!({ "organization": organization, "config": {} }),
			"set_spend_cap" => json!({ "organization": organization, "cap": 100 }),
			"register_cluster" => json!({ "name": "eu-two", "region": "eu-central" }),
			"set_cluster_facts" => json!({ "name": "eu-one", "facts": { "wakes_sleeping": true } }),
			"issue_pairing" => json!({ "role": "build" }),
			"revoke_worker" => json!({ "worker": nothing }),
			"reconcile" => json!({ "job": nothing, "found": { "found": "applied" } }),
			"issue_cloud_invite" => json!({ "note": "matrix" }),
			"revoke_cloud_invite" => json!({ "invite": nothing }),
			"reserve_solana_collection" => {
				json!({"organization_id":self.organization_id().await,"quote_fingerprint":"matrix","attempt":{"billing_period":"2026-11","tx_signature":leptoskit_db::base58::encode(&[1u8;64]),"blockhash":leptoskit_db::base58::encode(&[1u8;32]),"amount_atomic":1,"overage_minor":0}})
			}
			"record_solana_collection" => {
				json!({
					"organization_id": self.organization_id().await,
					"billing_period": "2026-11",
					"tx_signature": leptoskit_db::base58::encode(&[1u8; 64]),
					"amount_atomic": 1000,
				})
			}
			other => panic!("`{other}` has no arguments in the matrix: add them"),
		}
	}
}

/// The table's operations in the order the matrix runs them: deleting a
/// project last, since some callers delete the project the others use.
fn in_matrix_order() -> impl Iterator<Item = &'static (&'static str, Requirement)> {
	let last = |(name, _): &&(&str, Requirement)| *name == "delete_project";
	OPERATIONS
		.iter()
		.filter(move |row| !last(row))
		.chain(OPERATIONS.iter().filter(last))
}

/// Runs every operation as `caller`, and returns what went other than the
/// table says.
async fn run(caller: Caller) -> Vec<String> {
	let fixture = Fixture::new(caller).await;
	let mut wrong = Vec::new();

	for (operation, requirement) in in_matrix_order() {
		let args = fixture.args(operation).await;
		let answer = fixture.app.call(operation, args, fixture.as_caller()).await;
		let expected = expected(caller, operation, *requirement);

		if !expected.matches(&answer) {
			wrong.push(format!(
				"{caller:?} {operation}: expected {expected:?}, got {} {}",
				answer.status, answer.text
			));
		}
	}

	wrong
}

/// Runs the matrix for every caller in `callers`, each on its own server,
/// and fails with everything that went other than the table says.
async fn run_all(callers: Vec<Caller>) {
	use futures::stream::StreamExt as _;

	let wrong: Vec<String> = futures::stream::iter(callers)
		.map(run)
		.buffer_unordered(16)
		.collect::<Vec<_>>()
		.await
		.into_iter()
		.flatten()
		.collect();
	assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn every_person_is_allowed_what_their_role_is() {
	run_all(Role::ALL.into_iter().map(Caller::Person).collect()).await;
}

/// A role on one project adds to the member's role there and nowhere else:
/// a contributor, who sees no project otherwise, and someone who only
/// looks at them all.
#[tokio::test]
async fn a_role_on_a_project_is_allowed_there_what_it_is() {
	let mut callers: Vec<Caller> = ProjectRole::ALL
		.into_iter()
		.map(|on_web| Caller::OnWeb(Role::Contributor, on_web))
		.collect();
	callers.push(Caller::OnWeb(Role::Viewer, ProjectRole::Developer));
	callers.push(Caller::OnWeb(Role::Billing, ProjectRole::Admin));
	run_all(callers).await;
}

/// The CLI's access token is its person: the same answers as their
/// session, except from the toolkit's own operations, which aren't the
/// cloud's to answer.
#[tokio::test]
async fn the_cli_is_allowed_what_its_person_is() {
	run_all(Role::ALL.into_iter().map(Caller::Cli).collect()).await;
}

const fn is_cms_scope(scope: TokenScope) -> bool {
	matches!(
		scope,
		TokenScope::CmsRead | TokenScope::CmsDraft | TokenScope::CmsPublish
	)
}

/// A token is allowed what its maker's role, as it is now, and its scope
/// both allow, in its project when it is bound to one, and never what only
/// a person may do.
#[tokio::test]
async fn every_token_is_allowed_what_its_maker_and_scope_both_are() {
	let tokens = Caller::tokens();
	assert_eq!(
		tokens.len(),
		144,
		"every role, with every scope (bound or not, environment-bound for test scopes)"
	);
	let core_tokens: Vec<Caller> = tokens
		.into_iter()
		.filter(|caller| !matches!(caller, Caller::Token { scope, .. } if is_cms_scope(*scope)))
		.collect();
	assert_eq!(core_tokens.len(), 108);
	run_all(core_tokens).await;
}

/// CMS-scoped tokens (`cms_read`, `cms_draft`, `cms_publish`) are tested
/// against every cloud operation to prove least privilege (they can read
/// org/project metadata when their maker can, and never deploy, manage
/// secrets, read users, or touch billing).
#[tokio::test]
async fn every_cms_token_is_allowed_what_its_maker_and_scope_both_are() {
	let cms_tokens: Vec<Caller> = Caller::tokens()
		.into_iter()
		.filter(|caller| matches!(caller, Caller::Token { scope, .. } if is_cms_scope(*scope)))
		.collect();
	assert_eq!(cms_tokens.len(), 36);
	run_all(cms_tokens).await;
}

/// Store publishing is the `publish` scope's alone: a token made with only
/// `deploy`, which ships an app, is refused before anything is queued, and
/// one made with only `publish` queues it.
#[tokio::test]
async fn publishing_needs_the_publish_scope_by_name() {
	let app = support::app().await;
	let owner = app.sign_in("owner@example.com").await;
	let organization = app.personal(As::Session(&owner)).await;
	let arranging = Arranging {
		app: &app,
		owner: &owner,
		organization: &organization,
	};
	arranging.projects().await;
	let shipping = arranging.shipping().await;
	let (publish_only, _) = app
		.token(As::Session(&owner), &organization, &["publish"], None)
		.await;
	let (deploy_only, _) = app
		.token(As::Session(&owner), &organization, &["deploy"], None)
		.await;

	let args = json!({
		"organization": organization,
		"project": "web",
		"environment": "staging",
		"archive": shipping.ready_digest,
		"stores": ["chrome"],
	});

	let refused = app
		.call("publish", args.clone(), As::Bearer(&deploy_only))
		.await;
	refused.refused(403, "insufficient_scope");

	// Had the refused call queued a publish, this would answer
	// `publish_in_flight`.
	let queued = app
		.call("publish", args, As::Bearer(&publish_only))
		.await
		.expect(200)
		.json();
	assert_eq!(queued["state"], "queued", "{queued}");
	assert_eq!(queued["environment"], "staging", "{queued}");
}

#[tokio::test]
async fn nobody_is_allowed_anything() {
	let fixture = Fixture::new(Caller::Person(Role::Owner)).await;

	for (operation, requirement) in in_matrix_order() {
		let args = fixture.args(operation).await;
		let answer = fixture.app.call(operation, args, As::Nobody).await;

		match requirement {
			Requirement::Builtin => {
				let expected = builtin(operation, Who::Nobody);
				assert!(
					expected.matches(&answer),
					"{operation}: {expected:?}, got {answer:?}"
				);
			}
			// The code is the credential.
			Requirement::Pairing => {
				answer.expect(200);
			}
			Requirement::Worker => answer.refused(401, "worker_key_required"),
			_ => answer.refused(401, "sign_in_required"),
		}
	}
}

/// An operator is a person: their session and their CLI run every operator
/// operation, and their API token, whatever its scope, runs none.
#[tokio::test]
async fn operators_and_only_operators_run_the_cloud() {
	let fixture = Fixture::new(Caller::Person(Role::Owner)).await;
	let app = &fixture.app;
	let ops = shipping::operator(app).await;
	let cli = app.cli_access(&ops).await;
	let ops_org = app.personal(As::Session(&ops)).await;
	let (token, _) = app
		.token(As::Session(&ops), &ops_org, &["admin"], None)
		.await;

	for (operation, requirement) in OPERATIONS {
		if *requirement != Requirement::Operator {
			continue;
		}

		for (caller, label) in [(As::Session(&ops), "session"), (As::Bearer(&cli), "cli")] {
			let args = match *operation {
				"register_cluster" => {
					json!({ "name": format!("eu-{label}"), "region": "eu-central" })
				}
				_ => fixture.args(operation).await,
			};

			let answer = app.call(operation, args, caller).await;

			let expected = match *operation {
				"revoke_worker" => Outcome::Refused(404, "worker_not_found"),
				"reconcile" => Outcome::Refused(404, "job_not_found"),
				"revoke_cloud_invite" => Outcome::Refused(404, "invite_not_found"),
				// The matrix's control plane has no catalogue to grant from.
				"grant_plan" | "organization_limits" | "set_price_catalogue" => {
					Outcome::Refused(409, "unpriced")
				}
				"set_organization_limits" => Outcome::Refused(404, "organization_not_found"),
				"revoke_plan_grant" => Outcome::Refused(404, "grant_not_found"),
				"admit_from_waitlist" => Outcome::Refused(404, "entry_not_found"),
				"reserve_solana_collection" => Outcome::Refused(409, "nothing_collectible"),
				"record_solana_collection" => Outcome::Refused(409, "collection_not_reserved"),
				_ => Outcome::Answered(200),
			};

			assert!(
				expected.matches(&answer),
				"{label} {operation}: {expected:?}, got {answer:?}"
			);
		}

		let answer = app
			.call(operation, fixture.args(operation).await, As::Bearer(&token))
			.await;
		answer.refused(403, "person_required");
	}
}

/// A worker's key runs the worker operations and nothing else: no
/// organisation's, and no operator's.
#[tokio::test]
async fn a_worker_runs_only_the_protocol() {
	let fixture = Fixture::new(Caller::Person(Role::Owner)).await;
	let app = &fixture.app;
	let paired = app
		.call(
			"pair",
			json!({ "code": fixture.pairing_code, "name": "matrix-worker" }),
			As::Nobody,
		)
		.await;
	let key = paired.expect(200).json()["key"]
		.as_str()
		.expect("a key")
		.to_owned();

	for (operation, requirement) in in_matrix_order() {
		let answer = app
			.call(operation, fixture.args(operation).await, As::Bearer(&key))
			.await;

		let fine = match requirement {
			Requirement::Worker => match *operation {
				"claim" => answer.status == 200,
				"report_status" | "report_status_batch" | "cluster_environments" => {
					answer.message().starts_with("cluster_worker_required")
				}
				"notification_tenants" | "report_notifications" => answer
					.message()
					.starts_with("notifications_worker_required"),
				"analytics_tenants" | "report_analytics" => {
					answer.message().starts_with("analytics_worker_required")
				}
				_ => answer.message().starts_with("job_not_held"),
			},

			// Spent by the fixture's own pairing above.
			Requirement::Pairing => answer.message().starts_with("pairing_invalid"),
			Requirement::Builtin => answer.status != 500,
			_ => answer.status == 403 && answer.message().starts_with("not_for_workers"),
		};

		assert!(fine, "{operation}: {} {}", answer.status, answer.text);
	}
}

/// A cluster's worker is held to the same line: the worker operations and
/// nothing else, and of those only what is its own. It can't renew, log to,
/// or finish a job another worker holds, by that job's real ID, and a build
/// worker can't report for an environment that exists.
#[tokio::test]
async fn a_cluster_worker_runs_only_the_protocol() {
	let fixture = Fixture::new(Caller::Person(Role::Owner)).await;
	let app = &fixture.app;
	let ops = shipping::operator(app).await;
	let cluster = shipping::pair(
		app,
		&ops,
		json!({ "role": "cluster", "cluster": "eu-one" }),
		"matrix-cluster-worker",
	)
	.await;

	for (operation, requirement) in in_matrix_order() {
		let answer = cluster.call(operation, fixture.args(operation).await).await;

		let fine = match requirement {
			Requirement::Worker => match *operation {
				"claim" | "cluster_environments" | "report_status_batch" => answer.status == 200,
				"notification_tenants" | "report_notifications" => {
					answer.status == 403
						&& answer
							.message()
							.starts_with("notifications_worker_required")
				}
				"analytics_tenants" | "report_analytics" => {
					answer.status == 403
						&& answer.message().starts_with("analytics_worker_required")
				}
				"report_status" => {
					answer.status == 404 && answer.message().starts_with("environment_not_found")
				}
				_ => answer.status == 404 && answer.message().starts_with("job_not_held"),
			},

			Requirement::Pairing | Requirement::Builtin => answer.status != 500,
			_ => answer.status == 403 && answer.message().starts_with("not_for_workers"),
		};

		assert!(fine, "{operation}: {} {}", answer.status, answer.text);
	}

	// The fixture's deployment waits for its build: a build worker takes
	// it, and the cluster's worker can do nothing to that job.
	let build = shipping::pair(app, &ops, json!({ "role": "build" }), "matrix-builder").await;
	let held = build.take().await;
	cluster.renew(&held).await.refused(404, "job_not_held");
	cluster
		.log(&held, 0, &["not mine"])
		.await
		.refused(404, "job_not_held");
	cluster
		.finish(&held, shipping::built(&held, b"not mine", &[]))
		.await
		.refused(404, "job_not_held");
	cluster
		.finish(&held, shipping::applied())
		.await
		.refused(404, "job_not_held");

	// Nor can the build worker speak for the cluster about a real
	// environment, or a second build worker for the first.
	let environments = app
		.call(
			"environments",
			json!({ "organization": fixture.organization, "project": "web" }),
			As::Session(&fixture.owner),
		)
		.await
		.expect(200)
		.json();
	let environment = environments[0]["id"].clone();
	let named = json!({ "slug": "web", "id": environment });
	build
		.call(
			"report_status",
			json!({
				"environment": environment,
				"observed": {
					"environment": { "organization": named, "project": named, "environment": named },
					"processes": [],
				},
			}),
		)
		.await
		.refused(403, "cluster_worker_required");
	build
		.call(
			"report_status_batch",
			json!({
				"items": [{
					"environment": environment,
					"observed": {
						"environment": { "organization": named, "project": named, "environment": named },
						"processes": [],
					},
				}],
			}),
		)
		.await
		.refused(403, "cluster_worker_required");
	let other = shipping::pair(app, &ops, json!({ "role": "build" }), "matrix-builder-2").await;
	other.renew(&held).await.refused(404, "job_not_held");
	other
		.finish(&held, shipping::built(&held, b"not mine", &[]))
		.await
		.refused(404, "job_not_held");

	build.renew(&held).await.expect(200);
}
