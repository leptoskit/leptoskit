//! `[cms.sites.<name>]` host-based (`subdomain` / `domain`) and path-based
//! (`mount = "/blog"`) router with 301 redirect integration and canonical origin
//! resolution.

use leptoskit_cms::RedirectTable;
use leptoskit_config::CmsConfig;
use serde::Deserialize;
use serde::Serialize;

use crate::catalog::TemplateKind;

/// How an attached `[cms.sites.<name>]` renders its pages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SiteRenderTarget {
	/// Built-in official template (`blog`, `docs`, `changelog`, `landing`, `portfolio`).
	BuiltInTemplate { template: TemplateKind },
	/// External HTTPS template repository URL.
	ExternalTemplate { url: String },
	/// Custom Rust workspace frontend crate declared under `[frontends]`.
	WorkspaceFrontend { frontend: String },
}

/// One compiled routing rule built from `[cms.sites.<name>]`.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "independent site feature switches copied from [cms.sites.<name>]"
)]
pub struct SiteRouteRule {
	pub site_name: String,
	pub host: Option<String>,
	pub mount_prefix: Option<String>,
	pub canonical_origin: String,
	pub target: SiteRenderTarget,
	pub og_cards: bool,
	pub rss: bool,
	pub sitemap: bool,
	pub llms_txt: bool,
}

/// Resolution result for an incoming `(host, path)` request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteResolution {
	/// Matches a permanent `301` redirect registered in [`RedirectTable`].
	Redirect301 { location: String },
	/// Matches one attached `[cms.sites.<name>]`.
	Site(SiteRouteMatch),
	/// Not claimed by any attached CMS site; fall through to the main app router.
	Fallthrough,
}

/// Matched CMS site route with normalized subpath and canonical SEO context.
#[derive(Clone, Debug, PartialEq, Eq)]
#[expect(
	clippy::struct_excessive_bools,
	reason = "independent site feature switches plus host noindex flag"
)]
pub struct SiteRouteMatch {
	pub site_name: String,
	pub subpath: String,
	pub canonical_origin: String,
	pub noindex_host: bool,
	pub target: SiteRenderTarget,
	pub og_cards: bool,
	pub rss: bool,
	pub sitemap: bool,
	pub llms_txt: bool,
}

/// Deterministic router matching incoming HTTP `(host, path)` requests against
/// `[cms.sites.*]` and a [`RedirectTable`].
#[derive(Clone, Debug, Default)]
pub struct SiteRouter {
	rules: Vec<SiteRouteRule>,
	redirects: RedirectTable,
}

impl SiteRouter {
	/// Compiles all `[cms.sites.<name>]` declarations in `cms` into routing rules.
	///
	/// - `subdomain = "blog"` resolves to `blog.<primary_domain>` when
	///   `primary_domain` is configured, otherwise `blog.<fallback_apps_domain>`.
	/// - `domain = "blog.example.com"` binds directly to that hostname.
	/// - `mount = "/blog"` binds to the path prefix on the primary app host.
	#[must_use]
	pub fn from_config(
		cms: &CmsConfig,
		primary_domain: Option<&str>,
		fallback_apps_domain: &str,
		redirects: RedirectTable,
	) -> Self {
		let primary_clean = primary_domain.map(|d| d.trim().to_ascii_lowercase());
		let fallback_clean = fallback_apps_domain.trim().to_ascii_lowercase();
		let mut rules = Vec::new();

		for (site_name, site) in &cms.sites {
			let target = if let Some(frontend) = &site.frontend {
				SiteRenderTarget::WorkspaceFrontend {
					frontend: frontend.clone(),
				}
			} else if let Some(tpl) = &site.template {
				if let Some(kind) = TemplateKind::from_slug(tpl) {
					SiteRenderTarget::BuiltInTemplate { template: kind }
				} else {
					SiteRenderTarget::ExternalTemplate { url: tpl.clone() }
				}
			} else {
				SiteRenderTarget::BuiltInTemplate {
					template: TemplateKind::Blog,
				}
			};

			let (host, mount_prefix, canonical_origin) = if let Some(domain) = &site.domain {
				let h = domain.trim().to_ascii_lowercase();
				(Some(h.clone()), None, format!("https://{h}"))
			} else if let Some(sub) = &site.subdomain {
				let base = primary_clean.as_deref().unwrap_or(fallback_clean.as_str());
				let h = format!("{}.{base}", sub.trim().to_ascii_lowercase());
				(Some(h.clone()), None, format!("https://{h}"))
			} else if let Some(mount) = &site.mount {
				let base = primary_clean.as_deref().unwrap_or(fallback_clean.as_str());
				let norm = mount.trim_end_matches('/').to_owned();
				(None, Some(norm), format!("https://{base}"))
			} else {
				continue;
			};

			rules.push(SiteRouteRule {
				site_name: site_name.clone(),
				host,
				mount_prefix,
				canonical_origin,
				target,
				og_cards: site.og_cards,
				rss: site.rss,
				sitemap: site.sitemap,
				llms_txt: site.llms_txt,
			});
		}

		Self { rules, redirects }
	}

	/// Returns all compiled site routing rules.
	#[must_use]
	pub fn rules(&self) -> &[SiteRouteRule] {
		&self.rules
	}

	/// Resolves an incoming `(host, path)` request.
	#[must_use]
	pub fn resolve(&self, host: &str, path: &str) -> RouteResolution {
		if let Some(target) = self.redirects.resolve(path) {
			return RouteResolution::Redirect301 {
				location: target.to_owned(),
			};
		}

		let clean_host = host
			.trim()
			.split(':')
			.next()
			.unwrap_or("")
			.to_ascii_lowercase();
		let noindex_host = clean_host.ends_with(".leptoskit.app") || clean_host == "localhost";

		// 1. Host-bound (`subdomain` / `domain`) matches take precedence.
		for rule in &self.rules {
			if let Some(rule_host) = &rule.host
				&& *rule_host == clean_host
			{
				let subpath = if path.is_empty() {
					"/".to_owned()
				} else {
					path.to_owned()
				};
				return RouteResolution::Site(SiteRouteMatch {
					site_name: rule.site_name.clone(),
					subpath,
					canonical_origin: rule.canonical_origin.clone(),
					noindex_host,
					target: rule.target.clone(),
					og_cards: rule.og_cards,
					rss: rule.rss,
					sitemap: rule.sitemap,
					llms_txt: rule.llms_txt,
				});
			}
		}

		// 2. Path-mounted (`mount = "/blog"`) rules match on the main origin.
		for rule in &self.rules {
			if let Some(prefix) = &rule.mount_prefix {
				if path == prefix {
					return RouteResolution::Site(SiteRouteMatch {
						site_name: rule.site_name.clone(),
						subpath: "/".to_owned(),
						canonical_origin: rule.canonical_origin.clone(),
						noindex_host,
						target: rule.target.clone(),
						og_cards: rule.og_cards,
						rss: rule.rss,
						sitemap: rule.sitemap,
						llms_txt: rule.llms_txt,
					});
				}
				if let Some(rest) = path.strip_prefix(prefix)
					&& rest.starts_with('/')
				{
					return RouteResolution::Site(SiteRouteMatch {
						site_name: rule.site_name.clone(),
						subpath: rest.to_owned(),
						canonical_origin: rule.canonical_origin.clone(),
						noindex_host,
						target: rule.target.clone(),
						og_cards: rule.og_cards,
						rss: rule.rss,
						sitemap: rule.sitemap,
						llms_txt: rule.llms_txt,
					});
				}
			}
		}

		RouteResolution::Fallthrough
	}
}
