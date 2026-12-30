//! What operators read and change, through an app's `/auth/operator`
//! routes: accounts, organizations, and the app at a glance.
//!
//! Every call names where the routes are: [`OPERATOR_ROUTES`] for this
//! site's own, or a path that passes them on to another app's, such as an
//! admin's for its main site, or a platform's for one deployment. The
//! answers are cached by that path too, so two apps' accounts never mix.

use std::fmt::Write as _;

use leptoskit_db::Id;
use leptoskit_query::MutationScope;
use leptoskit_query::QueryScope;
use serde::Deserialize;
use serde::Serialize;

use super::Method;
use super::api;
use super::organizations::ask;
use super::protocol::decode;
use super::protocol::json;
use crate::Account;
use crate::AccountOverview;
use crate::AccountSearch;
use crate::AccountSummary;
use crate::Activity;
use crate::AuthSummary;
use crate::ChangeRole;
use crate::CreateSetupLink;
use crate::DisableAccount;
use crate::ErrorResponse;
use crate::Event;
use crate::ImpersonationLink;
use crate::MemberInfo;
use crate::Organization;
use crate::OrganizationOverview;
use crate::OrganizationSearch;
use crate::OrganizationSummary;
use crate::SetupLinkMade;

/// Where this site's own operator routes are.
pub const OPERATOR_ROUTES: &str = "/auth/operator";

/// Sends a request to `routes` and reads its answer.
async fn request<T: serde::de::DeserializeOwned>(
	method: Method,
	path: String,
	body: Option<String>,
) -> Result<T, ErrorResponse> {
	ask(&*api(), method, path, body).await
}

/// Sends a request whose answer has no body.
async fn act(path: String, body: Option<String>) -> Result<(), ErrorResponse> {
	let response = api().send(Method::Post, path, body).await?;

	if (200..300).contains(&response.status) {
		Ok(())
	} else {
		decode::<()>(&response)
	}
}

/// `routes`, without a trailing slash, then `path`.
fn at(routes: &str, path: &str) -> String {
	format!("{}{path}", routes.trim_end_matches('/'))
}

/// `value` as one part of a query string.
fn encode(value: &str) -> String {
	let mut encoded = String::with_capacity(value.len());

	for byte in value.bytes() {
		if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
			encoded.push(char::from(byte));
		} else {
			let _ = write!(encoded, "%{byte:02X}");
		}
	}

	encoded
}

/// `?q=…&before=…`, for a search and its next page.
fn search_query(q: &str, before: Option<String>) -> String {
	let mut query = format!("?q={}", encode(q.trim()));

	if let Some(before) = before {
		let _ = write!(query, "&before={before}");
	}

	query
}

/// The app's sign-in at a glance, from `routes`: its accounts, new and
/// active ones lately, and the ways in it offers.
pub fn operator_summary() -> QueryScope<String, AuthSummary, ErrorResponse> {
	QueryScope::new(|routes: String| async move {
		request(Method::Get, at(&routes, "/summary"), None).await
	})
}

/// Accounts at `routes` whose address contains the search, or whose ID it
/// is, 50 at a time, newest first: the newest when it's empty.
pub fn operator_accounts() -> QueryScope<(String, AccountSearch), Vec<AccountSummary>, ErrorResponse>
{
	QueryScope::new(|(routes, search): (String, AccountSearch)| async move {
		let query = search_query(&search.q, search.before.map(|id| id.to_string()));
		request(Method::Get, at(&routes, &format!("/accounts{query}")), None).await
	})
}

/// Everything an operator sees about one account at `routes`.
pub fn operator_account() -> QueryScope<(String, Id<Account>), AccountOverview, ErrorResponse> {
	QueryScope::new(|(routes, account): (String, Id<Account>)| async move {
		request(
			Method::Get,
			at(&routes, &format!("/accounts/{account}")),
			None,
		)
		.await
	})
}

/// A page of an account's activity at `routes`: what happened before
/// `before`, or the newest.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ActivityPage {
	/// Where the operator routes are, such as [`OPERATOR_ROUTES`].
	pub routes: String,
	/// The account.
	pub account: Id<Account>,
	/// The last event the previous page listed.
	pub before: Option<Id<Event>>,
}

/// A page of what happened to an account, newest first.
pub fn operator_activity() -> QueryScope<ActivityPage, Vec<Activity>, ErrorResponse> {
	QueryScope::new(|page: ActivityPage| async move {
		let query = page
			.before
			.map_or_else(String::new, |before| format!("?before={before}"));
		request(
			Method::Get,
			at(
				&page.routes,
				&format!("/accounts/{}/activity{query}", page.account),
			),
			None,
		)
		.await
	})
}

/// What an operator does to an account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AccountAction {
	/// Ends its sessions and stops it signing in, for a reason, maybe
	/// until a time.
	Disable(DisableAccount),
	/// Lets it sign in again.
	Enable,
	/// Lifts the lock failed attempts put on it.
	Unlock,
	/// Removes its second factors and passkeys, for someone who lost them.
	ResetTwoStep,
	/// Ends every session it has.
	SignOut,
	/// Deletes it.
	Delete,
}

impl AccountAction {
	/// Its route's last part, such as `reset-two-step`.
	const fn route(&self) -> &'static str {
		match self {
			Self::Disable(_) => "disable",
			Self::Enable => "enable",
			Self::Unlock => "unlock",
			Self::ResetTwoStep => "reset-two-step",
			Self::SignOut => "sign-out",
			Self::Delete => "delete",
		}
	}
}

/// One of an operator's changes to one account.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountChange {
	/// Where the operator routes are, such as [`OPERATOR_ROUTES`].
	pub routes: String,
	/// The account.
	pub account: Id<Account>,
	/// What to do to it.
	pub action: AccountAction,
}

/// Changes an account as an operator. Fails with `operator_refused` (an
/// operator's account, or a disable without a reason), or with
/// `step_up_required` or `reauthenticate` until the operator proves who
/// they are. On success, the account and the searches refetch.
pub fn operator_change() -> MutationScope<AccountChange, (), ErrorResponse> {
	MutationScope::new(|change: AccountChange| async move {
		let path = at(
			&change.routes,
			&format!("/accounts/{}/{}", change.account, change.action.route()),
		);
		let body = match &change.action {
			AccountAction::Disable(disable) => Some(json(disable)),
			_ => None,
		};

		act(path, body).await
	})
	.with_on_success_async(|args| async move {
		// A deleted account's page goes away, rather than read it again.
		if !matches!(args.variables.action, AccountAction::Delete) {
			let key = (args.variables.routes.clone(), args.variables.account);
			args.client
				.invalidate_query(&operator_account(), &key)
				.await;
		}

		args.client.invalidate_scope(&operator_accounts()).await;
	})
}

/// An operator signing in as an account, to see what its owner sees.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Impersonation {
	/// Where the operator routes are, such as [`OPERATOR_ROUTES`].
	pub routes: String,
	/// The account.
	pub account: Id<Account>,
	/// Why, for routes that keep a reason, such as a platform's that
	/// records it in its audit log and the account's activity. It goes as
	/// `{"reason": …}`; an app's own routes take none.
	pub reason: Option<String>,
}

/// The body of an impersonation that says why.
#[derive(Serialize)]
struct Why<'a> {
	reason: &'a str,
}

/// A link that signs the operator in as an account at `routes`, for a
/// minute: send the browser there with [`go_to`](super::go_to).
pub fn operator_impersonate() -> MutationScope<Impersonation, ImpersonationLink, ErrorResponse> {
	MutationScope::new(|impersonation: Impersonation| async move {
		let body = impersonation
			.reason
			.as_deref()
			.map(|reason| json(&Why { reason }));
		request(
			Method::Post,
			at(
				&impersonation.routes,
				&format!("/accounts/{}/impersonate", impersonation.account),
			),
			body,
		)
		.await
	})
}

/// Organizations at `routes` whose name or slug contains the search, or
/// whose ID it is, 50 at a time, newest first.
pub fn operator_organizations()
-> QueryScope<(String, OrganizationSearch), Vec<OrganizationSummary>, ErrorResponse> {
	QueryScope::new(
		|(routes, search): (String, OrganizationSearch)| async move {
			let query = search_query(&search.q, search.before.map(|id| id.to_string()));
			request(
				Method::Get,
				at(&routes, &format!("/organizations{query}")),
				None,
			)
			.await
		},
	)
}

/// Everything an operator sees about one organization at `routes`.
pub fn operator_organization()
-> QueryScope<(String, Id<Organization>), OrganizationOverview, ErrorResponse> {
	QueryScope::new(
		|(routes, organization): (String, Id<Organization>)| async move {
			request(
				Method::Get,
				at(&routes, &format!("/organizations/{organization}")),
				None,
			)
			.await
		},
	)
}

/// What an operator does to an organization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrganizationAction {
	/// Gives a member a role.
	SetRole {
		/// The member's account.
		account: Id<Account>,
		/// The role, such as `owner`.
		role: String,
	},
	/// Takes a member out of it.
	Remove {
		/// The member's account.
		account: Id<Account>,
	},
	/// Ends its setup link.
	RevokeSetupLink,
	/// Deletes it.
	Delete,
}

/// One of an operator's changes to one organization.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrganizationFix {
	/// Where the operator routes are, such as [`OPERATOR_ROUTES`].
	pub routes: String,
	/// The organization.
	pub organization: Id<Organization>,
	/// What to do to it.
	pub action: OrganizationAction,
}

/// Changes an organization as an operator. Fails with
/// `organization_refused` (an unknown role, or one that would leave it
/// without an owner), `operator_refused` (the operator's own membership),
/// or `step_up_required` or `reauthenticate` until the operator proves who
/// they are. On success, the organization and the searches refetch.
pub fn operator_organization_change() -> MutationScope<OrganizationFix, (), ErrorResponse> {
	MutationScope::new(|fix: OrganizationFix| async move {
		let base = format!("/organizations/{}", fix.organization);
		match &fix.action {
			OrganizationAction::SetRole { account, role } => request::<MemberInfo>(
				Method::Post,
				at(&fix.routes, &format!("{base}/members/{account}/role")),
				Some(json(&ChangeRole { role: role.clone() })),
			)
			.await
			.map(drop),
			OrganizationAction::Remove { account } => {
				act(
					at(&fix.routes, &format!("{base}/members/{account}/remove")),
					None,
				)
				.await
			}
			OrganizationAction::RevokeSetupLink => {
				act(at(&fix.routes, &format!("{base}/setup-link/revoke")), None).await
			}
			OrganizationAction::Delete => {
				act(at(&fix.routes, &format!("{base}/delete")), None).await
			}
		}
	})
	.with_on_success_async(|args| async move {
		if !matches!(args.variables.action, OrganizationAction::Delete) {
			let key = (args.variables.routes.clone(), args.variables.organization);
			args.client
				.invalidate_query(&operator_organization(), &key)
				.await;
		}

		args.client
			.invalidate_scope(&operator_organizations())
			.await;
		args.client.invalidate_scope(&operator_account()).await;
	})
}

/// A setup link an operator makes for an organization's IT admin.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OperatorSetupLink {
	/// Where the operator routes are, such as [`OPERATOR_ROUTES`].
	pub routes: String,
	/// The organization.
	pub organization: Id<Organization>,
	/// What it sets up, and where it's emailed.
	pub create: CreateSetupLink,
}

/// Makes an organization's setup link as an operator, replacing its older
/// one. Its address is in the answer this once. On success, the
/// organization refetches.
pub fn operator_create_setup_link() -> MutationScope<OperatorSetupLink, SetupLinkMade, ErrorResponse>
{
	MutationScope::new(|link: OperatorSetupLink| async move {
		request(
			Method::Post,
			at(
				&link.routes,
				&format!("/organizations/{}/setup-link", link.organization),
			),
			Some(json(&link.create)),
		)
		.await
	})
	.with_on_success_async(|args| async move {
		args.client
			.invalidate_query(
				&operator_organization(),
				&(args.variables.routes.clone(), args.variables.organization),
			)
			.await;
	})
}

#[cfg(test)]
mod tests {
	use super::at;
	use super::search_query;

	#[test]
	fn searches_read_as_query_strings() {
		assert_eq!(search_query(" ada@x.com ", None), "?q=ada%40x.com");
		assert_eq!(
			search_query("a b&c", Some("01".into())),
			"?q=a%20b%26c&before=01"
		);
		assert_eq!(at("/auth/operator/", "/summary"), "/auth/operator/summary");
		assert_eq!(
			at("/api/env/1/operator", "/accounts"),
			"/api/env/1/operator/accounts"
		);
	}
}
