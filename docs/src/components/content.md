# Rich content and data

Documentation excerpts, changelog entries, vector icons, and data tables all belong inside the same component tree without dropping down to platform-specific escapes.

## Live interactive studio

Inspect sanitized `RichText` (with `<script>` tags stripped automatically), `Heading` levels, a crisp `Vector` badge, and an accessible `Role::Table` coverage matrix running live in WebAssembly.

<Gallery>
	<Play app="gallery" start="?screen=content" title="Rich content studio" description="The Rich Content and Data studio with a Vector icon, sanitized RichText HTML fragment, Heading typography scale, and accessible Component Coverage Matrix table." width="1200" height="800">Sanitized HTML on the web with automatic plain-text extraction on native and terminal, vector drawings, and accessible tables. Press **Test interaction**.</Play>
</Gallery>

## Sanitized HTML (`RichText` / `SanitizedHtml`)

`Text` always escapes its contents. When you need to render already-formatted HTML such as release notes or Markdown output, use `RichText(html)` (also aliased as `SanitizedHtml(html)`).

```rust
use leptoskit::prelude::*;

const CHANGELOG_HTML: &str = r#"<h3>Release Highlights</h3>
<p><strong>RichText</strong> keeps safe markup and strips unsafe tags.</p>
<ul>
  <li>Allows headings, paragraphs, lists, tables, code, and safe links.</li>
  <li>Strips <code>&lt;script&gt;</code>, <code>&lt;iframe&gt;</code>, and <code>on*</code> handlers.</li>
</ul>
<script>alert("stripped")</script>"#;

#[component]
pub fn ReleaseNotes() -> Element {
	View()
		.class("gap-3 p-5 bg-white rounded-xl border border-slate-200")
		.child(Heading(2, "What's new").class("text-xl font-bold"))
		.child(RichText(CHANGELOG_HTML).class("text-sm text-slate-700 leading-relaxed"))
}
```

- **Web (SSR & CSR):** `RichText` runs the built-in allow-list HTML sanitizer (`sanitize_html`) and emits the cleaned HTML fragment directly into the DOM (`<div data-lk-rich-text="true">`). External `<a target="_blank">` links receive `rel="noopener noreferrer"` automatically, and `javascript:` / `vbscript:` / unsafe `data:` URLs are removed.
- **macOS, iOS, Android, Linux, Windows, and Terminal:** `RichText` extracts a clean, entity-decoded plain-text fallback with line breaks preserved at block boundaries so every native platform and terminal renders readable copy with proper intrinsic text measurement.
- **HarmonyOS (experimental) & Watch surfaces (experimental):** Render the same plain-text fallback where text widgets are supported.

## Vectors, tables, and virtualized lists

- **`Vector(view_box)`** draws SVG path data and imported SVG files as inline `<svg>` on the web and native vector layers on macOS, iOS, Android, Linux, and Windows (and a placeholder in the terminal). See [Vector drawings](../reference/components.md#vector-drawings).
- **`leptoskit_table`** builds sortable, searchable, paginated data tables over shared elements. See [Tables](../guide/18-tables.md).
- **`leptoskit_virtual`** renders only the visible rows of large lists and grids on every platform. See [Virtualized lists](../guide/17-virtualized-lists.md).
