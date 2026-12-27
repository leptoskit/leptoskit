//! The bodies of [`crate::tokens`]'s operations.
//!
//! A token is never stronger than whoever makes it, who is always a
//! person: they give only the scopes their role grants. A token makes no
//! tokens, so none outlives the revocation of another.

use std::future::Future;

use leptoskit_db::Id;
use leptoskit_rpc as rpc;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use super::audit;
use super::audit::Actor;
use super::authorize;
use super::identity::client;
use super::secret;
use crate::access::Permission;
use crate::access::TokenScope;
use crate::projects::EnvironmentKind;
use crate::tables::ApiToken;
use crate::tables::Environment;
use crate::tables::NewApiToken;
use crate::tables::Project;
use crate::test_mcp::DEFAULT_TEST_CANARY_TOKEN_HOURS;
use crate::test_mcp::DEFAULT_TEST_DATA_TOKEN_HOURS;
use crate::test_mcp::MAX_TEST_TOKEN_HOURS;
use crate::tokens::CreatedToken;
use crate::tokens::DEFAULT_LIFETIME_DAYS;
use crate::tokens::LIFETIMES_DAYS;
use crate::tokens::TOKEN_PREFIX;
use crate::tokens::TokenSummary;

/// The longest token name.
const MAX_NAME_LEN: usize = 64;

/// The most live tokens one organisation may have.
const MAX_LIVE_TOKENS: u64 = 200;

pub(crate) async fn tokens(
	cx: &rpc::QueryCx,
	organization: &str,
) -> rpc::Result<Vec<TokenSummary>> {
	let access = authorize::organization(
		cx.db(),
		cx.context(),
		organization,
		Permission::ManageTokens,
	)
	.await?;
	let organization_id = access.organization.id;
	let now = leptoskit_db::now();
	let rows = ApiToken::query()
		.filter(|token| {
			token.organization_id.eq(organization_id)
				& token.revoked_at.is_null()
				& token.expires_at.gt(now)
		})
		.order_by(|token| token.created_at.asc())
		.all(cx.db())
		.await?;
	let mut out = Vec::with_capacity(rows.len());

	for row in &rows {
		out.push(summary(cx.db(), row).await?);
	}

	Ok(out)
}

/// A token as managers see it, with its project's slug and environment's name.
pub(crate) async fn summary(
	db: &impl leptoskit_db::Read,
	row: &ApiToken,
) -> rpc::Result<TokenSummary> {
	let project = match row.project_id {
		Some(project) => Some(
			Project::query()
				.filter(|row| row.id.eq(project))
				.one(db)
				.await?
				.slug,
		),
		None => None,
	};
	let environment = match row.environment_id {
		Some(environment) => Some(
			Environment::query()
				.filter(|row| row.id.eq(environment))
				.one(db)
				.await?
				.name,
		),
		None => None,
	};

	Ok(TokenSummary {
		id: row.id.uuid(),
		name: row.name.clone(),
		prefix: row.prefix.clone(),
		scopes: row.scopes.0.clone(),
		project,
		environment,
		expires_at: row.expires_at,
		last_used_at: row.last_used_at,
		created_by: row.created_by.uuid(),
		created_at: row.created_at,
	})
}

/// The `Forbidden` for asking a token to be stronger than its maker.
fn too_strong(why: &str) -> rpc::Error {
	rpc::Error::forbidden(format!("token_too_strong: {why}"))
}

/// `create_token`'s body. It is an action so that nothing keeps its answer:
/// a mutation's answer is stored as its receipt when it comes with an
/// idempotency key, and this one holds the token's value. The writes still
/// happen in one serializable transaction, with the mutation runner's
/// retries, through [`MintToken`], which is never registered and so never
/// runs with a request ID.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn create_token(
	cx: &rpc::ActionCx,
	organization: String,
	name: String,
	scopes: Vec<TokenScope>,
	project: Option<String>,
	environment: Option<String>,
	expires_in_days: Option<u32>,
	expires_in_hours: Option<u32>,
) -> rpc::Result<CreatedToken> {
	if scopes.contains(&TokenScope::TestCanary) {
		super::test_mcp::require_fresh_sign_in(cx.context(), "mint a production test_canary token")
			.await?;
	}

	Box::pin(cx.mutate(MintToken {
		organization,
		name,
		scopes,
		project,
		environment,
		expires_in_days,
		expires_in_hours,
	}))
	.await
}

/// The authorisation, the token's row, and its audit entry, in one
/// transaction. Only [`create_token`] runs it: it isn't served, so no
/// client calls it, and it never has a receipt.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct MintToken {
	organization: String,
	name: String,
	scopes: Vec<TokenScope>,
	project: Option<String>,
	environment: Option<String>,
	expires_in_days: Option<u32>,
	expires_in_hours: Option<u32>,
}

impl rpc::Operation for MintToken {
	type Context = rpc::MutationCx;
	type Output = CreatedToken;

	const KIND: rpc::Kind = rpc::Kind::Mutation;
	/// What the change log records the commit as.
	const NAME: &'static str = "create_token";

	fn run(self, cx: &rpc::MutationCx) -> impl Future<Output = rpc::Result<CreatedToken>> + Send {
		mint(cx, self)
	}
}

async fn mint(cx: &rpc::MutationCx, args: MintToken) -> rpc::Result<CreatedToken> {
	let MintToken {
		organization,
		name,
		scopes,
		project,
		environment,
		expires_in_days,
		expires_in_hours,
	} = args;
	// Managing tokens takes a person, so no token gets past this to make
	// another: a token it made would outlive its own revocation.
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		&organization,
		Permission::ManageTokens,
	)
	.await?;

	let mut scopes = scopes;
	scopes.sort_unstable();
	scopes.dedup();

	if scopes.is_empty() {
		return Err(rpc::Error::invalid(
			"invalid_scopes: a token needs at least one scope",
		));
	}

	let has_test_scope = scopes.iter().any(|scope| scope.requires_environment());

	if has_test_scope && scopes.len() > 1 {
		return Err(rpc::Error::invalid(
			"invalid_scopes: `test_data` and `test_canary` tokens cannot be combined with other \
			 scopes",
		));
	}

	if !has_test_scope && environment.is_some() {
		return Err(rpc::Error::invalid(
			"invalid_environment: only `test_data` and `test_canary` tokens bind to an environment",
		));
	}

	// What the person may give, by role.
	if let Some(scope) = scopes.iter().find(|scope| !access.role.grants(**scope)) {
		return Err(too_strong(&format!(
			"a {} of `{organization}` can't give the `{scope}` scope",
			access.role
		)));
	}

	let organization_id = access.organization.id;

	let project = match project {
		Some(slug) => {
			let row = Project::query()
				.filter(|row| row.organization_id.eq(organization_id) & row.slug.eq(slug.clone()))
				.first(cx.tx())
				.await?
				.ok_or_else(|| {
					rpc::Error::not_found(format!(
						"project_not_found: there is no project `{slug}` in `{organization}` that \
						 you can see"
					))
				})?;
			Some(row)
		}
		None => None,
	};

	let env_row = if has_test_scope {
		let Some(project_row) = &project else {
			return Err(rpc::Error::invalid(
				"project_required: `test_data` and `test_canary` tokens must name both `project` \
				 and `environment`",
			));
		};
		let Some(env_name) = environment else {
			return Err(rpc::Error::invalid(
				"environment_required: `test_data` and `test_canary` tokens must bind to one \
				 `environment`",
			));
		};
		let env_row = super::projects::environment(cx.tx(), project_row, &env_name).await?;

		if scopes.contains(&TokenScope::TestData) && env_row.kind == EnvironmentKind::Production {
			return Err(rpc::Error::invalid(
				"invalid_scope: `test_data` cannot bind to a production environment; use \
				 `test_canary`",
			));
		}

		if scopes.contains(&TokenScope::TestCanary) {
			if env_row.kind != EnvironmentKind::Production {
				return Err(rpc::Error::invalid(
					"invalid_scope: `test_canary` is only for production environments; use \
					 `test_data`",
				));
			}

			super::test_mcp::require_fresh_in_memory(
				cx.context(),
				"mint a production test_canary token",
			)?;
		}

		Some(env_row)
	} else {
		None
	};

	let now = leptoskit_db::now();
	let expires_at = if has_test_scope {
		if expires_in_days.is_some() {
			return Err(rpc::Error::invalid(
				"invalid_lifetime: test MCP tokens use `expires_in_hours` (1..=720)",
			));
		}

		let default_hours = if scopes.contains(&TokenScope::TestCanary) {
			DEFAULT_TEST_CANARY_TOKEN_HOURS
		} else {
			DEFAULT_TEST_DATA_TOKEN_HOURS
		};
		let hours = expires_in_hours.unwrap_or(default_hours);

		if !(1..=MAX_TEST_TOKEN_HOURS).contains(&hours) {
			return Err(rpc::Error::invalid(format!(
				"invalid_lifetime: a test MCP token lives 1 to {MAX_TEST_TOKEN_HOURS} hours"
			)));
		}

		now + chrono::TimeDelta::hours(i64::from(hours))
	} else {
		if expires_in_hours.is_some() {
			return Err(rpc::Error::invalid(
				"invalid_lifetime: `expires_in_hours` is only for `test_data` and `test_canary` \
				 tokens",
			));
		}

		let days = expires_in_days.unwrap_or(DEFAULT_LIFETIME_DAYS);

		if !LIFETIMES_DAYS.contains(&days) {
			let (last, rest) = LIFETIMES_DAYS.split_last().unwrap_or((&0, &[]));
			return Err(rpc::Error::invalid(format!(
				"invalid_lifetime: a token lives {} or {last} days",
				rest.iter()
					.map(ToString::to_string)
					.collect::<Vec<_>>()
					.join(", ")
			)));
		}

		now + chrono::TimeDelta::days(i64::from(days))
	};

	mint_token_row(
		cx,
		&access,
		&organization,
		name,
		scopes,
		project.as_ref().map(|project| project.id),
		env_row.as_ref().map(|env| env.id),
		expires_at,
		"token.create",
	)
	.await
}

/// Shared serializable insertion + audit log writer used by both `create_token`
/// and `create_test_mcp_token`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn mint_token_row(
	cx: &rpc::MutationCx,
	access: &authorize::Access,
	organization: &str,
	name: String,
	scopes: Vec<TokenScope>,
	project_id: Option<Id<Project>>,
	environment_id: Option<Id<Environment>>,
	expires_at: leptoskit_db::Timestamp,
	audit_action: &str,
) -> rpc::Result<CreatedToken> {
	let name = name.trim().to_owned();

	if name.is_empty() || name.chars().count() > MAX_NAME_LEN || name.chars().any(char::is_control)
	{
		return Err(rpc::Error::invalid(format!(
			"invalid_name: a token's name has 1 to {MAX_NAME_LEN} characters and no control \
			 characters"
		)));
	}

	let organization_id = access.organization.id;
	let now = leptoskit_db::now();

	// A live token's name is unique in its organisation, so a request sent
	// again after its answer was lost can't quietly make a second token the
	// caller can't tell from the first: it is refused, naming the first.
	if let Some(existing) = ApiToken::query()
		.filter(|token| {
			token.organization_id.eq(organization_id)
				& token.name.eq(name.clone())
				& token.revoked_at.is_null()
				& token.expires_at.gt(now)
		})
		.first(cx.tx())
		.await?
	{
		return Err(rpc::Error::conflict(format!(
			"token_name_taken: `{organization}` already has a live token `{name}`, \
			 {TOKEN_PREFIX}{}_…, made at {}. If it is from a request whose answer you didn't get, \
			 nobody has its value: revoke it ({}) and ask again. Otherwise choose another name",
			existing.prefix,
			existing.created_at.format("%Y-%m-%d %H:%M:%S UTC"),
			existing.id,
		)));
	}

	let live = ApiToken::query()
		.filter(|token| {
			token.organization_id.eq(organization_id)
				& token.revoked_at.is_null()
				& token.expires_at.gt(now)
		})
		.count(cx.tx())
		.await?;

	if live >= MAX_LIVE_TOKENS {
		return Err(rpc::Error::conflict(format!(
			"too_many_tokens: `{organization}` has {MAX_LIVE_TOKENS} live tokens; revoke some \
			 first"
		)));
	}

	let generated = secret::NewToken::generate()
		.map_err(|_| rpc::Error::server("the server has no randomness to make a token with"))?;
	let row = NewApiToken {
		organization_id,
		project_id,
		environment_id,
		name,
		scopes: leptoskit_db::Json(scopes),
		prefix: generated.lookup.clone(),
		secret_hash: generated.secret_hash.clone(),
		expires_at,
		last_used_at: None,
		revoked_at: None,
		created_by: access.caller.account(),
	}
	.insert(cx.tx())
	.await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		audit_action,
		Some(organization_id),
		row.project_id,
		Some(format!(
			"{} {} ({TOKEN_PREFIX}{})",
			row.id, row.name, row.prefix
		)),
		&client(cx.context()),
	)
	.await?;
	let token = summary(cx.tx(), &row).await?;

	Ok(CreatedToken {
		token,
		value: generated.value.clone(),
	})
}

pub(crate) async fn revoke_token(
	cx: &rpc::MutationCx,
	organization: &str,
	token: Uuid,
) -> rpc::Result<()> {
	let access = authorize::organization(
		cx.tx(),
		cx.context(),
		organization,
		Permission::ManageTokens,
	)
	.await?;
	let organization_id = access.organization.id;
	let id: Id<ApiToken> = Id::from_uuid(token);
	let row = ApiToken::query()
		.filter(|row| {
			row.id.eq(id) & row.organization_id.eq(organization_id) & row.revoked_at.is_null()
		})
		.first(cx.tx())
		.await?
		.ok_or_else(|| {
			rpc::Error::not_found(format!(
				"token_not_found: `{organization}` has no live token {token}"
			))
		})?;

	ApiToken::update()
		.filter(|row| row.id.eq(id))
		.set(|row| row.revoked_at, Some(leptoskit_db::now()))
		.run(cx.tx())
		.await?;
	audit::record(
		cx.tx(),
		&Actor::from(&access.caller),
		"token.revoke",
		Some(organization_id),
		row.project_id,
		Some(format!(
			"{} {} ({TOKEN_PREFIX}{})",
			row.id, row.name, row.prefix
		)),
		&client(cx.context()),
	)
	.await?;
	Ok(())
}
