//! Official LeptosKit CMS templates (`blog`, `docs`, `changelog`, `landing`,
//! `portfolio`), `[cms.sites.<name>]` subdomain/domain/path router, canonical
//! SEO + feeds, Canvist `OpenGraph` cards, and ejectable project scaffolding.

#![forbid(unsafe_code)]

pub mod catalog;
pub mod eject;
pub mod render;
pub mod router;
pub mod seo;

pub use catalog::AuthorProfile;
pub use catalog::BlogPost;
pub use catalog::ChangelogEntry;
pub use catalog::DocPage;
pub use catalog::LandingSection;
pub use catalog::PortfolioProject;
pub use catalog::SiteThemeTokens;
pub use catalog::TemplateKind;
pub use catalog::TemplateReleaseRef;
pub use eject::eject_template_project;
pub use render::render_blog_index;
pub use render::render_blog_post;
pub use render::render_changelog_feed;
pub use render::render_docs_page;
pub use render::render_landing_page;
pub use render::render_portfolio_grid;
pub use router::RouteResolution;
pub use router::SiteRenderTarget;
pub use router::SiteRouteMatch;
pub use router::SiteRouteRule;
pub use router::SiteRouter;
pub use seo::CanonicalHead;
pub use seo::CanonicalHeadInput;
pub use seo::render_atom_xml;
pub use seo::render_json_feed;
pub use seo::render_post_og_png;
pub use seo::render_post_og_svg;
pub use seo::render_robots_txt;
