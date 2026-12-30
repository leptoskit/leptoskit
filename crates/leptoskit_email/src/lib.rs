//! <!-- {=emailSummary|trim|linePrefix:"//! ":true} -->
//!
//! Responsive, cross-client transactional HTML email components (`Html`, `Head`, `Preview`,
//! `Body`, `Container`, `Section`, `Row`, `Column`, `Heading`, `Text`, `Button`, `Link`,
//! `Img`, `Markdown`, `Badge`, `Callout`) with pixel-based Tailwind utilities and automatic
//! plain-text fallback rendering, and the emails most apps send (a sign-in code or link, a
//! welcome, an invitation, a security notice, a reminder, a receipt) laid out in a `Brand`
//! you describe once.
//!
//! <!-- {/emailSummary} -->
//!
//! Responsive, cross-client HTML email components and plain-text rendering for
//! leptoskit.
//!
//! `leptoskit_email` is a Rust counterpart to
//! [React Email](https://react.email): write transactional emails with
//! leptoskit-style builder components ([`Html`], [`Head`], [`Preview`],
//! [`Body`], [`Container`], [`Section`], [`Row`], [`Column`], [`Heading`],
//! [`Text`], [`Button`], [`Link`], [`Img`], [`Hr`], [`CodeInline`],
//! [`CodeBlock`], [`Markdown`], [`Font`], [`Badge`], [`Callout`]) and built-in
//! pixel-based Tailwind utility classes, then call [`render`] to produce both
//! an Outlook/Gmail/Apple Mail–safe HTML document and a clean plain-text
//! fallback.
//!
//! ```
//! use leptoskit_email::prelude::*;
//!
//! let email = Html()
//! 	.child(Head().title("Welcome"))
//! 	.child(Preview("Confirm your account to get started."))
//! 	.child(
//! 		Body()
//! 			.class("bg-[#faf6f0] font-sans text-[#16111f] py-8 px-4")
//! 			.child(
//! 				Container()
//! 					.class("max-w-[560px] bg-[#fffdf8] rounded-xl border border-[#e8e0d4] p-8")
//! 					.child(Heading("Welcome aboard").class("text-2xl font-semibold m-0"))
//! 					.child(Text("Click below to confirm your address."))
//! 					.child(
//! 						Button("Confirm email", "https://example.com/confirm").class(
//! 							"bg-[#16111f] text-[#faf6f0] px-5 py-3 rounded-lg text-sm \
//! 							 font-semibold",
//! 						),
//! 					),
//! 			),
//! 	);
//!
//! let rendered = render(&email);
//! assert!(rendered.html.starts_with("<!DOCTYPE html"));
//! assert!(rendered.html.contains("<!--[if mso]>"));
//! assert!(
//! 	rendered
//! 		.text
//! 		.contains("Confirm email: https://example.com/confirm")
//! );
//! ```

pub mod brand;
pub mod branded;
pub mod check;
mod clean;
pub mod color;
pub mod components;
pub mod escape;
pub mod gallery;
pub mod markdown;
pub mod node;
pub mod render;
pub mod style;
pub mod tailwind;
pub mod templates;
pub mod text;
pub mod web_url;
pub mod wrap;

pub use brand::Brand;
pub use brand::BrandWords;
pub use brand::Logo;
pub use brand::Palette;
pub use brand::Shape;
pub use branded::BrandedEmail;
pub use branded::Detail;
pub use branded::Message;
pub use check::Problem;
pub use check::check;
pub use color::Color;
pub use color::NotAColor;
pub use components::Badge;
pub use components::Body;
pub use components::Br;
pub use components::Button;
pub use components::Callout;
pub use components::CodeBlock;
pub use components::CodeInline;
pub use components::Column;
pub use components::Container;
pub use components::Em;
pub use components::Font;
pub use components::FontFormat;
pub use components::Fragment;
pub use components::Head;
pub use components::Heading;
pub use components::HeadingLevel;
pub use components::Hr;
pub use components::Html;
pub use components::Img;
pub use components::Link;
pub use components::Markdown;
pub use components::Preview;
pub use components::RawHtml;
pub use components::Row;
pub use components::Section;
pub use components::Span;
pub use components::Strong;
pub use components::Style;
pub use components::Text;
pub use components::ThemedImg;
pub use components::WebFont;
pub use components::code_block_numbered;
pub use gallery::gallery;
pub use node::Element;
pub use node::ElementKind;
pub use node::IntoNode;
pub use node::Node;
pub use node::PlainTextMode;
pub use render::DOCTYPE;
pub use style::StyleMap;
pub use web_url::NotAWebUrl;
pub use web_url::WebUrl;

/// Commonly used email components and render functions.
pub mod prelude {
	pub use crate::Badge;
	pub use crate::Body;
	pub use crate::Br;
	pub use crate::Button;
	pub use crate::Callout;
	pub use crate::CodeBlock;
	pub use crate::CodeInline;
	pub use crate::Column;
	pub use crate::Container;
	pub use crate::Element;
	pub use crate::Em;
	pub use crate::Font;
	pub use crate::FontFormat;
	pub use crate::Fragment;
	pub use crate::Head;
	pub use crate::Heading;
	pub use crate::HeadingLevel;
	pub use crate::Hr;
	pub use crate::Html;
	pub use crate::Img;
	pub use crate::IntoNode;
	pub use crate::Link;
	pub use crate::Markdown;
	pub use crate::Node;
	pub use crate::Preview;
	pub use crate::RawHtml;
	pub use crate::RenderedEmail;
	pub use crate::Row;
	pub use crate::Section;
	pub use crate::Span;
	pub use crate::Strong;
	pub use crate::Style;
	pub use crate::Text;
	pub use crate::ThemedImg;
	pub use crate::WebFont;
	pub use crate::render;
	pub use crate::render_html;
	pub use crate::render_pretty;
	pub use crate::render_text;
}

/// The rendered HTML document and plain-text fallback of an email.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenderedEmail {
	/// Cross-client HTML email body (`text/html`).
	pub html: String,
	/// Plain-text fallback (`text/plain`).
	pub text: String,
}

/// Renders `email` into both HTML and plain text.
#[must_use]
pub fn render(email: &Element) -> RenderedEmail {
	let node = Node::Element(email.clone());
	RenderedEmail {
		html: render::render_html(&node),
		text: text::render_text(&node),
	}
}

/// Renders `email` into a compact, cross-client HTML string.
#[must_use]
pub fn render_html(email: &Element) -> String {
	render::render_html(&Node::Element(email.clone()))
}

/// Renders `email` into an indented, human-readable HTML string.
#[must_use]
pub fn render_pretty(email: &Element) -> String {
	render::render_pretty(&Node::Element(email.clone()))
}

/// Renders `email` into a plain-text fallback string.
#[must_use]
pub fn render_text(email: &Element) -> String {
	text::render_text(&Node::Element(email.clone()))
}
