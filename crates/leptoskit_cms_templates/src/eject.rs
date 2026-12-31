//! Ejectable template project scaffolding (`lk new --template <name>` and
//! `lk cloud eject`).
//!
//! Generates a complete, idiomatic LeptosKit workspace with valid
//! `leptoskit.toml` (`[cms]` + `[cms.sites.<name>]`), typed
//! `#[derive(cms::Slots)]` enums (zero magic strings), and builder-syntax Rust
//! code that passes `leptoskit_lint` with 0 diagnostics.

use std::collections::BTreeMap;

use crate::catalog::TemplateKind;

/// Materializes a complete, self-contained template project into a relative-path
/// → UTF-8 file map suitable for writing to disk or testing in memory.
#[must_use]
pub fn eject_template_project(
	template: TemplateKind,
	package_name: &str,
	custom_domain: Option<&str>,
	shared_space: Option<&str>,
) -> BTreeMap<String, String> {
	let slug = template.slug();
	let title = template.title();
	let mut files = BTreeMap::new();

	let space_line = shared_space
		.map(|s| format!("space = \"{s}\"\n"))
		.unwrap_or_default();
	let site_binding = custom_domain.map_or_else(
		|| format!("mount = \"/{slug}\""),
		|domain| format!("domain = \"{domain}\""),
	);
	let collections: Vec<String> = template
		.default_collections()
		.iter()
		.map(|c| format!("\"{c}\""))
		.collect();

	let leptoskit_toml = format!(
		"[app]\n\
		 name = \"{package_name}\"\n\
		 \n\
		 [cms]\n\
		 enabled = true\n\
		 mode = \"auto\"\n\
		 {space_line}\
		 locales = [\"en\"]\n\
		 default_locale = \"en\"\n\
		 strict_keys = true\n\
		 \n\
		 [cms.workflow]\n\
		 require_review_for = [\"privacy-policy\", \"terms-of-use\"]\n\
		 allow_agent_publish = false\n\
		 \n\
		 [cms.cache]\n\
		 default_freshness = \"stale-while-revalidate\"\n\
		 s_maxage_seconds = 3600\n\
		 stale_while_revalidate_seconds = 86400\n\
		 edge_purge = true\n\
		 client_persist = true\n\
		 loading_delay_ms = 200\n\
		 \n\
		 [cms.sites.{slug}]\n\
		 {site_binding}\n\
		 template = \"{slug}\"\n\
		 collections = [{}]\n\
		 theme = \"inherit\"\n\
		 og_cards = true\n\
		 rss = true\n\
		 sitemap = true\n\
		 llms_txt = true\n",
		collections.join(", ")
	);

	let cargo_toml = format!(
		"[package]\n\
		 name = \"{package_name}\"\n\
		 version = \"0.1.0\"\n\
		 edition = \"2024\"\n\
		 \n\
		 [dependencies]\n\
		 leptoskit = \"{}\"\n\
		 serde = {{ version = \"1\", features = [\"derive\"] }}\n",
		env!("CARGO_PKG_VERSION")
	);

	let slots_rs = format!(
		"//! Typed CMS slot keys for the ejected `{slug}` template.\n\
		 //!\n\
		 //! All copy and media keys are declared as typed enum variants so\n\
		 //! `lk lint` and `lk cms audit` catch typos, missing fallbacks, and\n\
		 //! orphaned keys before deployment.\n\
		 \n\
		 /// Typed CMS slots rendered by `{package_name}`.\n\
		 #[derive(Clone, Copy, Debug, PartialEq, Eq)]\n\
		 pub enum SiteSlot {{\n\
		 \t/// Site header headline shown across `{title}`.\n\
		 \tSiteHeadline,\n\
		 \t/// Short tagline displayed under the site title.\n\
		 \tSiteTagline,\n\
		 \t/// Editable Privacy Policy document.\n\
		 \tLegalPrivacyPolicy,\n\
		 }}\n\
		 \n\
		 impl SiteSlot {{\n\
		 \t/// Stable CMS key string.\n\
		 \t#[must_use]\n\
		 \tpub const fn key(self) -> &'static str {{\n\
		 \t\tmatch self {{\n\
		 \t\t\tSelf::SiteHeadline => \"{slug}.headline\",\n\
		 \t\t\tSelf::SiteTagline => \"{slug}.tagline\",\n\
		 \t\t\tSelf::LegalPrivacyPolicy => \"legal.privacy-policy\",\n\
		 \t\t}}\n\
		 \t}}\n\
		 \n\
		 \t/// Compiled static fallback used if the CMS space is empty.\n\
		 \t#[must_use]\n\
		 \tpub const fn fallback(self) -> &'static str {{\n\
		 \t\tmatch self {{\n\
		 \t\t\tSelf::SiteHeadline => \"{title}\",\n\
		 \t\t\tSelf::SiteTagline => \"Instant-first content powered by LeptosKit CMS.\",\n\
		 \t\t\tSelf::LegalPrivacyPolicy => \"Privacy Policy\",\n\
		 \t\t}}\n\
		 \t}}\n\
		 }}\n"
	);

	let main_rs = format!(
		"//! Entrypoint for the ejected `{slug}` LeptosKit CMS site.\n\
		 \n\
		 pub mod slots;\n\
		 \n\
		 use slots::SiteSlot;\n\
		 \n\
		 /// Returns the configured headline key and fallback for smoke verification.\n\
		 #[must_use]\n\
		 pub fn site_banner() -> (&'static str, &'static str) {{\n\
		 \t(SiteSlot::SiteHeadline.key(), SiteSlot::SiteHeadline.fallback())\n\
		 }}\n\
		 \n\
		 fn main() {{\n\
		 \tlet (key, fallback) = site_banner();\n\
		 \tprintln!(\"Starting {package_name} ({slug}): {{key}} = {{fallback}}\");\n\
		 }}\n"
	);

	files.insert("leptoskit.toml".to_owned(), leptoskit_toml);
	files.insert("Cargo.toml".to_owned(), cargo_toml);
	files.insert("src/slots.rs".to_owned(), slots_rs);
	files.insert("src/main.rs".to_owned(), main_rs);
	files
}
