---
"leptoskit": minor
"leptoskit_auth": minor
"leptoskit_cloud": minor
"leptoskit_email": minor
---

# Responsive HTML emails with `leptoskit_email` and branded LeptosKit Cloud templates

Adds a new `leptoskit_email` crate (re-exported as `leptoskit::email` behind the `email` feature) modeled on React Email for building responsive, cross-client HTML emails with automatic plain-text fallbacks:

- **Components**: `Html`, `Head`, `Font`, `Style`, `Preview`, `Body`, `Container`, `Section`, `Row`, `Column`, `Heading`, `Text`, `Button`, `Link`, `Img`, `Hr`, `CodeInline`, `CodeBlock`, `Markdown`, `Badge`, `Callout`, `Span`, `Strong`, `Em`, `Br`, and `RawHtml`.
- **Pixel-based Tailwind CSS inlining**: static utilities compile directly into inline `style` attributes in pixels for Outlook compatibility, while `dark:`, `sm:`, `md:`, `max-sm:`, and `hover:` variants emit deduplicated stylesheet rules in `<head>`.
- **Cross-client hardening**: XHTML 1.0 Transitional DOCTYPE, Outlook VML/Office XML 96 DPI scaling, MSO ghost-table container widths, MSO hair-space button padding, Yahoo/AOL body table wrapping, Outlook/Klaviyo `<td>` padding splitting, and spam-filter-safe inbox preheader padding.
- **HTML + plain-text delivery in `leptoskit_auth`**: `Mail` now carries an optional `html` body; `SmtpMailer` sends RFC 2046 `multipart/alternative` messages (`text/plain` fallback + `text/html`), `WebhookMailer` includes `"html"` in its signed JSON payload, and `AuthBuilder::email_renderer` lets apps customize templates (defaulting to `DefaultEmailRenderer`).
- **Branded LeptosKit Cloud emails**: sign-in verification codes, organization invitations, and account security notifications sent from LeptosKit Cloud now use `leptoskit_email` in the cloud console's paper-and-ink palette with dark mode support, mobile responsiveness, and plain-text fallbacks.
