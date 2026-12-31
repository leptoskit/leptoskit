# `leptoskit_email`

<!-- {=crateBadges|replace:"CRATE_NAME":"leptoskit_email"} -->

<p align="center">
  <a href="https://crates.io/crates/leptoskit_email"><img alt="crates.io" src="https://img.shields.io/crates/v/leptoskit_email.svg"></a>
  <a href="https://docs.rs/leptoskit_email"><img alt="docs.rs" src="https://docs.rs/leptoskit_email/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/leptoskit/leptoskit/actions/workflows/ci.yml/badge.svg"></a>
  <a href="https://github.com/leptoskit/leptoskit/blob/main/Cargo.toml"><img alt="MSRV" src="https://img.shields.io/badge/MSRV-1.95.0-blue.svg"></a>
  <a href="https://opensource.org/license/unlicense"><img alt="License: Unlicense" src="https://img.shields.io/badge/license-Unlicense-blue.svg"></a>
</p>

<!-- {/crateBadges} -->

<!-- {=emailSummary} -->

Responsive, cross-client transactional HTML email components (`Html`, `Head`, `Preview`, `Body`, `Container`, `Section`, `Row`, `Column`, `Heading`, `Text`, `Button`, `Link`, `Img`, `Markdown`, `Badge`, `Callout`) with pixel-based Tailwind utilities and automatic plain-text fallback rendering, and the emails most apps send (a sign-in code or link, a welcome, an invitation, a security notice, a reminder, a receipt) laid out in a `Brand` you describe once.

<!-- {/emailSummary} -->

## What it provides

- **Layout & document components**: `Html`, `Head`, `Font`, `Style`, `Preview`, `Body`, `Container`, `Section`, `Row`, `Column`
- **Content components**: `Heading`, `Text`, `Button`, `Link`, `Img`, `Hr`, `CodeInline`, `CodeBlock`, `Markdown`, `Badge`, `Callout`, `Span`, `Strong`, `Em`, `Br`, `RawHtml`
- **Pixel-based Tailwind CSS inliner**: `.class("...")` compiles static Tailwind utilities directly into inline `style="..."` declarations (converting spacing and type sizes to pixels for Outlook compatibility) and emits deduplicated `@media` rules into `<head>` for `dark:`, `sm:`, `md:`, `max-sm:`, and `hover:` variants.
- **Cross-client email hardening**:
  - XHTML 1.0 Transitional DOCTYPE and Outlook VML/Office XML namespaces with 96 DPI scaling
  - Yahoo/AOL `<body>` style mirroring onto an inner presentation table
  - Outlook/Klaviyo `padding*` splitting onto `<td>` for `Container` and `Section`
  - Outlook MSO ghost-table width constraints for `Container`
  - Bulletproof `Button` padding with MSO `mso-font-width` and `mso-text-raise` hair-space spacers
  - Hidden `Preview` preheader padded with spam-filter-safe zero-width characters
- **Your brand, once**: `Brand::new("Harbor", Color::hex(0x1f5f8b))` gives light and dark colors, readable buttons, a header and a footer. `brand.email(subject)` lays out content of your own in it.
- **Templates**: `OneTimeCode`, `ActionLink`, `Welcome`, `Invitation`, `SecurityNotice`, `Reminder` and `Receipt`, each a small struct that renders to a subject, HTML and plain text. Every word can be replaced.
- **A gallery**: `gallery(&brand)` is one page with every template in light and dark. `cargo run -p leptoskit_email --example gallery -- target/emails` writes it for two example brands.
- **Automatic plain-text fallback**: `render(&email)` produces both `html` and `text` from one component tree.
