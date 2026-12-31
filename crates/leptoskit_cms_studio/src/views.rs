//! Pure LeptosKit builder UI views for the lazy-loaded CMS Studio.
//!
//! Uses only verified LeptosKit Tailwind classes so `StyleContext` resolves
//! every node cleanly across Web, macOS, iOS, Android, Linux, Windows, and TUI.

use leptoskit_canvist::CollabActorKind;
use leptoskit_cms::FreshnessPolicy;
use leptoskit_cms::ReleaseStatus;
use leptoskit_native::Element;
use leptoskit_native::components::Button;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Image;
use leptoskit_native::components::Text;
use leptoskit_native::components::View;

use crate::state::SlotSummary;
use crate::state::StudioState;
use crate::state::StudioTab;

/// Root shell of the LeptosKit CMS Studio.
#[must_use]
pub fn studio_app(state: &StudioState) -> Element {
	let body = match state.active_tab {
		StudioTab::Content => View()
			.class("flex-row gap-6 p-6")
			.child(slot_browser_panel(state))
			.child(canvist_editor_panel(state)),
		StudioTab::VisualBuilder => zone_builder_panel(state),
		StudioTab::Canvas => canvas_designer_panel(state),
		StudioTab::Media => media_library_panel(state),
		StudioTab::Releases => releases_and_diff_panel(state),
		StudioTab::Workings => workings_drawer(state),
	};

	View()
		.class("min-h-screen bg-slate-50 text-slate-900")
		.child(studio_header(state))
		.child(body)
}

/// Top navigation bar showing space/environment, live collaborator presence, and tabs.
#[must_use]
pub fn studio_header(state: &StudioState) -> Element {
	let (humans, agents) = state.presence_counts();
	let presence_label = format!("{humans} editors · {agents} agents active");

	let mut tabs_row = View().class("flex-row flex-wrap gap-2");
	for tab in StudioTab::ALL {
		let cls = if tab == state.active_tab {
			"rounded-lg bg-slate-900 px-3 py-1 text-sm font-medium text-white"
		} else {
			"rounded-lg border border-slate-200 bg-white px-3 py-1 text-sm text-slate-700"
		};
		tabs_row = tabs_row.child(Button(tab.label()).class(cls));
	}

	View()
		.class("gap-3 border-b border-slate-200 bg-white px-6 py-4")
		.child(
			View()
				.class("flex-row items-center justify-between gap-4")
				.child(
					View()
						.class("gap-1")
						.child(
							Heading(1, format!("CMS Studio · {}", state.space))
								.class("text-xl font-semibold text-slate-900"),
						)
						.child(
							Text(format!(
								"Environment: {} · Locale: {}",
								state.environment, state.active_locale
							))
							.class("text-sm text-slate-500"),
						),
				)
				.child(
					View()
						.class("rounded-lg border border-slate-200 bg-slate-50 px-3 py-1")
						.child(Text(presence_label).class("text-xs font-medium text-slate-700")),
				),
		)
		.child(tabs_row)
}

/// Left-hand slot & collection browser with freshness badges and draft status.
#[must_use]
pub fn slot_browser_panel(state: &StudioState) -> Element {
	let mut list = View().class("w-80 gap-3 rounded-xl border border-slate-200 bg-white p-4");
	list = list.child(Heading(2, "Slots & Documents").class("text-base font-semibold"));

	let slots = state.filtered_slots();
	if slots.is_empty() {
		return list.child(
			Text("No CMS entries match the current locale or search filter.")
				.class("text-sm text-slate-500"),
		);
	}

	for slot in slots {
		list = list.child(render_slot_row(
			slot,
			state.selected_slot.as_deref() == Some(slot.key.as_str()),
		));
	}
	list
}

fn render_slot_row(slot: &SlotSummary, selected: bool) -> Element {
	let card_cls = if selected {
		"gap-1 rounded-lg border border-blue-500 bg-blue-50 p-3"
	} else {
		"gap-1 rounded-lg border border-slate-200 bg-slate-50 p-3"
	};
	let freshness_badge = match slot.freshness {
		FreshnessPolicy::LiveOnly => "LiveOnly (zero-stale)",
		FreshnessPolicy::StaleWhileRevalidate { .. } => "Instant SWR",
		FreshnessPolicy::MaxStale { .. } => "MaxStale",
		FreshnessPolicy::Immutable => "Immutable",
	};
	let draft_label = if slot.has_draft {
		format!("rev {} · Draft pending", slot.published_revision)
	} else {
		format!("rev {} · Live", slot.published_revision)
	};

	View()
		.class(card_cls)
		.child(Text(slot.key.clone()).class("text-sm font-semibold text-slate-900"))
		.child(Text(format!("{freshness_badge} · {draft_label}")).class("text-xs text-slate-600"))
		.child(Text(slot.published_preview.clone()).class("text-xs text-slate-500"))
}

/// Collaborative Canvist rich-text editor pane with presence cursors, locale health,
/// and anchored review comments.
#[must_use]
pub fn canvist_editor_panel(state: &StudioState) -> Element {
	let mut panel = View().class("flex-1 gap-4 rounded-xl border border-slate-200 bg-white p-6");

	let Some(slot) = state.active_slot() else {
		return panel.child(
			Text("Select a CMS slot or document to start editing in Canvist.")
				.class("text-sm text-slate-500"),
		);
	};

	panel =
		panel
			.child(
				View()
					.class("flex-row items-center justify-between gap-4")
					.child(
						Heading(2, format!("Canvist Editor · {}", slot.key))
							.class("text-lg font-semibold"),
					)
					.child(
						View()
							.class("flex-row gap-2")
							.child(Button("Save Draft").class(
								"rounded-lg border border-slate-300 bg-white px-3 py-1 text-sm",
							))
							.child(Button("Publish Live").class(
								"rounded-lg bg-blue-600 px-3 py-1 text-sm font-medium text-white",
							)),
					),
			)
			.child(render_presence_strip(state))
			.child(render_locale_health_strip(state, &slot.key));

	let editor_text = state
		.collab_room
		.as_ref()
		.map(leptoskit_canvist::CollabRoom::to_markdown)
		.filter(|md| !md.is_empty())
		.or_else(|| slot.draft_preview.clone())
		.unwrap_or_else(|| slot.published_preview.clone());

	panel = panel.child(
		View()
			.class("gap-2 rounded-lg border border-slate-200 bg-slate-50 p-4")
			.child(
				Text("Canvist CRDT Draft Canvas (live multi-peer sync)")
					.class("text-xs font-medium text-slate-500"),
			)
			.child(Text(editor_text).class("text-base text-slate-900")),
	);

	if !state.comments.is_empty() {
		let mut thread = View().class("gap-2 rounded-lg border border-slate-200 bg-white p-4");
		thread =
			thread.child(Heading(3, "Anchored Review Comments").class("text-sm font-semibold"));
		for comment in &state.comments {
			let status = if comment.resolved { "Resolved" } else { "Open" };
			thread = thread.child(
				View()
					.class("gap-1 rounded border border-slate-100 bg-slate-50 p-2")
					.child(
						Text(format!(
							"{} on `{}` ({status})",
							comment.author, comment.block_id
						))
						.class("text-xs font-medium text-slate-600"),
					)
					.child(Text(comment.body.clone()).class("text-sm text-slate-800")),
			);
		}
		panel = panel.child(thread);
	}

	panel
}

fn render_presence_strip(state: &StudioState) -> Element {
	let mut row = View().class("flex-row flex-wrap gap-2");
	for peer in &state.presence {
		let badge = match peer.actor_kind {
			CollabActorKind::Human => format!("Human: {}", peer.display_name),
			CollabActorKind::Agent => format!("AI Agent: {}", peer.display_name),
			CollabActorKind::System => format!("System: {}", peer.display_name),
		};
		row = row.child(
			View()
				.class("rounded-full border border-slate-200 bg-slate-50 px-3 py-1")
				.child(Text(badge).class("text-xs font-medium text-slate-700")),
		);
	}
	row
}

fn render_locale_health_strip(state: &StudioState, slot_key: &str) -> Element {
	let mut row = View().class("flex-row flex-wrap gap-2");
	for item in state.compute_locale_health(slot_key) {
		let label = if item.missing {
			format!("{}: missing", item.locale)
		} else if item.stale {
			format!(
				"{}: stale (behind rev {})",
				item.locale, item.default_revision
			)
		} else {
			format!("{}: up to date", item.locale)
		};
		let cls = if item.missing || item.stale {
			"rounded-lg border border-amber-300 bg-amber-50 px-2 py-1 text-xs text-amber-900"
		} else {
			"rounded-lg border border-emerald-200 bg-emerald-50 px-2 py-1 text-xs text-emerald-900"
		};
		row = row.child(View().class(cls).child(Text(label)));
	}
	row
}

/// Visual drag-and-drop `cms::Zone` builder panel with allowlisted block palette,
/// section order list, visibility toggles, and prop inspector.
#[must_use]
pub fn zone_builder_panel(state: &StudioState) -> Element {
	let mut palette = View().class("w-64 gap-2 rounded-xl border border-slate-200 bg-white p-4");
	palette = palette.child(Heading(2, "Allowlisted Blocks").class("text-base font-semibold"));
	for block in &state.block_palette {
		palette = palette.child(
			View()
				.class("gap-1 rounded-lg border border-slate-200 bg-slate-50 p-3")
				.child(Text(block.title.clone()).class("text-sm font-semibold"))
				.child(
					Text(format!("{} · {}", block.kind, block.category))
						.class("text-xs text-slate-500"),
				),
		);
	}

	let mut canvas = View().class("flex-1 gap-3 rounded-xl border border-slate-200 bg-white p-6");
	canvas = canvas.child(
		Heading(
			2,
			format!("Visual Zone ({} sections)", state.active_zone.blocks.len()),
		)
		.class("text-lg font-semibold"),
	);

	for (idx, instance) in state.active_zone.blocks.iter().enumerate() {
		let is_selected = state.selected_block_id.as_deref() == Some(instance.id.as_str());
		let card_cls = if is_selected {
			"gap-2 rounded-lg border border-blue-500 bg-blue-50 p-4"
		} else {
			"gap-2 rounded-lg border border-slate-200 bg-slate-50 p-4"
		};
		let vis = match (instance.visible_desktop, instance.visible_mobile) {
			(true, true) => "Desktop + Mobile",
			(true, false) => "Desktop only",
			(false, true) => "Mobile only",
			(false, false) => "Hidden",
		};
		canvas = canvas.child(
			View()
				.class(card_cls)
				.child(
					View()
						.class("flex-row items-center justify-between gap-2")
						.child(
							Text(format!("#{idx} · {} ({})", instance.kind, instance.id))
								.class("text-sm font-semibold"),
						)
						.child(Text(vis).class("text-xs font-medium text-slate-600")),
				)
				.child(Text(instance.props_json.clone()).class("text-xs text-slate-600")),
		);
	}

	View()
		.class("flex-row gap-6 p-6")
		.child(palette)
		.child(canvas)
}

/// Canvist Canvas artboard & `OpenGraph` social card designer panel.
#[must_use]
pub fn canvas_designer_panel(state: &StudioState) -> Element {
	let board = &state.canvas_artboard;
	let svg = board.render_svg(&state.canvas_bindings);

	let mut layers_view = View().class("gap-2");
	for layer in &board.layers {
		layers_view = layers_view.child(
			View()
				.class("rounded-lg border border-slate-200 bg-slate-50 p-3")
				.child(Text(format!("{layer:?}")).class("text-xs text-slate-700")),
		);
	}

	View().class("gap-4 p-6").child(
		View()
			.class("gap-2 rounded-xl border border-slate-200 bg-white p-6")
			.child(
				Heading(
					2,
					format!(
						"Canvist Canvas · {} ({}×{})",
						board.title, board.width, board.height
					),
				)
				.class("text-lg font-semibold"),
			)
			.child(
				Text(format!(
					"Rendered SVG size: {} bytes · Bindings: {}",
					svg.len(),
					state.canvas_bindings.len()
				))
				.class("text-sm text-slate-600"),
			)
			.child(layers_view),
	)
}

/// Media library showing uploaded assets, accessible alt text, focal points, and GC refcounts.
#[must_use]
pub fn media_library_panel(state: &StudioState) -> Element {
	let mut grid = View().class("gap-4 p-6");
	grid = grid.child(Heading(2, "Media Library").class("text-lg font-semibold"));

	for item in &state.media_items {
		let src = format!("/_leptoskit/cms/media/{}", item.record.sha256);
		let img = if item.record.alt.is_empty() {
			Image(src).class("w-full rounded-lg").aria_hidden(true)
		} else {
			Image(src)
				.class("w-full rounded-lg")
				.accessibility_label(item.record.alt.clone())
		};

		grid = grid.child(
			View()
				.class("gap-2 rounded-xl border border-slate-200 bg-white p-4")
				.child(img)
				.child(
					Text(format!(
						"{} · {} bytes · {} references",
						item.record.format.mime_type(),
						item.record.byte_len,
						item.reference_count
					))
					.class("text-sm font-medium text-slate-800"),
				)
				.child(
					Text(format!(
						"Alt: \"{}\" · Focal: ({}%, {}%)",
						item.record.alt, item.record.focal_x, item.record.focal_y
					))
					.class("text-xs text-slate-500"),
				),
		);
	}

	grid
}

/// Content Releases, scheduled launches, bundle diff, and atomic rollback panel.
#[must_use]
pub fn releases_and_diff_panel(state: &StudioState) -> Element {
	let mut root = View().class("gap-4 p-6");
	root = root.child(Heading(2, "Content Releases & Rollback").class("text-lg font-semibold"));

	for rel in &state.releases {
		let status = match rel.status {
			ReleaseStatus::Draft => "Draft",
			ReleaseStatus::Scheduled => "Scheduled",
			ReleaseStatus::Published => "Published",
			ReleaseStatus::RolledBack => "Rolled Back",
		};
		root = root.child(
			View()
				.class("gap-2 rounded-xl border border-slate-200 bg-white p-4")
				.child(
					View()
						.class("flex-row items-center justify-between gap-2")
						.child(
							Text(format!("{} ({})", rel.title, rel.name))
								.class("text-base font-semibold"),
						)
						.child(Text(status).class("text-xs font-medium text-slate-600")),
				)
				.child(
					Text(format!(
						"{} staged items in release bundle",
						rel.changes.len()
					))
					.class("text-sm text-slate-600"),
				),
		);
	}

	root
}

/// Transparent "Workings" drawer showing the exact Rust slot enum, effective
/// freshness/cache headers, CRDT vector clock, CLI commands, and MCP payload.
#[must_use]
pub fn workings_drawer(state: &StudioState) -> Element {
	let mut root = View().class("gap-4 p-6");
	root = root
		.child(Heading(2, "Workings · Code, Cache & Agent Parity").class("text-lg font-semibold"));

	let Some(info) = state.inspect_workings() else {
		return root.child(
			Text("Select any slot to inspect its Rust enum, cache headers, and CLI/MCP commands.")
				.class("text-sm text-slate-500"),
		);
	};

	let tags = if info.cache_tags.is_empty() {
		"(none — LiveOnly bypasses edge/client cache)".to_owned()
	} else {
		info.cache_tags.join(", ")
	};

	root.child(
		View()
			.class("gap-3 rounded-xl border border-slate-200 bg-white p-6")
			.child(
				Text(format!("Rust symbol: {}", info.rust_enum_hint))
					.class("text-sm font-semibold"),
			)
			.child(
				Text(format!("Cache-Control: {}", info.http_cache_control))
					.class("text-xs text-slate-700"),
			)
			.child(Text(format!("Cache-Tag: {tags}")).class("text-xs text-slate-700"))
			.child(
				Text(format!("CLI draft: {}", info.cli_set_command))
					.class("rounded bg-slate-100 p-2 text-xs text-slate-900"),
			)
			.child(
				Text(format!("CLI publish: {}", info.cli_publish_command))
					.class("rounded bg-slate-100 p-2 text-xs text-slate-900"),
			)
			.child(
				Text(format!("MCP payload: {}", info.mcp_upsert_payload))
					.class("rounded bg-slate-100 p-2 text-xs text-slate-900"),
			),
	)
}
