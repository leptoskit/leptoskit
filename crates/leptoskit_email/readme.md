# `leptoskit_email`

Responsive, cross-client HTML email components and plain-text fallback rendering for leptoskit, modeled on [React Email](https://react.email).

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
- **Automatic plain-text fallback**: `render(&email)` produces both `html` and `text` from one component tree.
