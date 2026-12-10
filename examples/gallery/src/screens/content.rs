//! Rich Content, Sanitized HTML, Typography & Vector showcase.

use leptoskit::prelude::*;
use leptoskit_native::Role;

use crate::ScreenState;

const SAMPLE_HTML: &str = r#"<h3>Release v0.4 Highlights</h3>
<p><strong>RichText</strong> renders sanitized HTML on the web and automatically extracts clean plain text on native platforms and terminals.</p>
<ul>
  <li>Native <code>&lt;form&gt;</code>, <code>&lt;select&gt;</code>, <code>&lt;input type="number|file|color|date"&gt;</code>.</li>
  <li>Automatic <code>rel="noopener noreferrer"</code> on <a href="https://leptoskit.dev" target="_blank">external links</a>.</li>
  <li>Built-in allow-list sanitizer strips scripts and inline handlers.</li>
</ul>
<script>window.__xss = true;</script>"#;

#[component]
fn RichTextCard() -> Element {
	let badge_path = VectorPath::new(
		PathData::parse(
			"M12 2 L15 9 L22 9 L16.5 13.5 L18.5 21 L12 16.5 L5.5 21 L7.5 13.5 L2 9 L9 9 Z",
		)
		.expect("literal star path is valid"),
	)
	.fill(Color::rgba(79, 70, 229, 255));

	View()
		.class("p-5 bg-white rounded-xl gap-4 border border-slate-200")
		.child(
			View()
				.class("flex-row items-center gap-3")
				.child(
					Vector(ViewBox::new(0.0, 0.0, 24.0, 24.0).expect("valid view box"))
						.path(badge_path)
						.aria_label("Featured")
						.class("size-7"),
				)
				.child(Heading(2, "Sanitized RichText").class("text-lg font-semibold")),
		)
		.child(RichText(SAMPLE_HTML).class("text-sm text-slate-700 leading-relaxed"))
		.child(
			View()
				.class("p-3 rounded-lg bg-slate-50 gap-1")
				.child(Text("Typography scale").class("text-xs font-semibold text-slate-600"))
				.child(Heading(2, "Heading 2 — Section").class("text-xl font-bold"))
				.child(Heading(3, "Heading 3 — Group").class("text-base font-semibold"))
				.child(
					Heading(4, "Heading 4 — Detail").class("text-sm font-medium text-slate-600"),
				),
		)
}

#[component]
fn CoverageTableCard(state: &ScreenState) -> Element {
	let rows = [
		(
			"Form & HiddenInput",
			"<form>, <input type=\"hidden\">",
			"Shipped",
		),
		("Select & Optgroup", "<select>, <optgroup>", "Shipped"),
		(
			"Number / File / Color",
			"<input type=\"number|file|color\">",
			"Shipped",
		),
		("RichText & Link rel", "Sanitized HTML + <a rel>", "Shipped"),
		("Composable UI Kit", "Accordion, Sheet, Dialog", "Shipped"),
	];

	let mut table = View()
		.role(Role::Table)
		.class("w-full border border-slate-200 rounded-lg overflow-hidden")
		.child(
			View()
				.role(Role::Row)
				.class("flex-row bg-slate-50 border-b border-slate-200 px-3 py-2")
				.child(
					Text("Component")
						.role(Role::ColumnHeader)
						.class("flex-1 text-xs font-semibold text-slate-600"),
				)
				.child(
					Text("Web HTML")
						.role(Role::ColumnHeader)
						.class("flex-1 text-xs font-semibold text-slate-600"),
				)
				.child(
					Text("Status")
						.role(Role::ColumnHeader)
						.class("w-20 text-xs font-semibold text-slate-600"),
				),
		);

	for (name, html_el, status) in rows {
		table = table.child(
			View()
				.role(Role::Row)
				.class("flex-row border-b border-slate-100 px-3 py-2 items-center")
				.child(
					Text(name)
						.role(Role::Cell)
						.class("flex-1 text-sm font-medium text-slate-900"),
				)
				.child(
					Text(html_el)
						.role(Role::Cell)
						.class("flex-1 text-xs font-mono text-slate-600"),
				)
				.child(
					Text(status)
						.role(Role::Cell)
						.class("w-20 text-xs font-semibold text-emerald-700"),
				),
		);
	}

	View()
		.class("p-5 bg-white rounded-xl gap-4 border border-slate-200")
		.child(Heading(2, "Component Coverage Matrix").class("text-lg font-semibold"))
		.child(table)
		.child(
			View()
				.class("flex-row flex-wrap items-center justify-between gap-2 pt-2")
				.child(
					Text(format!("Interactive clicks recorded: {}", state.count()))
						.class("text-xs text-slate-600"),
				)
				.child(
					Button("Test interaction")
						.class(
							"px-3 py-1.5 rounded-lg bg-indigo-600 text-white text-xs font-semibold",
						)
						.on_press(state.adjust_count(1)),
				),
		)
}

/// Showcase of `RichText` / `SanitizedHtml`, `Heading` hierarchy, `Vector`
/// graphics, and structured tabular data.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	ScrollView()
		.class("w-full h-full bg-slate-100 text-slate-900")
		.child(
			View()
				.class("px-6 pb-3 bg-white pt-safe-offset-4 gap-1 border-b border-slate-200")
				.child(
					Text("04 / RICH CONTENT & DATA").class("text-xs font-semibold text-indigo-600"),
				)
				.child(
					Heading(1, "RichText, Vectors & Tables")
						.class("text-2xl font-bold text-slate-900"),
				)
				.child(
					Text(
						"Sanitized HTML fragments, crisp vector paths, and accessible tabular views.",
					)
					.class("text-sm text-slate-600"),
				),
		)
		.child(
			View()
				.class("p-6 gap-5 pb-safe-offset-4 grid grid-cols-1 lg:grid-cols-2")
				.child(RichTextCard())
				.child(CoverageTableCard(state)),
		)
}
