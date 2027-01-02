//! Who may do what in an organisation: the roles people hold, the scopes an
//! API token carries, and the one table that turns either into a
//! [`Permission`].
//!
//! Every operation names the permission it needs, and the server decides it
//! here and nowhere else:
//!
//! | Permission                | Level        | owner | admin | developer | billing | viewer | contributor | API token       |
//! | ------------------------- | ------------ | :---: | :---: | :-------: | :-----: | :----: | :---------: | --------------- |
//! | `view_organization`       | organisation |   ✓   |   ✓   |     ✓     |    ✓    |   ✓    |      ✓      | any scope       |
//! | `view_members`            | organisation |   ✓   |   ✓   |     ✓     |    ✓    |   ✓    |             | any scope       |
//! | `view_projects`           | project      |   ✓   |   ✓   |     ✓     |    ✓    |   ✓    |             | any scope       |
//! | `manage_members`          | organisation |   ✓   |   ✓   |           |         |        |             | never: a person |
//! | `manage_owners`           | organisation |   ✓   |       |           |         |        |             | never: a person |
//! | `manage_collection`       | organisation |   ✓   |       |           |         |        |             | never: a person |
//! | `manage_tokens`           | organisation |   ✓   |   ✓   |           |         |        |             | never: a person |
//! | `manage_shared_keys`      | organisation |   ✓   |   ✓   |           |         |        |             | `shared_keys`   |
//! | `create_project`          | organisation |   ✓   |   ✓   |     ✓     |         |        |             | `manage`        |
//! | `transfer_project`        | organisation |   ✓   |   ✓   |           |         |        |             | never: a person |
//! | `manage_project_access`   | project      |   ✓   |   ✓   |           |         |        |             | never: a person |
//! | `manage_environments`     | project      |   ✓   |   ✓   |     ✓     |         |        |             | `manage`        |
//! | `delete_project`          | project      |   ✓   |   ✓   |           |         |        |             | `admin`         |
//! | `delete_environment`      | project      |   ✓   |   ✓   |           |         |        |             | `admin`         |
//! | `deploy`                  | project      |   ✓   |   ✓   |     ✓     |         |        |             | `deploy`        |
//! | `publish`                 | project      |   ✓   |   ✓   |     ✓     |         |        |             | `publish`       |
//! | `manage_config`           | project      |   ✓   |   ✓   |     ✓     |         |        |             | `manage`        |
//! | `view_billing`            | organisation |   ✓   |   ✓   |           |    ✓    |        |             | `billing`       |
//! | `manage_billing`          | organisation |   ✓   |       |           |    ✓    |        |             | never: a person |
//! | `manage_crypto_billing`   | organisation |   ✓   |       |           |    ✓    |        |             | `billing`       |
//! | `view_users`              | project      |   ✓   |   ✓   |     ✓     |         |        |             | `users`         |
//! | `manage_users`            | project      |   ✓   |   ✓   |     ✓     |         |        |             | never: a person |
//! | `manage_production_users` | project      |   ✓   |   ✓   |           |         |        |             | never: a person |
//! | `delete_users`            | project      |   ✓   |   ✓   |           |         |        |             | never: a person |
//! | `cms_read`                | project      |   ✓   |   ✓   |     ✓     |    ✓    |   ✓    |             | `cms_read`+     |
//! | `cms_draft`               | project      |   ✓   |   ✓   |     ✓     |         |        |             | `cms_draft`+    |
//! | `cms_publish`             | project      |   ✓   |   ✓   |     ✓     |         |        |             | `cms_publish`   |
//! | `cms_manage`              | project      |   ✓   |   ✓   |     ✓     |         |        |             | `manage`        |
//!
//! # One project at a time
//!
//! A role in the organisation reaches every project in it, except a
//! contributor's, which reaches none. Someone can also have a
//! [`ProjectRole`] on one project, which adds to their role there:
//!
//! | On a project | as an organisation's | may there                                                    |
//! | ------------ | -------------------- | ------------------------------------------------------------ |
//! | admin        | owner or admin       | every project-level permission above                         |
//! | developer    | developer            | what a developer may                                         |
//! | viewer       | viewer or billing    | `view_projects`                                              |
//!
//! The stronger of the two decides, project by project, and nothing takes
//! away: a role on a project never gives less than the organisation's role
//! does. So a contributor sees the projects they were given a role on and
//! no other, a viewer can deploy the one project they're a developer on,
//! and an owner or admin is an admin of every project. A role on a project
//! gives nothing at the organisation's level, so a project's admin still
//! can't transfer it out of the organisation, or invite anyone new.
//!
//! A person, signed in themselves or through the CLI, has their roles'
//! permissions. A token has a permission when one of its scopes grants it
//! *and* its creator's current roles do, so a token never outlives a
//! demotion. A token bound to one project has no organisation-level
//! permission except `view_organization` and `view_members`, and sees no
//! other project.
//!
//! Some permissions only a person has, whatever a token's scopes
//! ([`Permission::requires_person`]): who is in an organisation, with what
//! role, and which tokens act in it. Those are the authority to act there,
//! and a token that could hand them out could turn itself into a
//! membership or a token that outlives its own scopes, expiry, and
//! revocation.
//!
//! A preview (`prepare_preview`, `remove_preview`) is made and removed by
//! whatever may deploy (`deploy`), since a pipeline does both for each pull
//! request. Its variables and secrets come from another environment of the
//! project, never production, and whoever may deploy there can read them
//! already, by deploying code that does.
//!
//! The deletions need the `admin` scope by name: no narrower scope grants
//! them, which is how "a scope that names them" reads for the six scopes
//! the contract has. Shipping (`deploy`) needs the `deploy` scope by name in
//! the same way: uploading an archive, deploying, cancelling, and rolling
//! back. Reading deployments, their events, and logs is `view_projects`.
//!
//! Taking a backup of an environment's database is `deploy` too. Putting
//! one back replaces everything written since, so it needs what deleting
//! the environment does: `delete_environment`.
//!
//! Store publishing (`publish`) needs the `publish` scope by name in the
//! same way, since a publish leases the stores' credentials to a worker.
//! Reading a publish, its report and its log is `view_projects`.
//!
//! Billing: `view_billing` reads what an organisation has used and what it
//! costs. `manage_billing` changes what it may spend (spend cap and Stripe
//! checkout/portal), which is its owners' and its billing members' to decide,
//! and never a token's. `manage_crypto_billing` sets up, verifies, cancels,
//! and resumes on-chain Solana Subscriptions: owners, billing members, and
//! API tokens carrying the `billing` scope minted by an owner or billing
//! member, so autonomous agents can self-fund on chain.
//!
//! An app's users live in its own database, and the cloud reaches them
//! through the app's own sign-in, for the project's team only
//! (`server::users`). `view_users` finds the app's users and organizations
//! and reads one. `manage_users` disables, enables, unlocks, resets
//! two-step verification, signs out everywhere, signs in as someone,
//! changes an organization's members and makes its setup links, outside
//! production; `manage_production_users` does the same in production,
//! where signing in as someone also needs a reason. `delete_users` deletes
//! a user or an organization, in any environment. The `users` scope grants
//! `view_users` alone, so a token reads an app's users and organizations
//! and changes nothing: every change needs a sign-in from the last five
//! minutes, which only a person has.
//!
//! Configuration (`manage_config`) is setting and removing an environment's
//! variables and secrets. Reading variables, and the names of secrets, is
//! `view_projects`; nobody reads a secret's value, whatever their role.
//!
//! Two kinds of caller are outside the table. Operators run the cloud
//! itself: a person in the `operators` table, never a token
//! ([`Requirement::Operator`]). Workers call with a worker key, which works
//! on the worker operations and nowhere else, and no other credential works
//! on those ([`Requirement::Worker`]); pairing takes only a pairing code
//! ([`Requirement::Pairing`]).

use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;

/// What someone is in an organisation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, leptoskit_db::Enum)]
pub enum Role {
	/// Everything, including the owner role itself.
	#[db(rename = "owner")]
	Owner,
	/// Everything but the owner role: members, tokens, projects.
	#[db(rename = "admin")]
	Admin,
	/// Projects and environments, but not who is in the organisation.
	#[db(rename = "developer")]
	Developer,
	/// Usage, the bill and the spend cap; reads everything else.
	#[db(rename = "billing")]
	Billing,
	/// Reads everything except secret values.
	#[db(rename = "viewer")]
	Viewer,
	/// Only the projects they're given a [`ProjectRole`] on: they see no
	/// other project, and not who else is in the organisation.
	#[db(rename = "contributor")]
	Contributor,
}

/// What someone is on one project, beside their [`Role`] in its
/// organisation. The stronger of the two decides what they may do there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, leptoskit_db::Enum)]
pub enum ProjectRole {
	/// Everything in the project, deleting it and choosing who works on it
	/// included.
	#[db(rename = "admin")]
	Admin,
	/// Ships it and changes its environments and configuration, as an
	/// organisation's developer does.
	#[db(rename = "developer")]
	Developer,
	/// Reads everything in it except secret values.
	#[db(rename = "viewer")]
	Viewer,
}

impl ProjectRole {
	/// Every project role, strongest first.
	pub const ALL: [Self; 3] = [Self::Admin, Self::Developer, Self::Viewer];

	/// The role as a sentence names it: "an admin".
	#[must_use]
	pub const fn in_a_sentence(self) -> &'static str {
		match self {
			Self::Admin => "an admin",
			Self::Developer => "a developer",
			Self::Viewer => "a viewer",
		}
	}

	/// Those who have the role, as a sentence names them: "admins".
	#[must_use]
	pub const fn plural(self) -> &'static str {
		match self {
			Self::Admin => "admins",
			Self::Developer => "developers",
			Self::Viewer => "viewers",
		}
	}

	/// Whether this role on a project has `permission` there. Never for
	/// one at the organisation's level.
	#[must_use]
	pub const fn allows(self, permission: Permission) -> bool {
		if !permission.is_project_level() {
			return false;
		}

		match self {
			Self::Admin => true,
			Self::Developer => !matches!(
				permission,
				Permission::ManageProjectAccess
					| Permission::DeleteProject
					| Permission::DeleteEnvironment
					| Permission::ManageProductionUsers
					| Permission::DeleteUsers
					| Permission::ManageProductionTestMcp
					| Permission::UseProductionTestMcp
			),
			Self::Viewer => matches!(permission, Permission::ViewProjects | Permission::CmsRead),
		}
	}

	/// Whether this role gives everything `other` does.
	#[must_use]
	pub const fn covers(self, other: Self) -> bool {
		matches!(
			(self, other),
			(Self::Admin, _)
				| (Self::Developer, Self::Developer | Self::Viewer)
				| (Self::Viewer, Self::Viewer)
		)
	}

	/// The stronger of the two roles, either of which may be missing.
	#[must_use]
	pub const fn stronger(one: Option<Self>, other: Option<Self>) -> Option<Self> {
		match (one, other) {
			(Some(one), Some(other)) => Some(if one.covers(other) { one } else { other }),
			(Some(only), None) | (None, Some(only)) => Some(only),
			(None, None) => None,
		}
	}
}

/// The project roles that [`ProjectRole::allows`] `permission`, as a
/// sentence lists them: "admins and developers".
#[must_use]
pub fn who_may_on_a_project(permission: Permission) -> String {
	listed(
		ProjectRole::ALL
			.into_iter()
			.filter(|role| role.allows(permission))
			.map(ProjectRole::plural),
	)
}

/// The roles that [`Role::allows`] `permission`, as a sentence lists them:
/// "owners, admins and developers". Derived from the rule, so the words
/// never drift from it.
#[must_use]
pub fn who_may(permission: Permission) -> String {
	listed(
		Role::ALL
			.into_iter()
			.filter(|role| role.allows(permission))
			.map(Role::plural),
	)
}

/// `roles` as a sentence lists them: "owners, admins and developers".
fn listed(roles: impl Iterator<Item = &'static str>) -> String {
	let roles: Vec<&str> = roles.collect();

	match roles.as_slice() {
		[] => "no one".to_owned(),
		[one] => (*one).to_owned(),
		[rest @ .., last] => format!("{} and {last}", rest.join(", ")),
	}
}

impl Role {
	/// Every role, strongest first.
	pub const ALL: [Self; 6] = [
		Self::Owner,
		Self::Admin,
		Self::Developer,
		Self::Billing,
		Self::Viewer,
		Self::Contributor,
	];

	/// The role as a sentence names it: "a viewer", "an admin". The
	/// console, the CLI and the server's refusals all say it so.
	#[must_use]
	pub const fn in_a_sentence(self) -> &'static str {
		match self {
			Self::Owner => "an owner",
			Self::Admin => "an admin",
			Self::Developer => "a developer",
			Self::Billing => "a billing member",
			Self::Viewer => "a viewer",
			Self::Contributor => "a contributor",
		}
	}

	/// Those who have the role, as a sentence names them: "owners".
	#[must_use]
	pub const fn plural(self) -> &'static str {
		match self {
			Self::Owner => "owners",
			Self::Admin => "admins",
			Self::Developer => "developers",
			Self::Billing => "billing members",
			Self::Viewer => "viewers",
			Self::Contributor => "contributors",
		}
	}

	/// What this role is on every project in the organisation, without a
	/// [`ProjectRole`] of its own there. `None` for a contributor, who only
	/// reaches the projects they're given.
	#[must_use]
	pub const fn in_projects(self) -> Option<ProjectRole> {
		match self {
			Self::Owner | Self::Admin => Some(ProjectRole::Admin),
			Self::Developer => Some(ProjectRole::Developer),
			Self::Billing | Self::Viewer => Some(ProjectRole::Viewer),
			Self::Contributor => None,
		}
	}

	/// Whether this role has `permission`: the table in the [module
	/// docs](self). For a project-level one, on every project in the
	/// organisation.
	#[must_use]
	pub const fn allows(self, permission: Permission) -> bool {
		if permission.is_project_level() {
			return match self.in_projects() {
				Some(role) => role.allows(permission),
				None => false,
			};
		}

		match permission {
			Permission::ViewOrganization => true,
			Permission::ViewMembers => !matches!(self, Self::Contributor),
			Permission::ManageOwners | Permission::ManageCollection => matches!(self, Self::Owner),
			Permission::ViewBilling => matches!(self, Self::Owner | Self::Admin | Self::Billing),
			Permission::ManageBilling | Permission::ManageCryptoBilling => {
				matches!(self, Self::Owner | Self::Billing)
			}
			Permission::CreateProject => {
				matches!(self, Self::Owner | Self::Admin | Self::Developer)
			}
			Permission::ManageMembers
			| Permission::ManageTokens
			| Permission::ManageSharedKeys
			| Permission::TransferProject => {
				matches!(self, Self::Owner | Self::Admin)
			}
			// Every project-level permission is decided above.
			_ => false,
		}
	}

	/// Whether someone with this role may give someone else `role`, by
	/// inviting them or by changing their role, or take it away: managing
	/// members, and for the owner role, being an owner. An invitation is
	/// only as good as this is for its inviter when it is accepted.
	#[must_use]
	pub const fn may_give(self, role: Self) -> bool {
		self.allows(Permission::ManageMembers)
			&& (!matches!(role, Self::Owner) || self.allows(Permission::ManageOwners))
	}

	/// Whether someone with this role may give a token `scope`: owners any,
	/// admins all but `billing`, developers what they do day to day, an
	/// app's users and non-production test data included, and billing and
	/// viewers what they can already see or pay for. A contributor gives none.
	#[must_use]
	pub const fn grants(self, scope: TokenScope) -> bool {
		match self {
			Self::Owner => true,
			Self::Admin => !matches!(scope, TokenScope::Billing),
			Self::Developer => {
				matches!(
					scope,
					TokenScope::Read
						| TokenScope::Deploy
						| TokenScope::Manage
						| TokenScope::Publish
						| TokenScope::Users
						| TokenScope::TestData
						| TokenScope::CmsRead
						| TokenScope::CmsDraft
						| TokenScope::CmsPublish
				)
			}
			Self::Billing => {
				matches!(
					scope,
					TokenScope::Read | TokenScope::Billing | TokenScope::CmsRead
				)
			}
			Self::Viewer => matches!(scope, TokenScope::Read | TokenScope::CmsRead),
			Self::Contributor => false,
		}
	}
}

/// What an API token may do, as the contract names the scopes.
#[derive(
	Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TokenScope {
	/// Read the organisation, its projects, and their environments.
	Read,
	/// Shipping: uploading archives, deploying, cancelling, and rolling back.
	Deploy,
	/// Projects, environments, variables and secrets, and later domains.
	Manage,
	/// Store publishing.
	Publish,
	/// Usage, the bill, and on-chain Solana Subscriptions. Stripe checkout,
	/// portal, and the spend cap are a person's to manage.
	Billing,
	/// Deleting projects and environments. Members and tokens are a
	/// person's to manage, whatever a token's scopes.
	Admin,
	/// Setting and removing the credentials every project in the
	/// organisation may use, such as its Apple push key, and nothing else:
	/// what a job that only delivers such a key should carry.
	SharedKeys,
	/// Reading an environment's app's users and organizations. Changing
	/// them needs a recent sign-in, so it stays a person's.
	Users,
	/// Environment-bound Test & Seeding MCP access for one non-production
	/// (`staging` or `preview`) environment. Grants no control-plane read or
	/// write permissions outside that environment's Test MCP.
	TestData,
	/// Environment-bound Test & Seeding MCP access for one `production`
	/// environment (bounded Canary Mode or active break-glass window). Grants
	/// no control-plane read or write permissions outside that environment's
	/// Test MCP.
	TestCanary,
	/// Read-only access to CMS content, slots, search, and schemas.
	CmsRead,
	/// Create and update CMS drafts, Canvist CRDT rooms, media uploads, and
	/// signed preview links without mutating live published traffic.
	CmsDraft,
	/// Publish, schedule, and roll back CMS entries and Content Releases
	/// (subject to `[cms.workflow]` review gates). Grants no deploy, secret,
	/// billing, or membership permissions.
	CmsPublish,
}

impl TokenScope {
	/// Every scope.
	pub const ALL: [Self; 13] = [
		Self::Read,
		Self::Deploy,
		Self::Manage,
		Self::Publish,
		Self::Billing,
		Self::Admin,
		Self::SharedKeys,
		Self::Users,
		Self::TestData,
		Self::TestCanary,
		Self::CmsRead,
		Self::CmsDraft,
		Self::CmsPublish,
	];

	/// The scope as the wire spells it.
	#[must_use]
	pub const fn name(self) -> &'static str {
		match self {
			Self::Read => "read",
			Self::Deploy => "deploy",
			Self::Manage => "manage",
			Self::Publish => "publish",
			Self::Billing => "billing",
			Self::Admin => "admin",
			Self::SharedKeys => "shared_keys",
			Self::Users => "users",
			Self::TestData => "test_data",
			Self::TestCanary => "test_canary",
			Self::CmsRead => "cms_read",
			Self::CmsDraft => "cms_draft",
			Self::CmsPublish => "cms_publish",
		}
	}

	/// Whether a token carrying this scope must be bound to one specific
	/// project environment (and grants no general control-plane read access).
	#[must_use]
	pub const fn requires_environment(self) -> bool {
		matches!(self, Self::TestData | Self::TestCanary)
	}

	/// Whether this scope grants `permission`: standard scopes read, `manage`
	/// creates and changes projects and environments, `admin` deletes them,
	/// `billing` reads billing and manages Solana crypto subscriptions,
	/// `users` reads an app's users, `test_data` and `test_canary` grant ONLY
	/// their respective Test MCP permission (least privilege), `cms_*` scopes
	/// grant strictly editorial CMS permissions, and none grants what only a
	/// person may do ([`Permission::requires_person`]).
	#[must_use]
	pub const fn allows(self, permission: Permission) -> bool {
		match permission {
			Permission::ViewOrganization | Permission::ViewMembers | Permission::ViewProjects => {
				!self.requires_environment()
			}
			Permission::ManageSharedKeys => matches!(self, Self::SharedKeys),
			Permission::CreateProject
			| Permission::ManageEnvironments
			| Permission::ManageConfig
			| Permission::CmsManage => {
				matches!(self, Self::Manage)
			}
			Permission::DeleteProject | Permission::DeleteEnvironment => {
				matches!(self, Self::Admin)
			}
			Permission::Deploy => matches!(self, Self::Deploy),
			Permission::Publish => matches!(self, Self::Publish),
			Permission::ViewBilling | Permission::ManageCryptoBilling => {
				matches!(self, Self::Billing)
			}
			Permission::ViewUsers => matches!(self, Self::Users),
			Permission::UseTestMcp => matches!(self, Self::TestData),
			Permission::UseProductionTestMcp => matches!(self, Self::TestCanary),
			Permission::CmsRead => {
				matches!(self, Self::CmsRead | Self::CmsDraft | Self::CmsPublish)
			}
			Permission::CmsDraft => matches!(self, Self::CmsDraft | Self::CmsPublish),
			Permission::CmsPublish => matches!(self, Self::CmsPublish),
			Permission::ManageMembers
			| Permission::ManageOwners
			| Permission::ManageCollection
			| Permission::ManageTokens
			| Permission::ManageProjectAccess
			| Permission::TransferProject
			| Permission::ManageBilling
			| Permission::ManageUsers
			| Permission::ManageProductionUsers
			| Permission::DeleteUsers
			| Permission::ManageTestMcp
			| Permission::ManageProductionTestMcp => false,
		}
	}
}

impl std::fmt::Display for TokenScope {
	fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		formatter.write_str(self.name())
	}
}

/// One thing an operation needs the caller to be allowed to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Permission {
	/// See the organisation, and the projects in it one can see.
	ViewOrganization,
	/// See who is in the organisation, with what role.
	ViewMembers,
	/// See projects and their environments.
	ViewProjects,
	/// Invite people, list and revoke invitations, and change or remove
	/// members below owner.
	ManageMembers,
	/// Make someone an owner, or demote or remove an owner; rename the
	/// organisation.
	ManageOwners,
	/// Confirm or change a project’s crash and analytics collection.
	ManageCollection,
	/// List, create, and revoke API tokens.
	ManageTokens,
	/// Set and remove the credentials every project in the organisation
	/// may use, such as its Apple push key, and see which it has.
	ManageSharedKeys,
	/// Create a project, or bring one in from another organisation.
	CreateProject,
	/// Transfer a project to another organisation.
	TransferProject,
	/// Say who works on a project, and with what [`ProjectRole`].
	ManageProjectAccess,
	/// Create environments and change their scale.
	ManageEnvironments,
	/// Delete a project, with every environment in it.
	DeleteProject,
	/// Delete an environment other than production.
	DeleteEnvironment,
	/// Ship an environment: upload archives, deploy, cancel, and roll back.
	Deploy,
	/// Publish a build to app and extension stores, with their credentials.
	Publish,
	/// Set and remove an environment's variables and secrets, and attach,
	/// verify, and detach its domains.
	ManageConfig,
	/// See what the organisation has used, what it costs, and its spend
	/// cap.
	ViewBilling,
	/// Change the organisation's spend cap and open Stripe checkout/portal.
	ManageBilling,
	/// Prepare, verify, cancel, and resume on-chain Solana Subscriptions.
	ManageCryptoBilling,
	/// Find an environment's users and organizations, and read one.
	ViewUsers,
	/// Help an environment's users outside production: disable, enable,
	/// unlock, reset two-step verification, sign out everywhere, sign in as
	/// one, and change an organization's members and setup links.
	ManageUsers,
	/// The same in production.
	ManageProductionUsers,
	/// Delete one of an environment's users or organizations.
	DeleteUsers,
	/// Enable, disable, or mint tokens for Test & Seeding MCP on non-production
	/// environments.
	ManageTestMcp,
	/// Configure break-glass windows, Canary Mode, or mint `test_canary` tokens
	/// on `production` environments.
	ManageProductionTestMcp,
	/// Invoke Test & Seeding MCP tools on a non-production environment.
	UseTestMcp,
	/// Invoke Test & Seeding MCP tools on a `production` environment.
	UseProductionTestMcp,
	/// Read published CMS slots, collections, schemas, and search indices.
	CmsRead,
	/// Edit CMS drafts, Canvist CRDT rooms, media uploads, and signed previews.
	CmsDraft,
	/// Publish, schedule, and roll back CMS revisions and Content Releases.
	CmsPublish,
	/// Configure CMS spaces, schemas, redirects, and custom domains.
	CmsManage,
}

impl Permission {
	/// Every permission.
	pub const ALL: [Self; 32] = [
		Self::ViewOrganization,
		Self::ViewMembers,
		Self::ViewProjects,
		Self::ManageMembers,
		Self::ManageOwners,
		Self::ManageCollection,
		Self::ManageTokens,
		Self::ManageSharedKeys,
		Self::CreateProject,
		Self::TransferProject,
		Self::ManageProjectAccess,
		Self::ManageEnvironments,
		Self::DeleteProject,
		Self::DeleteEnvironment,
		Self::Deploy,
		Self::Publish,
		Self::ManageConfig,
		Self::ViewBilling,
		Self::ManageBilling,
		Self::ManageCryptoBilling,
		Self::ViewUsers,
		Self::ManageUsers,
		Self::ManageProductionUsers,
		Self::DeleteUsers,
		Self::ManageTestMcp,
		Self::ManageProductionTestMcp,
		Self::UseTestMcp,
		Self::UseProductionTestMcp,
		Self::CmsRead,
		Self::CmsDraft,
		Self::CmsPublish,
		Self::CmsManage,
	];

	/// The permission's name, as errors and the docs spell it.
	#[must_use]
	pub const fn name(self) -> &'static str {
		match self {
			Self::ViewOrganization => "view_organization",
			Self::ViewMembers => "view_members",
			Self::ViewProjects => "view_projects",
			Self::ManageMembers => "manage_members",
			Self::ManageOwners => "manage_owners",
			Self::ManageCollection => "manage_collection",
			Self::ManageTokens => "manage_tokens",
			Self::ManageSharedKeys => "manage_shared_keys",
			Self::CreateProject => "create_project",
			Self::TransferProject => "transfer_project",
			Self::ManageProjectAccess => "manage_project_access",
			Self::ManageEnvironments => "manage_environments",
			Self::DeleteProject => "delete_project",
			Self::DeleteEnvironment => "delete_environment",
			Self::Deploy => "deploy",
			Self::Publish => "publish",
			Self::ManageConfig => "manage_config",
			Self::ViewBilling => "view_billing",
			Self::ManageBilling => "manage_billing",
			Self::ManageCryptoBilling => "manage_crypto_billing",
			Self::ViewUsers => "view_users",
			Self::ManageUsers => "manage_users",
			Self::ManageProductionUsers => "manage_production_users",
			Self::DeleteUsers => "delete_users",
			Self::ManageTestMcp => "manage_test_mcp",
			Self::ManageProductionTestMcp => "manage_production_test_mcp",
			Self::UseTestMcp => "use_test_mcp",
			Self::UseProductionTestMcp => "use_production_test_mcp",
			Self::CmsRead => "cms_read",
			Self::CmsDraft => "cms_draft",
			Self::CmsPublish => "cms_publish",
			Self::CmsManage => "cms_manage",
		}
	}

	/// Whether only a person may have this permission, signed in themselves
	/// or through the CLI: never an API token, whatever its scopes. Who is
	/// in an organisation, with what role there and on its projects, which
	/// tokens act in it, and which organisation a project is in are the
	/// authority to act there. A token that could invite someone,
	/// change a role, or make a token could turn itself into a membership
	/// or a credential that outlives its own scopes, expiry, and
	/// revocation, so only people hand those out. Changing an app's users
	/// or Test MCP policy is a person's too.
	#[must_use]
	pub const fn requires_person(self) -> bool {
		matches!(
			self,
			Self::ManageMembers
				| Self::ManageOwners
				| Self::ManageCollection
				| Self::ManageTokens
				| Self::TransferProject
				| Self::ManageProjectAccess
				| Self::ManageBilling
				| Self::ManageUsers
				| Self::ManageProductionUsers
				| Self::DeleteUsers
				| Self::ManageTestMcp
				| Self::ManageProductionTestMcp
		)
	}

	/// Whether the permission is about one project, which a project-bound
	/// token may have for its own project, rather than the organisation as
	/// a whole.
	#[must_use]
	pub const fn is_project_level(self) -> bool {
		matches!(
			self,
			Self::ViewProjects
				| Self::ManageProjectAccess
				| Self::ManageEnvironments
				| Self::DeleteProject
				| Self::DeleteEnvironment
				| Self::Deploy
				| Self::Publish
				| Self::ManageConfig
				| Self::ViewUsers
				| Self::ManageUsers
				| Self::ManageProductionUsers
				| Self::DeleteUsers
				| Self::ManageTestMcp
				| Self::ManageProductionTestMcp
				| Self::UseTestMcp
				| Self::UseProductionTestMcp
				| Self::CmsRead
				| Self::CmsDraft
				| Self::CmsPublish
				| Self::CmsManage
		)
	}

	/// Whether a token bound to one project may have this permission: the
	/// project-level ones, and seeing the organisation it belongs to and
	/// who is in it.
	#[must_use]
	pub const fn reaches_project_tokens(self) -> bool {
		self.is_project_level() || matches!(self, Self::ViewOrganization | Self::ViewMembers)
	}

	/// Whether a token bound to one environment may have this permission:
	/// only invoking that environment's Test & Seeding MCP.
	#[must_use]
	pub const fn reaches_environment_tokens(self) -> bool {
		matches!(self, Self::UseTestMcp | Self::UseProductionTestMcp)
	}
}

/// What an operation asks of its caller before it reads anything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Requirement {
	/// Anyone signed in: a person, or a live API token.
	SignedIn,
	/// A person, never a token: creating an organisation and accepting an
	/// invitation act for someone, not for an organisation.
	Person,
	/// A person, or a token with a scope that gives `permission`. It reaches
	/// no organisation, so nobody's role comes into it.
	Scope(Permission),
	/// `permission` in the organisation the arguments name.
	Organization(Permission),
	/// `permission` in the project the arguments name.
	Project(Permission),
	/// One of `leptoskit_rpc`'s own `rpc.*` operations, which every
	/// leptoskit server serves. They reach no organisation: the inbox and
	/// job operations read and change only the caller's own notices and
	/// jobs, of which the cloud has none, and `rpc.service_token` answers
	/// `null` because the cloud forwards nobody's identity to a service.
	Builtin,
	/// An operator: a person in the `operators` table, never a token.
	Operator,
	/// A worker, with its key. Nobody else, whatever their role.
	Worker,
	/// A pairing code in the arguments, which is the credential: anyone
	/// holding a live one may pair a worker with it, once.
	Pairing,
}

/// Every operation the control plane serves, with what it asks of its
/// caller. The authorisation tests run each one as every kind of caller
/// from this table, and fail when the server serves an operation without a
/// row.
pub const OPERATIONS: &[(&str, Requirement)] = &[
	("rpc.inbox", Requirement::Builtin),
	("rpc.mark_read", Requirement::Builtin),
	("rpc.mark_all_read", Requirement::Builtin),
	("rpc.job_status", Requirement::Builtin),
	("rpc.cancel_job", Requirement::Builtin),
	("rpc.service_token", Requirement::Builtin),
	("whoami", Requirement::SignedIn),
	("organizations", Requirement::SignedIn),
	("create_organization", Requirement::Person),
	(
		"rename_organization",
		Requirement::Organization(Permission::ManageOwners),
	),
	(
		"set_organization_picture",
		Requirement::Organization(Permission::ManageOwners),
	),
	(
		"remove_organization_picture",
		Requirement::Organization(Permission::ManageOwners),
	),
	(
		"members",
		Requirement::Organization(Permission::ViewMembers),
	),
	(
		"invite_member",
		Requirement::Organization(Permission::ManageMembers),
	),
	("accept_invitation", Requirement::Person),
	("redeem_cloud_invite", Requirement::Person),
	("join_waitlist", Requirement::Person),
	(
		"invitations",
		Requirement::Organization(Permission::ManageMembers),
	),
	(
		"revoke_invitation",
		Requirement::Organization(Permission::ManageMembers),
	),
	(
		"set_member_role",
		Requirement::Organization(Permission::ManageMembers),
	),
	(
		"remove_member",
		Requirement::Organization(Permission::ManageMembers),
	),
	(
		"tokens",
		Requirement::Organization(Permission::ManageTokens),
	),
	(
		"create_token",
		Requirement::Organization(Permission::ManageTokens),
	),
	(
		"revoke_token",
		Requirement::Organization(Permission::ManageTokens),
	),
	(
		"projects",
		Requirement::Organization(Permission::ViewOrganization),
	),
	("project", Requirement::Project(Permission::ViewProjects)),
	(
		"create_project",
		Requirement::Organization(Permission::CreateProject),
	),
	(
		"delete_project",
		Requirement::Project(Permission::DeleteProject),
	),
	(
		"transfer_project",
		Requirement::Project(Permission::TransferProject),
	),
	(
		"set_project_collection",
		Requirement::Project(Permission::ManageCollection),
	),
	(
		"project_access",
		Requirement::Project(Permission::ManageProjectAccess),
	),
	(
		"organization_access",
		Requirement::Organization(Permission::ManageMembers),
	),
	(
		"set_project_access",
		Requirement::Project(Permission::ManageProjectAccess),
	),
	(
		"remove_project_access",
		Requirement::Project(Permission::ManageProjectAccess),
	),
	(
		"set_project_picture",
		Requirement::Project(Permission::ManageEnvironments),
	),
	(
		"remove_project_picture",
		Requirement::Project(Permission::ManageEnvironments),
	),
	(
		"suggest_project_picture",
		Requirement::Project(Permission::Deploy),
	),
	(
		"environments",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"create_environment",
		Requirement::Project(Permission::ManageEnvironments),
	),
	(
		"update_environment",
		Requirement::Project(Permission::ManageEnvironments),
	),
	(
		"delete_environment",
		Requirement::Project(Permission::DeleteEnvironment),
	),
	("prepare_preview", Requirement::Project(Permission::Deploy)),
	("remove_preview", Requirement::Project(Permission::Deploy)),
	(
		"environment_status",
		Requirement::Project(Permission::ViewProjects),
	),
	("begin_upload", Requirement::Project(Permission::Deploy)),
	("complete_upload", Requirement::Project(Permission::Deploy)),
	("deploy", Requirement::Project(Permission::Deploy)),
	("publish", Requirement::Project(Permission::Publish)),
	(
		"publication",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"publications",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"publication_log",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"begin_update_upload",
		Requirement::Project(Permission::Publish),
	),
	(
		"publish_codepush_release",
		Requirement::Project(Permission::Publish),
	),
	(
		"codepush_releases",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"prune_codepush_releases",
		Requirement::Project(Permission::Publish),
	),
	(
		"publish_native_release",
		Requirement::Project(Permission::Publish),
	),
	(
		"set_native_release_rollout",
		Requirement::Project(Permission::Publish),
	),
	(
		"native_releases",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"update_retention",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"set_update_retention",
		Requirement::Project(Permission::Publish),
	),
	(
		"prune_native_releases",
		Requirement::Project(Permission::Publish),
	),
	(
		"preview_release",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"cancel_deployment",
		Requirement::Project(Permission::Deploy),
	),
	("rollback", Requirement::Project(Permission::Deploy)),
	("wake_environment", Requirement::Project(Permission::Deploy)),
	("deployment", Requirement::Project(Permission::ViewProjects)),
	(
		"deployments",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"deployment_events",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"in_flight",
		Requirement::Organization(Permission::ViewOrganization),
	),
	("build_logs", Requirement::Project(Permission::ViewProjects)),
	(
		"runtime_logs",
		Requirement::Project(Permission::ViewProjects),
	),
	("variables", Requirement::Project(Permission::ViewProjects)),
	(
		"set_variable",
		Requirement::Project(Permission::ManageConfig),
	),
	(
		"unset_variable",
		Requirement::Project(Permission::ManageConfig),
	),
	("secrets", Requirement::Project(Permission::ViewProjects)),
	("set_secret", Requirement::Project(Permission::ManageConfig)),
	(
		"unset_secret",
		Requirement::Project(Permission::ManageConfig),
	),
	("database", Requirement::Project(Permission::ViewProjects)),
	(
		"database_backups",
		Requirement::Project(Permission::ViewProjects),
	),
	("create_backup", Requirement::Project(Permission::Deploy)),
	(
		"restore_backup",
		Requirement::Project(Permission::DeleteEnvironment),
	),
	(
		"notifications",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"test_notification",
		Requirement::Project(Permission::ManageUsers),
	),
	("analytics", Requirement::Project(Permission::ViewProjects)),
	(
		"apple_push_key",
		Requirement::Organization(Permission::ManageSharedKeys),
	),
	(
		"set_apple_push_key",
		Requirement::Organization(Permission::ManageSharedKeys),
	),
	(
		"remove_apple_push_key",
		Requirement::Organization(Permission::ManageSharedKeys),
	),
	("domains", Requirement::Project(Permission::ViewProjects)),
	(
		"attach_domain",
		Requirement::Project(Permission::ManageConfig),
	),
	(
		"verify_domain",
		Requirement::Project(Permission::ManageConfig),
	),
	(
		"detach_domain",
		Requirement::Project(Permission::ManageConfig),
	),
	(
		"test_mcp_policy",
		Requirement::Project(Permission::ViewProjects),
	),
	(
		"configure_test_mcp",
		Requirement::Project(Permission::ManageTestMcp),
	),
	(
		"create_test_mcp_token",
		Requirement::Project(Permission::ManageTestMcp),
	),
	("plans", Requirement::SignedIn),
	("share_review", Requirement::Scope(Permission::Deploy)),
	("open_review", Requirement::Person),
	("admit_reviewer", Requirement::Scope(Permission::Deploy)),
	("usage", Requirement::Organization(Permission::ViewBilling)),
	(
		"estimate",
		Requirement::Organization(Permission::ViewOrganization),
	),
	(
		"set_spend_cap",
		Requirement::Organization(Permission::ManageBilling),
	),
	(
		"subscription",
		Requirement::Organization(Permission::ViewBilling),
	),
	(
		"checkout",
		Requirement::Organization(Permission::ManageBilling),
	),
	(
		"portal",
		Requirement::Organization(Permission::ManageBilling),
	),
	(
		"solana_subscription_prepare",
		Requirement::Organization(Permission::ManageCryptoBilling),
	),
	(
		"solana_subscription_verify",
		Requirement::Organization(Permission::ManageCryptoBilling),
	),
	(
		"solana_subscription_cancel_prepare",
		Requirement::Organization(Permission::ManageCryptoBilling),
	),
	(
		"solana_subscription_resume_prepare",
		Requirement::Organization(Permission::ManageCryptoBilling),
	),
	("pair", Requirement::Pairing),
	("claim", Requirement::Worker),
	("renew", Requirement::Worker),
	("append_log", Requirement::Worker),
	("begin_image_upload", Requirement::Worker),
	("complete_image_upload", Requirement::Worker),
	("finish", Requirement::Worker),
	("report_status", Requirement::Worker),
	("report_status_batch", Requirement::Worker),
	("cluster_environments", Requirement::Worker),
	("notification_tenants", Requirement::Worker),
	("report_notifications", Requirement::Worker),
	("analytics_tenants", Requirement::Worker),
	("report_analytics", Requirement::Worker),
	("clusters", Requirement::Operator),
	("register_cluster", Requirement::Operator),
	("set_cluster_facts", Requirement::Operator),
	("workers", Requirement::Operator),
	("jobs", Requirement::Operator),
	("issue_pairing", Requirement::Operator),
	("revoke_worker", Requirement::Operator),
	("reconcile", Requirement::Operator),
	("issue_cloud_invite", Requirement::Operator),
	("cloud_invites", Requirement::Operator),
	("revoke_cloud_invite", Requirement::Operator),
	("grant_plan", Requirement::Operator),
	("revoke_plan_grant", Requirement::Operator),
	("plan_grants", Requirement::Operator),
	("operator_catalogue", Requirement::Operator),
	("set_price_catalogue", Requirement::Operator),
	("organization_limits", Requirement::Operator),
	("set_organization_limits", Requirement::Operator),
	("waitlist", Requirement::Operator),
	("admit_from_waitlist", Requirement::Operator),
	("solana_collectible_subscriptions", Requirement::Operator),
	("reserve_solana_collection", Requirement::Operator),
	("reconcile_solana_collections", Requirement::Operator),
	("record_solana_collection", Requirement::Operator),
];

/// What `name` asks of its caller, from [`OPERATIONS`].
#[must_use]
pub fn requirement(name: &str) -> Option<Requirement> {
	OPERATIONS
		.iter()
		.find(|(operation, _)| *operation == name)
		.map(|(_, requirement)| *requirement)
}

/// Organisation slugs the console's own routes use, so `/<org>` can never
/// shadow one: `/sign-in`, `/device`, `/welcome`, and the rest.
pub const RESERVED_ORGANIZATION_SLUGS: [&str; 9] = [
	"sign-in",
	"device",
	"welcome",
	"invitations",
	"todo",
	"account",
	"organizations",
	"operator",
	"review",
];

/// Project slugs the console's `/<org>/…` routes use.
pub const RESERVED_PROJECT_SLUGS: [&str; 2] = ["new", "settings"];

/// Environment names the console's `/<org>/<project>/…` routes use.
pub const RESERVED_ENVIRONMENT_NAMES: [&str; 7] = [
	"releases", "stores", "publish", "sign", "settings", "ship", "logs",
];

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn the_table_is_the_module_docs() {
		// Owner, admin, developer, billing, viewer, contributor.
		let expected: [(Permission, &str); 32] = [
			(Permission::ViewOrganization, "✓✓✓✓✓✓"),
			(Permission::ViewMembers, "✓✓✓✓✓·"),
			(Permission::ViewProjects, "✓✓✓✓✓·"),
			(Permission::ManageMembers, "✓✓····"),
			(Permission::ManageOwners, "✓·····"),
			(Permission::ManageCollection, "✓·····"),
			(Permission::ManageTokens, "✓✓····"),
			(Permission::ManageSharedKeys, "✓✓····"),
			(Permission::CreateProject, "✓✓✓···"),
			(Permission::TransferProject, "✓✓····"),
			(Permission::ManageProjectAccess, "✓✓····"),
			(Permission::ManageEnvironments, "✓✓✓···"),
			(Permission::DeleteProject, "✓✓····"),
			(Permission::DeleteEnvironment, "✓✓····"),
			(Permission::Deploy, "✓✓✓···"),
			(Permission::Publish, "✓✓✓···"),
			(Permission::ManageConfig, "✓✓✓···"),
			(Permission::ViewBilling, "✓✓·✓··"),
			(Permission::ManageBilling, "✓··✓··"),
			(Permission::ManageCryptoBilling, "✓··✓··"),
			(Permission::ViewUsers, "✓✓✓···"),
			(Permission::ManageUsers, "✓✓✓···"),
			(Permission::ManageProductionUsers, "✓✓····"),
			(Permission::DeleteUsers, "✓✓····"),
			(Permission::ManageTestMcp, "✓✓✓···"),
			(Permission::ManageProductionTestMcp, "✓✓····"),
			(Permission::UseTestMcp, "✓✓✓···"),
			(Permission::UseProductionTestMcp, "✓✓····"),
			(Permission::CmsRead, "✓✓✓✓✓·"),
			(Permission::CmsDraft, "✓✓✓···"),
			(Permission::CmsPublish, "✓✓✓···"),
			(Permission::CmsManage, "✓✓✓···"),
		];
		assert_eq!(expected.map(|(permission, _)| permission), Permission::ALL);

		for (permission, marks) in expected {
			let roles: String = Role::ALL
				.into_iter()
				.map(|role| if role.allows(permission) { '✓' } else { '·' })
				.collect();
			assert_eq!(roles, marks, "{permission:?}");
		}
	}

	#[test]
	fn cms_scopes_are_least_privilege_and_separate_from_deploy_and_secrets() {
		assert!(TokenScope::CmsRead.allows(Permission::CmsRead));
		assert!(!TokenScope::CmsRead.allows(Permission::CmsDraft));
		assert!(!TokenScope::CmsRead.allows(Permission::CmsPublish));

		assert!(TokenScope::CmsDraft.allows(Permission::CmsRead));
		assert!(TokenScope::CmsDraft.allows(Permission::CmsDraft));
		assert!(!TokenScope::CmsDraft.allows(Permission::CmsPublish));

		assert!(TokenScope::CmsPublish.allows(Permission::CmsRead));
		assert!(TokenScope::CmsPublish.allows(Permission::CmsDraft));
		assert!(TokenScope::CmsPublish.allows(Permission::CmsPublish));

		for cms_scope in [
			TokenScope::CmsRead,
			TokenScope::CmsDraft,
			TokenScope::CmsPublish,
		] {
			assert!(!cms_scope.allows(Permission::Deploy));
			assert!(!cms_scope.allows(Permission::ManageConfig));
			assert!(!cms_scope.allows(Permission::ManageEnvironments));
			assert!(!cms_scope.allows(Permission::DeleteProject));
			assert!(!cms_scope.allows(Permission::ViewBilling));
			assert!(!cms_scope.allows(Permission::ViewUsers));
			assert!(!cms_scope.allows(Permission::CmsManage));
		}

		// Non-CMS scopes cannot mutate CMS content directly.
		assert!(!TokenScope::Deploy.allows(Permission::CmsPublish));
		assert!(!TokenScope::Read.allows(Permission::CmsDraft));
		assert!(TokenScope::Manage.allows(Permission::CmsManage));
	}

	#[test]
	fn a_role_on_a_project_gives_what_the_same_role_gives_everywhere() {
		for permission in Permission::ALL {
			for (on_a_project, everywhere) in [
				(ProjectRole::Admin, Role::Admin),
				(ProjectRole::Developer, Role::Developer),
				(ProjectRole::Viewer, Role::Viewer),
			] {
				assert_eq!(
					on_a_project.allows(permission),
					permission.is_project_level() && everywhere.allows(permission),
					"{on_a_project} {permission:?}"
				);
				assert_eq!(everywhere.in_projects(), Some(on_a_project));
			}
		}

		assert_eq!(Role::Owner.in_projects(), Some(ProjectRole::Admin));
		assert_eq!(Role::Billing.in_projects(), Some(ProjectRole::Viewer));
		assert_eq!(Role::Contributor.in_projects(), None);
	}

	#[test]
	fn the_stronger_project_role_covers_the_other() {
		for one in ProjectRole::ALL {
			for other in ProjectRole::ALL {
				let covers = Permission::ALL
					.into_iter()
					.all(|permission| one.allows(permission) || !other.allows(permission));
				assert_eq!(one.covers(other), covers, "{one} {other}");
				let stronger = ProjectRole::stronger(Some(one), Some(other)).unwrap();
				assert!(stronger.covers(one) && stronger.covers(other));
			}

			assert_eq!(ProjectRole::stronger(Some(one), None), Some(one));
			assert_eq!(ProjectRole::stronger(None, Some(one)), Some(one));
		}

		assert_eq!(ProjectRole::stronger(None, None), None);
	}

	#[test]
	fn crypto_billing_needs_the_billing_scope_and_owner_or_billing_role() {
		let granting: Vec<TokenScope> = TokenScope::ALL
			.into_iter()
			.filter(|scope| scope.allows(Permission::ManageCryptoBilling))
			.collect();
		assert_eq!(granting, [TokenScope::Billing]);
		assert!(!Permission::ManageCryptoBilling.requires_person());
		assert!(!Permission::ManageCryptoBilling.is_project_level());
		assert!(!Permission::ManageCryptoBilling.reaches_project_tokens());
		assert_eq!(
			Permission::ManageCryptoBilling.name(),
			"manage_crypto_billing"
		);
	}

	#[test]
	fn deleting_needs_the_admin_scope_by_name() {
		for permission in [Permission::DeleteProject, Permission::DeleteEnvironment] {
			let granting: Vec<TokenScope> = TokenScope::ALL
				.into_iter()
				.filter(|scope| scope.allows(permission))
				.collect();
			assert_eq!(granting, [TokenScope::Admin], "{permission:?}");
		}
	}

	/// A developer may give the `manage` scope, so the organisation's
	/// shared keys need one only owners and admins may give.
	#[test]
	fn shared_keys_need_their_own_scope_which_only_owners_and_admins_give() {
		let granting: Vec<TokenScope> = TokenScope::ALL
			.into_iter()
			.filter(|scope| scope.allows(Permission::ManageSharedKeys))
			.collect();
		assert_eq!(granting, [TokenScope::SharedKeys]);

		let givers: Vec<Role> = Role::ALL
			.into_iter()
			.filter(|role| role.grants(TokenScope::SharedKeys))
			.collect();
		assert_eq!(givers, [Role::Owner, Role::Admin]);

		// It carries nothing a project needs.
		for permission in Permission::ALL {
			assert!(
				!TokenScope::SharedKeys.allows(permission)
					|| matches!(
						permission,
						Permission::ManageSharedKeys
							| Permission::ViewOrganization
							| Permission::ViewMembers
							| Permission::ViewProjects
					),
				"{permission:?}"
			);
		}
	}

	#[test]
	fn deploying_needs_the_deploy_scope_by_name() {
		let granting: Vec<TokenScope> = TokenScope::ALL
			.into_iter()
			.filter(|scope| scope.allows(Permission::Deploy))
			.collect();
		assert_eq!(granting, [TokenScope::Deploy]);
	}

	#[test]
	fn reading_an_apps_users_needs_the_users_scope_by_name() {
		let granting: Vec<TokenScope> = TokenScope::ALL
			.into_iter()
			.filter(|scope| scope.allows(Permission::ViewUsers))
			.collect();
		assert_eq!(granting, [TokenScope::Users]);
		assert!(!Permission::ViewUsers.requires_person());
		assert!(Permission::ManageUsers.requires_person());
		assert!(Role::Developer.grants(TokenScope::Users));
		assert!(!Role::Billing.grants(TokenScope::Users));
		assert!(!Role::Viewer.grants(TokenScope::Users));
		assert!(!Role::Contributor.grants(TokenScope::Read));
	}

	#[test]
	fn test_mcp_scopes_are_strictly_least_privilege() {
		let non_prod: Vec<TokenScope> = TokenScope::ALL
			.into_iter()
			.filter(|scope| scope.allows(Permission::UseTestMcp))
			.collect();
		assert_eq!(non_prod, [TokenScope::TestData]);
		let prod: Vec<TokenScope> = TokenScope::ALL
			.into_iter()
			.filter(|scope| scope.allows(Permission::UseProductionTestMcp))
			.collect();
		assert_eq!(prod, [TokenScope::TestCanary]);
		assert!(TokenScope::TestData.requires_environment());
		assert!(TokenScope::TestCanary.requires_environment());
		assert!(!TokenScope::TestData.allows(Permission::ViewOrganization));
		assert!(!TokenScope::TestData.allows(Permission::ViewProjects));

		assert!(!TokenScope::TestCanary.allows(Permission::ViewOrganization));
		assert!(!TokenScope::TestCanary.allows(Permission::UseTestMcp));
		assert!(Role::Developer.grants(TokenScope::TestData));
		assert!(!Role::Developer.grants(TokenScope::TestCanary));
		assert!(Role::Admin.grants(TokenScope::TestCanary));
		assert!(Role::Owner.grants(TokenScope::TestCanary));
		assert!(!Role::Viewer.grants(TokenScope::TestData));
	}

	#[test]
	fn configuration_needs_the_manage_scope_by_name() {
		let granting: Vec<TokenScope> = TokenScope::ALL
			.into_iter()
			.filter(|scope| scope.allows(Permission::ManageConfig))
			.collect();
		assert_eq!(granting, [TokenScope::Manage]);
	}

	#[test]
	fn every_scope_reads_and_none_grants_more_than_its_role_could() {
		for scope in TokenScope::ALL {
			if scope.requires_environment() {
				assert!(!scope.allows(Permission::ViewOrganization));
				assert!(!scope.allows(Permission::ViewMembers));
				assert!(!scope.allows(Permission::ViewProjects));
			} else {
				assert!(scope.allows(Permission::ViewOrganization));
				assert!(scope.allows(Permission::ViewProjects));
			}
		}

		// A role may only give scopes whose permissions it has itself, so a
		// token it mints can never do more than its creator.
		for role in Role::ALL {
			for scope in TokenScope::ALL
				.into_iter()
				.filter(|scope| role.grants(*scope))
			{
				for permission in Permission::ALL {
					assert!(
						!scope.allows(permission) || role.allows(permission),
						"{role} {scope} {permission:?}"
					);
				}
			}
		}
	}

	#[test]
	fn only_people_decide_who_may_act_and_what_may_be_spent() {
		let person_only: Vec<Permission> = Permission::ALL
			.into_iter()
			.filter(|permission| permission.requires_person())
			.collect();
		assert_eq!(
			person_only,
			[
				Permission::ManageMembers,
				Permission::ManageOwners,
				Permission::ManageCollection,
				Permission::ManageTokens,
				Permission::TransferProject,
				Permission::ManageProjectAccess,
				Permission::ManageBilling,
				Permission::ManageUsers,
				Permission::ManageProductionUsers,
				Permission::DeleteUsers,
				Permission::ManageTestMcp,
				Permission::ManageProductionTestMcp,
			]
		);

		for scope in TokenScope::ALL {
			for permission in person_only.iter().copied() {
				assert!(!scope.allows(permission), "{scope} {permission:?}");
			}
		}
	}

	#[test]
	fn giving_a_role_is_managing_members_and_owning_for_owner() {
		for giver in Role::ALL {
			for role in Role::ALL {
				let expected = match giver {
					Role::Owner => true,
					Role::Admin => role != Role::Owner,
					Role::Developer | Role::Billing | Role::Viewer | Role::Contributor => false,
				};

				assert_eq!(giver.may_give(role), expected, "{giver} {role}");
			}
		}
	}

	#[test]
	fn every_operation_has_one_row() {
		let mut names: Vec<&str> = OPERATIONS.iter().map(|(name, _)| *name).collect();
		names.sort_unstable();
		let count = names.len();
		names.dedup();
		assert_eq!(names.len(), count, "an operation is listed twice");
		assert_eq!(
			requirement("delete_project"),
			Some(Requirement::Project(Permission::DeleteProject))
		);
		assert_eq!(
			requirement("invite_member"),
			Some(Requirement::Organization(Permission::ManageMembers))
		);
		assert_eq!(requirement("rpc.inbox"), Some(Requirement::Builtin));

		assert_eq!(
			requirement("deploy"),
			Some(Requirement::Project(Permission::Deploy))
		);
		assert_eq!(requirement("claim"), Some(Requirement::Worker));
		assert_eq!(requirement("reconcile"), Some(Requirement::Operator));
		assert_eq!(requirement("ship_it"), None);
	}

	#[test]
	fn roles_and_scopes_spell_themselves_like_the_wire() {
		for role in Role::ALL {
			assert_eq!(
				serde_json::to_string(&role).unwrap(),
				format!("\"{}\"", role.as_str())
			);
		}

		for role in ProjectRole::ALL {
			assert_eq!(
				serde_json::to_string(&role).unwrap(),
				format!("\"{}\"", role.as_str())
			);
		}

		for scope in TokenScope::ALL {
			assert_eq!(
				serde_json::to_string(&scope).unwrap(),
				format!("\"{}\"", scope.name())
			);
		}
	}
}
