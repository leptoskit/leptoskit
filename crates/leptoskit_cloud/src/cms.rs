//! Hosted LeptosKit CMS: the shared multi-tenant cluster CMS Hub contract,
//! dedicated non-engineering editorial roles (`EditorialRole::{Editor, Author}`),
//! quota & spend-cap enforcement (reads and exports stay active even when
//! writes are paused), apex zone DNS verification (`_leptoskit-zone.<apex>`),
//! and pinned official template image resolution for `Source::Template`.
//!
//! Feature-free builds compile cleanly for `wasm32-unknown-unknown` with zero
//! server or filesystem dependencies.

use schemars::JsonSchema;
use serde::Deserialize;
use serde::Serialize;
use uuid::Uuid;

use crate::access::Permission;
use crate::access::ProjectRole;
use crate::access::Role;
use crate::access::TokenScope;
use crate::deployment::Source;

/// The service name keyed under `[services]` and routed under `/_leptoskit/cms`.
pub const SERVICE: &str = "cms";

/// The registry crate name identifying hosted CMS in `[services.cms]`.
pub const CRATE: &str = "leptoskit_cms";

/// In-cluster CMS Hub URL injected into app processes.
pub const URL_ENV: &str = "LEPTOSKIT_SERVICE_CMS_URL";

/// Shared secret token injected into app processes for signing CMS Hub calls.
pub const TOKEN_ENV: &str = "LEPTOSKIT_SERVICE_CMS_TOKEN";

/// Database URL leased to the CMS Hub for a tenant's isolated `cms_<env>` schema.
pub const DATABASE_URL_LEASE: &str = "LEPTOSKIT_CMS_DATABASE_URL";

/// Kubernetes Service name for the cluster CMS Hub.
pub const PLATFORM_SERVICE: &str = "cms";

/// DNS TXT label prefix for apex zone ownership verification.
pub const ZONE_CHALLENGE_PREFIX: &str = "_leptoskit-zone";

/// Official built-in template slugs accepted by `Source::Template { name }`.
pub const OFFICIAL_TEMPLATES: [&str; 5] = ["blog", "docs", "changelog", "landing", "portfolio"];

/// Returns the hub-private tenant path `/t/<tenant_hex>`.
#[must_use]
pub fn tenant_path(tenant: Uuid) -> String {
	format!("/t/{}", tenant.simple())
}

/// Returns the hosted Cloud Streamable HTTP MCP endpoint for one environment:
/// `/api/{org}/{project}/{env}/cms-mcp`.
#[must_use]
pub fn mcp_path(organization: &str, project: &str, environment: &str) -> String {
	format!("/api/{organization}/{project}/{environment}/cms-mcp")
}

/// Deterministic shard index in `0..shard_count` for `environment_id`.
#[must_use]
pub fn shard_for_environment(environment_id: Uuid, shard_count: u32) -> u32 {
	use sha2::Digest as _;

	if shard_count <= 1 {
		return 0;
	}
	let digest = sha2::Sha256::digest(environment_id.as_bytes());
	let head = u64::from_be_bytes([
		digest[0], digest[1], digest[2], digest[3], digest[4], digest[5], digest[6], digest[7],
	]);
	u32::try_from(head % u64::from(shard_count)).unwrap_or(0)
}

/// Editorial role evaluated inside a CMS Space / Cloud CMS Hub.
///
/// Extends Cloud's core engineering roles with non-engineering `Editor` and
/// `Author` roles so writers and marketers can publish or draft content without
/// ever gaining `Deploy`, `ManageConfig`, `DeleteProject`, `ManageBilling`,
/// `ManageMembers`, or `ManageUsers` permissions.
#[derive(
	Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum EditorialRole {
	Owner,
	Admin,
	Developer,
	/// Full editorial rights: create, edit, schedule, publish, roll back, and
	/// manage media inside the CMS space. Cannot deploy code or touch secrets.
	Editor,
	/// Draft-only contributor: create and edit drafts, comment, upload media,
	/// and request review. Cannot publish live or touch code/secrets.
	Author,
	/// Read-only access to published and preview CMS content.
	Viewer,
}

impl EditorialRole {
	/// Every editorial role, strongest first.
	pub const ALL: [Self; 6] = [
		Self::Owner,
		Self::Admin,
		Self::Developer,
		Self::Editor,
		Self::Author,
		Self::Viewer,
	];

	/// Maps a Cloud organisation [`Role`] to its baseline CMS editorial role.
	#[must_use]
	pub const fn from_org_role(role: Role) -> Option<Self> {
		match role {
			Role::Owner => Some(Self::Owner),
			Role::Admin => Some(Self::Admin),
			Role::Developer => Some(Self::Developer),
			Role::Billing | Role::Viewer => Some(Self::Viewer),
			Role::Contributor => None,
		}
	}

	/// Maps a Cloud [`ProjectRole`] to its baseline CMS editorial role.
	#[must_use]
	pub const fn from_project_role(role: ProjectRole) -> Self {
		match role {
			ProjectRole::Admin => Self::Admin,
			ProjectRole::Developer => Self::Developer,
			ProjectRole::Viewer => Self::Viewer,
		}
	}

	/// Strict authorization predicate for `permission` inside a CMS Space.
	///
	/// `Editor` and `Author` are strictly confined to CMS editorial permissions
	/// and NEVER satisfy `Deploy`, `ManageConfig`, `DeleteProject`,
	/// `DeleteEnvironment`, `ManageBilling`, `ManageMembers`, `ManageTokens`,
	/// `ManageUsers`, or `CmsManage`.
	#[must_use]
	pub const fn allows(self, permission: Permission) -> bool {
		match self {
			Self::Owner => Role::Owner.allows(permission),
			Self::Admin => Role::Admin.allows(permission),
			Self::Developer => Role::Developer.allows(permission),
			Self::Editor => matches!(
				permission,
				Permission::ViewOrganization
					| Permission::ViewProjects
					| Permission::CmsRead
					| Permission::CmsDraft
					| Permission::CmsPublish
			),
			Self::Author => matches!(
				permission,
				Permission::ViewOrganization
					| Permission::ViewProjects
					| Permission::CmsRead
					| Permission::CmsDraft
			),
			Self::Viewer => matches!(
				permission,
				Permission::ViewOrganization | Permission::ViewProjects | Permission::CmsRead
			),
		}
	}

	/// Effective authorization combining a human's `EditorialRole` with an
	/// optional API token scope list (a token can NEVER exceed either its
	/// creator's role or its own scopes).
	#[must_use]
	pub fn allows_with_scopes(self, permission: Permission, scopes: Option<&[TokenScope]>) -> bool {
		if !self.allows(permission) {
			return false;
		}
		if let Some(scopes) = scopes {
			if permission.requires_person() {
				return false;
			}
			return scopes.iter().any(|scope| scope.allows(permission));
		}
		true
	}
}

/// Runtime state of one tenant served by the cluster CMS Hub.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum CmsTenantState {
	Pending,
	Unused,
	Waiting,
	Serving,
	/// Spend cap or plan storage ceiling reached: writes/uploads are paused,
	/// while public reads and full content exports remain active.
	WritesPaused {
		reason: String,
	},
	Failed {
		reason: String,
	},
	Removing,
}

/// Plan quota limits and spend-cap policy for a Cloud CMS tenant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CmsQuotaLimits {
	pub max_entries: u64,
	pub max_media_bytes: u64,
	pub max_monthly_requests: u64,
	pub max_editors: u32,
}

impl CmsQuotaLimits {
	/// Generous free-tier defaults included with every LeptosKit Cloud account.
	pub const FREE: Self = Self {
		max_entries: 1_000,
		max_media_bytes: 1024 * 1024 * 1024, // 1 GiB
		max_monthly_requests: 100_000,
		max_editors: 3,
	};

	/// Pro plan defaults.
	pub const PRO: Self = Self {
		max_entries: 25_000,
		max_media_bytes: 25 * 1024 * 1024 * 1024, // 25 GiB
		max_monthly_requests: 5_000_000,
		max_editors: 15,
	};

	/// Evaluates whether new writes/uploads should be paused while keeping reads
	/// and content exports active.
	#[must_use]
	pub fn write_pause_reason(self, usage: &CmsUsageReport, spend_cap_hit: bool) -> Option<String> {
		if spend_cap_hit {
			return Some(
				"spend cap reached: CMS writes and uploads are paused (public reads and exports remain available)"
					.to_owned(),
			);
		}
		if usage.entry_count >= self.max_entries {
			return Some(format!(
				"entry quota reached ({} / {}): writes paused; reads and export remain available",
				usage.entry_count, self.max_entries
			));
		}
		if usage.media_bytes >= self.max_media_bytes {
			return Some(format!(
				"media storage quota reached ({} / {} bytes): uploads paused; reads and export remain available",
				usage.media_bytes, self.max_media_bytes
			));
		}
		None
	}
}

/// Usage metrics reported by `leptoskit-cloud-cms` for metering and billing.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CmsUsageReport {
	pub tenant: Uuid,
	pub entry_count: u64,
	pub media_bytes: u64,
	pub api_requests: u64,
	pub active_editors: u32,
}

/// Summary of an environment's hosted CMS space.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CmsSpaceSummary {
	pub tenant: Uuid,
	pub space: String,
	pub database: String,
	pub state: CmsTenantState,
	pub mcp_endpoint: String,
	pub writes_paused: bool,
	pub usage: CmsUsageReport,
}

/// Apex DNS zone ownership verification (`_leptoskit-zone.<apex>` TXT record)
/// enabling instant subdomain attachment (`blog.<apex>`, `docs.<apex>`, etc.).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ZoneVerification {
	pub apex_domain: String,
	pub txt_record_name: String,
	pub txt_record_value: String,
	pub verified: bool,
}

impl ZoneVerification {
	/// Builds the TXT challenge record for `apex_domain`.
	#[must_use]
	pub fn new(apex_domain: &str, token: &str) -> Self {
		let apex = apex_domain
			.trim()
			.trim_end_matches('.')
			.to_ascii_lowercase();
		Self {
			txt_record_name: format!("{ZONE_CHALLENGE_PREFIX}.{apex}"),
			txt_record_value: format!("leptoskit-zone={token}"),
			apex_domain: apex,
			verified: false,
		}
	}

	/// Checks whether `hostname` is covered by this verified apex zone while
	/// enforcing reserved platform domain protection (`reserved_domains` such
	/// as `leptoskit.dev` and `leptoskit.app` require explicit operator
	/// allowlisting via `org_allowlisted`).
	///
	/// # Errors
	///
	/// Returns a clear diagnostic when the zone is unverified, `hostname` is
	/// outside the zone, or `hostname` targets a protected platform domain.
	pub fn authorize_subdomain(
		&self,
		hostname: &str,
		reserved_domains: &[&str],
		org_allowlisted: bool,
	) -> Result<(), String> {
		let host = hostname.trim().trim_end_matches('.').to_ascii_lowercase();
		for reserved in reserved_domains {
			let res = reserved.trim().trim_end_matches('.').to_ascii_lowercase();
			let under_reserved = host == res
				|| host
					.strip_suffix(&res)
					.is_some_and(|prefix| prefix.ends_with('.'));
			if under_reserved && !org_allowlisted {
				return Err(format!(
					"`{host}` is under reserved platform domain `{res}` and requires operator org allowlisting"
				));
			}
		}

		if !self.verified {
			return Err(format!(
				"apex zone `{}` is not verified yet; publish TXT `{}` = `{}`",
				self.apex_domain, self.txt_record_name, self.txt_record_value
			));
		}

		let in_zone = host == self.apex_domain
			|| host
				.strip_suffix(&self.apex_domain)
				.is_some_and(|prefix| prefix.ends_with('.'));
		if !in_zone {
			return Err(format!(
				"`{host}` is not inside verified apex zone `{}`",
				self.apex_domain
			));
		}

		Ok(())
	}
}

/// Pinned official container image resolved from [`Source::Template`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OfficialTemplateImage {
	pub template: String,
	pub image: String,
	pub version: String,
}

impl OfficialTemplateImage {
	/// Builds a wire-safe [`Source::Template`] for any official CMS template
	/// slug (`blog`, `docs`, `changelog`, `landing`, `portfolio`).
	///
	/// Because `"docs"` is reserved as a top-level console [`Slug`], `"docs"`
	/// encodes on the wire as `cms-docs` and decodes back to `"docs"` in
	/// [`Self::resolve`].
	///
	/// # Errors
	///
	/// Returns an error if `slug` is not a recognized official CMS template.
	pub fn source_for_template(slug: &str) -> Result<Source, String> {
		let resolved = Self::resolve_slug(slug)?;
		let wire_name = if resolved.template == "docs" {
			"cms-docs"
		} else {
			resolved.template.as_str()
		};
		let name = crate::slug::Slug::parse(wire_name)
			.map_err(|err| format!("invalid template slug `{wire_name}`: {err}"))?;
		Ok(Source::Template { name })
	}

	/// Resolves an official CMS template name (`blog`, `docs`, `changelog`,
	/// `landing`, `portfolio`, or its `cms-<name>` wire alias) to its pinned
	/// pre-built container image.
	///
	/// # Errors
	///
	/// Returns an error if `slug` does not name an official CMS template.
	pub fn resolve_slug(slug: &str) -> Result<Self, String> {
		let canonical = slug.strip_prefix("cms-").unwrap_or(slug);
		if !OFFICIAL_TEMPLATES.contains(&canonical) {
			return Err(format!(
				"unknown official template `{slug}`; expected one of: {}",
				OFFICIAL_TEMPLATES.join(", ")
			));
		}
		let version = env!("CARGO_PKG_VERSION").to_owned();
		Ok(Self {
			template: canonical.to_owned(),
			image: format!("ghcr.io/leptoskit/cms-template-{canonical}:v{version}"),
			version,
		})
	}

	/// Resolves an official `Source::Template { name }` to its pinned pre-built
	/// container image so `lk cloud launch --template <name>` launches in
	/// seconds with zero Rust compile time.
	///
	/// # Errors
	///
	/// Returns an error if `source` is not a `Source::Template` or names an
	/// unknown template slug.
	pub fn resolve(source: &Source) -> Result<Self, String> {
		let Source::Template { name } = source else {
			return Err("expected `Source::Template`".to_owned());
		};
		Self::resolve_slug(name.as_str())
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::slug::Slug;

	#[test]
	fn editorial_roles_and_cms_scopes_enforce_strict_least_privilege_matrix() {
		let forbidden_for_editorial = [
			Permission::Deploy,
			Permission::Publish,
			Permission::ManageConfig,
			Permission::ManageEnvironments,
			Permission::DeleteProject,
			Permission::DeleteEnvironment,
			Permission::CreateProject,
			Permission::TransferProject,
			Permission::ManageMembers,
			Permission::ManageOwners,
			Permission::ManageTokens,
			Permission::ManageProjectAccess,
			Permission::ViewBilling,
			Permission::ManageBilling,
			Permission::ManageCryptoBilling,
			Permission::ViewUsers,
			Permission::ManageUsers,
			Permission::ManageProductionUsers,
			Permission::DeleteUsers,
			Permission::ManageTestMcp,
			Permission::ManageProductionTestMcp,
			Permission::UseTestMcp,
			Permission::UseProductionTestMcp,
			Permission::CmsManage,
		];

		// Editor can read, draft, and publish content — NEVER deploy/secrets/billing/members/cms_manage.
		assert!(EditorialRole::Editor.allows(Permission::CmsRead));
		assert!(EditorialRole::Editor.allows(Permission::CmsDraft));
		assert!(EditorialRole::Editor.allows(Permission::CmsPublish));
		for perm in forbidden_for_editorial {
			assert!(
				!EditorialRole::Editor.allows(perm),
				"Editor must NEVER have {perm:?}"
			);
		}

		// Author can ONLY read and draft — NEVER publish live or anything above.
		assert!(EditorialRole::Author.allows(Permission::CmsRead));
		assert!(EditorialRole::Author.allows(Permission::CmsDraft));
		assert!(!EditorialRole::Author.allows(Permission::CmsPublish));
		for perm in forbidden_for_editorial {
			assert!(
				!EditorialRole::Author.allows(perm),
				"Author must NEVER have {perm:?}"
			);
		}

		// Token scopes strictly intersect with the creator's role.
		assert!(
			EditorialRole::Author
				.allows_with_scopes(Permission::CmsDraft, Some(&[TokenScope::CmsDraft]))
		);
		// Even if an Author somehow holds a cms_publish token, role ceiling blocks publish!
		assert!(
			!EditorialRole::Author
				.allows_with_scopes(Permission::CmsPublish, Some(&[TokenScope::CmsPublish]))
		);
		// An Owner holding a cms_draft token CANNOT publish live!
		assert!(
			!EditorialRole::Owner
				.allows_with_scopes(Permission::CmsPublish, Some(&[TokenScope::CmsDraft]))
		);
		// cms_publish token CANNOT deploy or manage secrets even if created by Owner!
		for perm in [
			Permission::Deploy,
			Permission::ManageConfig,
			Permission::DeleteProject,
			Permission::ManageBilling,
			Permission::ManageMembers,
			Permission::CmsManage,
		] {
			assert!(
				!EditorialRole::Owner.allows_with_scopes(perm, Some(&[TokenScope::CmsPublish])),
				"cms_publish token must NEVER grant {perm:?}"
			);
		}
	}

	#[test]
	fn apex_zone_verification_allows_subdomains_and_protects_reserved_domains() {
		let mut acme_zone = ZoneVerification::new("acme.com", "tok123");
		assert_eq!(acme_zone.txt_record_name, "_leptoskit-zone.acme.com");
		// Unverified zone rejects attachment.
		assert!(
			acme_zone
				.authorize_subdomain("blog.acme.com", &["leptoskit.dev", "leptoskit.app"], false)
				.is_err()
		);
		acme_zone.verified = true;
		assert!(
			acme_zone
				.authorize_subdomain("blog.acme.com", &["leptoskit.dev", "leptoskit.app"], false)
				.is_ok()
		);
		assert!(
			acme_zone
				.authorize_subdomain("docs.acme.com", &["leptoskit.dev", "leptoskit.app"], false)
				.is_ok()
		);
		assert!(
			acme_zone
				.authorize_subdomain("evil.other.com", &["leptoskit.dev", "leptoskit.app"], false)
				.is_err()
		);

		// Reserved platform domain requires operator allowlisting.
		let mut lk_zone = ZoneVerification::new("leptoskit.dev", "tok999");
		lk_zone.verified = true;
		assert!(
			lk_zone
				.authorize_subdomain(
					"blog.leptoskit.dev",
					&["leptoskit.dev", "leptoskit.app"],
					false
				)
				.is_err()
		);
		assert!(
			lk_zone
				.authorize_subdomain(
					"blog.leptoskit.dev",
					&["leptoskit.dev", "leptoskit.app"],
					true
				)
				.is_ok()
		);
	}

	#[test]
	fn official_template_resolution_covers_all_five_and_rejects_unknown() {
		for slug in OFFICIAL_TEMPLATES {
			let source = OfficialTemplateImage::source_for_template(slug)
				.expect("official template source builds");
			let resolved =
				OfficialTemplateImage::resolve(&source).expect("official template resolves");
			assert_eq!(resolved.template, slug);
			assert!(resolved.image.contains(slug));
			assert_eq!(OfficialTemplateImage::resolve_slug(slug).unwrap(), resolved);
		}
		let err = OfficialTemplateImage::resolve(&Source::Template {
			name: Slug::parse("unknown-tpl").unwrap(),
		})
		.unwrap_err();
		assert!(err.contains("unknown official template"));
	}

	#[test]
	fn quota_and_spend_cap_pause_writes_without_blocking_reads_or_exports() {
		let usage = CmsUsageReport {
			tenant: Uuid::nil(),
			entry_count: 10,
			media_bytes: 1024,
			api_requests: 50,
			active_editors: 1,
		};
		assert!(
			CmsQuotaLimits::FREE
				.write_pause_reason(&usage, false)
				.is_none()
		);
		let cap_reason = CmsQuotaLimits::FREE
			.write_pause_reason(&usage, true)
			.expect("spend cap pauses writes");
		assert!(cap_reason.contains("reads and exports remain available"));
	}
}
