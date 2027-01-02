# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.6.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.6.0) (2027-01-02)

### Features

#### Describe your brand once and get finished emails

_Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1820](https://github.com/leptoskit/leptoskit/pull/1820)

`Brand::new("Harbor", Color::hex(0x1f5f8b))` is enough for an email that looks like your app: light and dark colors, text that is readable on any button color, a line round a button too pale to show on the card, a header with your name or logo, and a footer. `brand.email("Your export is ready")` lays out your own content in it, with parts such as `brand.heading`, `brand.button` and `brand.details`.

What people typed is escaped and stays on one line, and a web address in it isn't made into a link. Email addresses are left whole for people to copy, so a mail app may still link those, or a phone number. `WebUrl` takes only `http` and `https`. `Message::problems` says when Gmail would cut an email short.

`ThemedImg` shows one picture on a light page and another on a dark one.

- **See every email in your brand on one page.** `leptoskit::email::gallery(&brand)` returns a web page with every template in your brand, light and dark, and with pictures off. The new guide, "Send emails that look like your app", starts from an app without any. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1823](https://github.com/leptoskit/leptoskit/pull/1823)
- **Emails every app sends, ready to use.** `leptoskit::email::templates` has a one-time code, a link to sign in or confirm an address, a welcome, an invitation, a security notice, a reminder, and a receipt or invoice with its lines. Fill in a small struct, call `.render(&brand)`, and send the subject, HTML and plain text it returns. `.words(&brand)` has the English words, to replace any of them or translate them all. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1821](https://github.com/leptoskit/leptoskit/pull/1821)

## [0.5.2](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.2) (2026-12-27)

### Features

- **Style link underlines and solid shadows in emails.** Email classes accept a colour for a link's underline (`decoration-[#fb6a50]`), its distance from the words (`underline-offset-[4px]`), and a box shadow (`shadow-[4px_4px_0_#2a1a40]`). An email client that doesn't draw one of them leaves it out and shows the rest. _Owner:_ [@ifiokjr](https://github.com/ifiokjr) · _Review:_ [PR #1542](https://github.com/leptoskit/leptoskit/pull/1542)

## [0.5.1](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.1) (2026-12-14)

### Changed

- **No package-specific changes were recorded; `leptoskit_email` was updated to 0.5.1 as part of group `release`.**

## [0.5.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.5.0) (2026-12-12)

### Changed

#### No package-specific changes were recorded; `leptoskit_email` was updated to 0.5.0 as part of group `release`.

## [0.4.0](https://github.com/leptoskit/leptoskit/releases/tag/v0.4.0) (2026-12-02)

### Features

#### Responsive HTML emails with `leptoskit_email`

_Owner:_ Ifiok Jr. · _Introduced in:_ [a1483bc](https://github.com/leptoskit/leptoskit/commit/a1483bc734b5615aa5f878d221eeb9d7989959ea)

Adds a new `leptoskit_email` crate (re-exported as `leptoskit::email` behind the `email` feature) modeled on React Email for building responsive, cross-client HTML emails with automatic plain-text fallbacks:

- **Components**: `Html`, `Head`, `Font`, `Style`, `Preview`, `Body`, `Container`, `Section`, `Row`, `Column`, `Heading`, `Text`, `Button`, `Link`, `Img`, `Hr`, `CodeInline`, `CodeBlock`, `Markdown`, `Badge`, `Callout`, `Span`, `Strong`, `Em`, `Br`, and `RawHtml`.
- **Pixel-based Tailwind CSS inlining**: static utilities compile directly into inline `style` attributes in pixels for Outlook compatibility, while `dark:`, `sm:`, `md:`, `max-sm:`, and `hover:` variants emit deduplicated stylesheet rules in `<head>`.
- **Cross-client hardening**: XHTML 1.0 Transitional DOCTYPE, Outlook VML/Office XML 96 DPI scaling, MSO ghost-table container widths, MSO hair-space button padding, Yahoo/AOL body table wrapping, Outlook/Klaviyo `<td>` padding splitting, and spam-filter-safe inbox preheader padding.
- **HTML + plain-text delivery in `leptoskit_auth`**: `Mail` now carries an optional `html` body; `SmtpMailer` sends RFC 2046 `multipart/alternative` messages (`text/plain` fallback + `text/html`), `WebhookMailer` includes `"html"` in its signed JSON payload, and `AuthBuilder::email_renderer` lets apps customize templates (defaulting to `DefaultEmailRenderer`).
- **Branded LeptosKit Cloud emails**: sign-in verification codes, organization invitations, and account security notifications sent from LeptosKit Cloud now use `leptoskit_email` in the cloud console's paper-and-ink palette with dark mode support, mobile responsiveness, and plain-text fallbacks.
