//! Rich Content, Sanitized HTML, Typography & Vector showcase.

use leptoskit::prelude::*;
use leptoskit_native::Role;

use super::components::ACTION;
use super::components::CARD;
use super::components::GRID;
use super::components::StudioFrame;
use super::components::StudioHeader;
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
		.class(CARD)
		.child(
			View()
				.class("flex-row items-center gap-2")
				.child(
					Vector(ViewBox::new(0.0, 0.0, 24.0, 24.0).expect("valid view box"))
						.path(badge_path)
						.aria_label("Featured")
						.class("size-7"),
				)
				.child(
					Heading(2, "Sanitized RichText")
						.class("flex-1 min-w-0 text-xl font-bold text-slate-900"),
				),
		)
		.child(RichText(SAMPLE_HTML).class("text-[15px] text-slate-800 leading-relaxed"))
		.child(
			View()
				.class("p-4 rounded-lg bg-indigo-50 gap-3")
				.child(Text("Typography scale").class("text-sm font-semibold text-indigo-800"))
				.child(
					Heading(2, "Heading 2 — Section").class("text-2xl font-bold text-indigo-950"),
				)
				.child(
					Heading(3, "Heading 3 — Group").class("text-lg font-semibold text-indigo-900"),
				)
				.child(
					Heading(4, "Heading 4 — Detail").class("text-sm font-medium text-slate-700"),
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
		.id("gallery-coverage")
		.role(Role::Table)
		.class("w-full border border-slate-200 rounded-lg overflow-hidden")
		.child(
			View()
				.role(Role::Row)
				.class("flex-row gap-2 bg-slate-800 px-2 lg:px-3 py-3")
				.child(
					Text("Component")
						.role(Role::ColumnHeader)
						.class("flex-1 min-w-0 text-xs font-semibold text-white"),
				)
				.child(
					Text("Web HTML")
						.role(Role::ColumnHeader)
						.class("flex-1 min-w-0 text-xs font-semibold text-white"),
				)
				.child(
					Text("Status")
						.role(Role::ColumnHeader)
						.class("w-14 lg:w-20 text-xs font-semibold text-white"),
				),
		);

	for (name, html_el, status) in rows {
		table = table.child(
			View()
				.role(Role::Row)
				.class("flex-row gap-2 border-b border-slate-200 px-2 lg:px-3 py-3 items-center")
				.child(
					Text(name)
						.role(Role::Cell)
						.class("flex-1 min-w-0 text-sm font-medium text-slate-900"),
				)
				.child(
					Text(html_el)
						.role(Role::Cell)
						.class("flex-1 min-w-0 text-xs font-mono text-slate-700"),
				)
				.child(
					Text(status)
						.role(Role::Cell)
						.class("w-14 lg:w-20 text-xs font-bold text-emerald-800"),
				),
		);
	}

	View()
		.class(CARD)
		.child(Heading(2, "Component coverage").class("text-xl font-bold text-slate-900"))
		.child(table)
		.child(
			View()
				.class(
					"flex-row flex-wrap items-center justify-between gap-3 p-3 bg-slate-50 rounded-lg",
				)
				.child(
					Text(format!("Interactive clicks recorded: {}", state.count()))
						.class("text-sm font-medium text-slate-700"),
				)
				.child(
					Button("Test interaction")
						.class(ACTION)
						.on_press(state.adjust_count(1)),
				),
		)
}

/// Showcase of `RichText` / `SanitizedHtml`, `Heading` hierarchy, `Vector`
/// graphics, and structured tabular data.
#[component]
pub fn Screen(state: &ScreenState) -> Element {
	StudioFrame(
		ScrollView()
			.class("w-full h-full")
			.child(StudioHeader(
				"04 / RICH CONTENT & DATA",
				"RichText, vectors & tables",
				"Compare a formatted release note with its component coverage.",
			))
			.child(
				View()
					.class(GRID)
					.child(RichTextCard())
					.child(CoverageTableCard(state)),
			),
	)
}
