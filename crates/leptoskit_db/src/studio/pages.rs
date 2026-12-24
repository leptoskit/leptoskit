//! The studio's pages: HTML views rendered on the server with
//! `leptoskit_web::html`, with links and forms for every interaction, and no
//! script.
//!
//! The studio runs inside `cargo test` of the app's db crate, which has no
//! wasm toolchain or bundler in its path, so the pages aren't hydrated; a
//! live page reloads itself instead.

use leptoskit_db_schema::Schema;
use leptoskit_web::html;
use leptoskit_web::html::HtmlNode;
use leptoskit_web::html::RawHtml;

use super::Change;
use super::Viewer;
use super::ops::Browse;
use super::ops::Cell;
use super::ops::Edit;
use super::ops::Op;
use super::ops::Rows;
use super::ops::Rules;
use crate::AuditEntry;
use crate::Persona;

/// What a page shows below the header.
pub(crate) enum Body {
	/// Why the page can't show what it was asked for.
	Problem(String),
	Tables(Vec<(String, Result<u64, String>)>),
	Rows {
		table: String,
		browse: Browse,
		rows: Rows,
	},
	EditForm {
		table: String,
		key: Vec<String>,
		column: String,
		current: String,
	},
	ConfirmEdit {
		table: String,
		change: Edit,
	},
	ConfirmDelete {
		table: String,
		key: Vec<String>,
	},
	Done {
		table: String,
		message: String,
	},
	Schema(Schema),
	Migrations(Vec<MigrationRow>),
	Policies(Vec<(String, Result<Rules, String>)>),
	Audit {
		entries: Vec<AuditEntry>,
		page: u64,
	},
	Live(Vec<Change>),
}

/// One migration, and whether the database has it.
pub(crate) struct MigrationRow {
	pub(crate) name: String,
	pub(crate) applied: bool,
	/// Its SQL, when the page shows it.
	pub(crate) sql: Option<String>,
}

/// A whole page.
pub(crate) struct Frame<'a> {
	pub(crate) token: &'a str,
	pub(crate) viewer: &'a Viewer,
	pub(crate) title: &'a str,
	pub(crate) personas: Vec<&'static Persona>,
	pub(crate) body: Body,
}

const STYLE: &str = "
body { font: 14px/1.45 system-ui, sans-serif; margin: 0; color: #1d1d1f; background: #fafafa; }
header { background: #1d1d1f; color: #fff; padding: 10px 20px; display: flex; gap: 16px; \
                     align-items: center; flex-wrap: wrap; }
header a { color: #fff; text-decoration: none; }
header strong { margin-right: 12px; }
main { padding: 16px 20px; }
form.viewer { display: flex; gap: 6px; align-items: center; margin-left: auto; }
.viewing { background: #fff3cd; padding: 6px 20px; border-bottom: 1px solid #e0d39a; }
.editing { background: #f8d7da; }
table { border-collapse: collapse; background: #fff; }
td, th { border: 1px solid #ddd; padding: 4px 8px; text-align: left; vertical-align: top; \
                     max-width: 360px; overflow-wrap: anywhere; }
th { background: #f0f0f0; }
.null, .secret { color: #888; font-style: italic; }
.problem { color: #9b1c1c; background: #fdecea; padding: 10px; border-radius: 4px; }
.done { color: #1c5e20; background: #e7f4e8; padding: 10px; border-radius: 4px; }
pre { background: #fff; border: 1px solid #ddd; padding: 8px; overflow: auto; }
nav.pages { margin: 10px 0; display: flex; gap: 12px; }
";

/// Text for a URL's query: everything but unreserved characters encoded.
fn encode(text: &str) -> String {
	text.bytes()
		.map(|byte| {
			if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
				char::from(byte).to_string()
			} else {
				format!("%{byte:02X}")
			}
		})
		.collect()
}

/// Builds the links and form fields that carry the token and viewer.
#[derive(Clone)]
struct Links {
	token: String,
	viewer: Viewer,
}

impl Links {
	/// `path`, with the token, the viewer, and `extra`.
	fn href(&self, path: &str, extra: &[(&str, String)]) -> String {
		self.with_viewer(path, &self.viewer, extra)
	}

	fn with_viewer(&self, path: &str, viewer: &Viewer, extra: &[(&str, String)]) -> String {
		let mut query = format!("token={}", self.token);

		for (name, value) in viewer
			.params()
			.iter()
			.map(|(name, value)| (*name, value.as_str()))
			.chain(extra.iter().map(|(name, value)| (*name, value.as_str())))
		{
			query.push('&');
			query.push_str(name);
			query.push('=');
			query.push_str(&encode(value));
		}

		format!("{path}?{query}")
	}

	/// Hidden fields carrying the viewer, and for a `GET` form the token,
	/// which a `GET` form drops from its action.
	fn hidden(&self, with_token: bool) -> HtmlNode {
		let mut nodes: Vec<HtmlNode> = Vec::new();

		if with_token {
			nodes.push(
				html::input()
					.attr("type", "hidden")
					.attr("name", "token")
					.attr("value", self.token.clone())
					.into(),
			);
		}

		for (name, value) in self.viewer.params() {
			nodes.push(
				html::input()
					.attr("type", "hidden")
					.attr("name", name)
					.attr("value", value)
					.into(),
			);
		}

		HtmlNode::Fragment(nodes)
	}
}

/// Renders a page to a complete HTML document.
pub(crate) fn render(frame: &Frame<'_>) -> String {
	let links = Links {
		token: frame.token.to_string(),
		viewer: frame.viewer.clone(),
	};
	let title = format!("{} · {}", frame.title, super::TITLE);
	let refresh = matches!(frame.body, Body::Live(_)).then(|| {
		html::meta()
			.attr("http-equiv", "refresh")
			.attr("content", "2")
	});
	let header = header(&links, frame.viewer, &frame.personas);
	let body = body(&links, frame);
	let page = html::html()
		.attr("lang", "en")
		.child(
			html::head()
				.child(html::meta().attr("charset", "utf-8"))
				.child(html::title().text(title))
				.child_opt(refresh)
				.child(html::style().raw_html(RawHtml::trusted(STYLE))),
		)
		.child(
			html::body()
				.child(header)
				.child(html::main().child(html::h1().text(frame.title)).child(body)),
		);

	format!("<!DOCTYPE html>{}", page.to_html_string())
}

/// The navigation, the viewer form, and the banner saying who reads.
fn header(links: &Links, viewer: &Viewer, personas: &[&'static Persona]) -> HtmlNode {
	let nav = [
		("/", "Tables"),
		("/schema", "Schema"),
		("/migrations", "Migrations"),
		("/policies", "Policies"),
		("/audit", "Audit log"),
		("/live", "Live"),
	]
	.into_iter()
	.map(|(path, label)| html::a().attr("href", links.href(path, &[])).text(label));
	let kinds: Vec<(String, String)> = ["anonymous", "system"]
		.into_iter()
		.map(|kind| (kind.to_string(), kind.to_string()))
		.chain(personas.iter().map(|persona| {
			(
				persona.name.to_string(),
				format!("{}: {}", persona.name, persona.describe),
			)
		}))
		.collect();
	let options = kinds.into_iter().map(|(kind, label)| {
		let selected = kind == viewer.kind;
		html::option()
			.attr("value", kind)
			.bool_attr("selected", selected)
			.text(label)
	});
	let edit_toggle = {
		let mut toggled = viewer.clone();
		toggled.edit = !viewer.edit;
		let label = if viewer.edit {
			"Leave edit mode"
		} else {
			"Edit mode"
		};

		html::a()
			.attr("href", links.with_viewer("/", &toggled, &[]))
			.text(label)
	};
	let banner_class = if viewer.edit {
		"viewing editing"
	} else {
		"viewing"
	};
	let banner = if viewer.edit {
		format!(
			"Reading as {}. Edit mode is on: each change asks you to confirm it, then runs as \
			 this viewer.",
			viewer.describe()
		)
	} else {
		format!("Reading as {}.", viewer.describe())
	};

	HtmlNode::Fragment(vec![
		html::header()
			.child(html::strong().text(super::TITLE))
			.children(nav)
			.child(edit_toggle)
			.child(
				html::form()
					.class("viewer")
					.attr("method", "get")
					.attr("action", "/")
					.child(
						html::input()
							.attr("type", "hidden")
							.attr("name", "token")
							.attr("value", links.token.clone()),
					)
					.child_opt(viewer.edit.then(|| {
						html::input()
							.attr("type", "hidden")
							.attr("name", "edit")
							.attr("value", "1")
					}))
					.child(
						html::label()
							.text("View as ")
							.child(html::select().attr("name", "as").children(options)),
					)
					.child(
						html::input()
							.attr("name", "who")
							.attr("placeholder", "who (for a persona)")
							.attr("value", viewer.who.clone()),
					)
					.child(
						html::input()
							.attr("name", "reason")
							.attr("placeholder", "why (for system)")
							.attr("value", viewer.reason.clone()),
					)
					.child(html::button().text("Switch")),
			)
			.into(),
		html::div().class(banner_class).text(banner).into(),
	])
}

fn body(links: &Links, frame: &Frame<'_>) -> HtmlNode {
	match &frame.body {
		Body::Problem(problem) => html::p().class("problem").text(problem.clone()).into(),
		Body::Tables(tables) => tables_view(links, tables),
		Body::Rows {
			table,
			browse,
			rows,
		} => rows_view(links, frame.viewer, table, browse, rows),
		Body::EditForm {
			table,
			key,
			column,
			current,
		} => edit_form_view(links, table, key, column, current),
		Body::ConfirmEdit { table, change } => confirm_edit_view(links, table, change),
		Body::ConfirmDelete { table, key } => confirm_delete_view(links, table, key),
		Body::Done { table, message } => HtmlNode::Fragment(vec![
			html::p().class("done").text(message.clone()).into(),
			html::p()
				.child(
					html::a()
						.attr("href", links.href(&format!("/table/{table}"), &[]))
						.text("Back to the table"),
				)
				.into(),
		]),
		Body::Schema(schema) => schema_view(schema),
		Body::Migrations(migrations) => migrations_view(links, migrations),
		Body::Policies(tables) => policies_view(tables),
		Body::Audit { entries, page } => audit_view(links, entries, *page),
		Body::Live(changes) => live_view(changes),
	}
}

fn tables_view(links: &Links, tables: &[(String, Result<u64, String>)]) -> HtmlNode {
	let rows = tables.iter().map(|(name, count)| {
		let count = match count {
			Ok(count) => count.to_string(),
			Err(error) => error.clone(),
		};

		html::tr()
			.child(
				html::td().child(
					html::a()
						.attr("href", links.href(&format!("/table/{name}"), &[]))
						.text(name.clone()),
				),
			)
			.child(html::td().text(count))
	});

	HtmlNode::Fragment(vec![
		html::p()
			.text("Each count is what the viewer may read: the table's policies apply.")
			.into(),
		html::table()
			.child(
				html::tr()
					.child(html::th().text("Table"))
					.child(html::th().text("Rows")),
			)
			.children(rows)
			.into(),
	])
}

fn cell_view(cell: &Cell) -> HtmlNode {
	let class = match cell {
		Cell::Null => "null",
		Cell::Secret => "secret",
		Cell::Text(_) => "",
	};

	html::span()
		.attr("class", class)
		.text(cell.text().to_string())
		.into()
}

/// The link that shows or hides soft-deleted rows, keeping the rest of the
/// browse `state`.
fn deleted_toggle(
	links: &Links,
	path: &str,
	state: &[(&str, String)],
	with_deleted: bool,
) -> html::HtmlElement {
	let mut params: Vec<(&str, String)> = state
		.iter()
		.filter(|(name, _)| *name != "deleted")
		.cloned()
		.collect();
	let label = if with_deleted {
		"Hide soft-deleted rows"
	} else {
		params.push(("deleted", "1".into()));
		"Show soft-deleted rows"
	};

	html::a()
		.attr("href", links.href(path, &params))
		.text(label)
}

fn rows_view(
	links: &Links,
	viewer: &Viewer,
	table: &str,
	browse: &Browse,
	rows: &Rows,
) -> HtmlNode {
	let path = format!("/table/{table}");
	let filter = browse.filter.clone();
	let mut state: Vec<(&str, String)> = Vec::new();

	if let Some(filter) = &filter {
		state.push(("column", filter.column.clone()));
		state.push(("op", filter.op.name().to_string()));
		state.push(("value", filter.value.clone()));
	}

	if browse.with_deleted {
		state.push(("deleted", "1".into()));
	}

	let page = browse.offset / super::PAGE;
	let columns = rows.columns.iter().map(|column| {
		let descending = browse
			.order
			.as_ref()
			.is_some_and(|(by, descending)| by == column && !descending);
		let mut params = state.clone();
		params.push(("order", (*column).to_string()));

		if descending {
			params.push(("desc", "1".into()));
		}

		html::th().child(
			html::a()
				.attr("href", links.href(&path, &params))
				.text(*column),
		)
	});
	let edit_header = viewer.edit.then(|| html::th().text("Row"));
	let body = rows.cells.iter().map(|row| {
		let key: Vec<String> = rows
			.key
			.iter()
			.map(|position| row[*position].text().to_string())
			.collect();
		let key = serde_json::to_string(&key).unwrap_or_default();
		let cells = row
			.iter()
			.zip(&rows.columns)
			.enumerate()
			.map(|(position, (cell, column))| {
				let editable =
					viewer.edit && !rows.key.contains(&position) && *cell != Cell::Secret;
				let edit = editable.then(|| {
					let href = links.href(
						&format!("{path}/edit"),
						&[
							("key", key.clone()),
							("column", (*column).to_string()),
							("current", cell.text().to_string()),
						],
					);
					HtmlNode::Fragment(vec![
						HtmlNode::text(" "),
						html::a().attr("href", href).text("edit").into(),
					])
				});
				html::td().child(cell_view(cell)).child_opt(edit)
			});
		let delete = viewer.edit.then(|| {
			let href = links.href(&format!("{path}/delete"), &[("key", key.clone())]);
			html::td().child(html::a().attr("href", href).text("delete"))
		});
		html::tr().children(cells).child_opt(delete)
	});
	let column_options = rows.columns.iter().map(|column| {
		let selected = filter
			.as_ref()
			.is_some_and(|filter| filter.column == *column);
		html::option()
			.attr("value", *column)
			.bool_attr("selected", selected)
			.text(*column)
	});
	let op_options = Op::ALL.into_iter().map(|op| {
		let selected = filter.as_ref().is_some_and(|filter| filter.op == op);
		html::option()
			.attr("value", op.name())
			.bool_attr("selected", selected)
			.text(op.label())
	});
	let value = filter
		.as_ref()
		.map(|filter| filter.value.clone())
		.unwrap_or_default();
	let shown_from = browse.offset + 1;
	let shown_to = browse.offset + rows.cells.len() as u64;
	let previous = (page > 0).then(|| {
		let mut params = state.clone();
		params.push(("page", (page - 1).to_string()));
		html::a()
			.attr("href", links.href(&path, &params))
			.text("← Previous")
	});
	let next = (shown_to < rows.total).then(|| {
		let mut params = state.clone();
		params.push(("page", (page + 1).to_string()));
		html::a()
			.attr("href", links.href(&path, &params))
			.text("Next →")
	});
	let deleted_toggle = deleted_toggle(links, &path, &state, browse.with_deleted);

	HtmlNode::Fragment(vec![
		html::form()
			.attr("method", "get")
			.attr("action", path.clone())
			.child(links.hidden(true))
			.text("Filter: ")
			.child(
				html::select()
					.attr("name", "column")
					.children(column_options),
			)
			.child(html::select().attr("name", "op").children(op_options))
			.child(html::input().attr("name", "value").attr("value", value))
			.child_opt(browse.with_deleted.then(|| {
				html::input()
					.attr("type", "hidden")
					.attr("name", "deleted")
					.attr("value", "1")
			}))
			.child(html::button().text("Apply"))
			.text(" ")
			.child(html::a().attr("href", links.href(&path, &[])).text("Clear"))
			.into(),
		html::nav()
			.class("pages")
			.child(html::span().text(format!("Rows {shown_from}–{shown_to} of {}", rows.total)))
			.child_opt(previous)
			.child_opt(next)
			.child(deleted_toggle)
			.into(),
		html::table()
			.child(html::tr().children(columns).child_opt(edit_header))
			.children(body)
			.into(),
	])
}

/// The fields a `POST` form sends besides its own.
fn post_fields(links: &Links) -> HtmlNode {
	links.hidden(false)
}

fn edit_form_view(
	links: &Links,
	table: &str,
	key: &[String],
	column: &str,
	current: &str,
) -> HtmlNode {
	let action = links.href(&format!("/table/{table}/edit"), &[]);
	let key = serde_json::to_string(key).unwrap_or_default();
	HtmlNode::Fragment(vec![
		html::p()
			.text(format!("Change `{column}` of the row keyed {key}."))
			.into(),
		html::form()
			.attr("method", "post")
			.attr("action", action)
			.child(post_fields(links))
			.child(
				html::input()
					.attr("type", "hidden")
					.attr("name", "key")
					.attr("value", key),
			)
			.child(
				html::input()
					.attr("type", "hidden")
					.attr("name", "column")
					.attr("value", column),
			)
			.child(
				html::input()
					.attr("type", "hidden")
					.attr("name", "current")
					.attr("value", current),
			)
			.child(
				html::p().child(
					html::label().text("New value ").child(
						html::input()
							.attr("name", "value")
							.attr("value", current)
							.attr("size", "60"),
					),
				),
			)
			.child(
				html::p().child(
					html::label()
						.child(
							html::input()
								.attr("type", "checkbox")
								.attr("name", "null")
								.attr("value", "1"),
						)
						.text(" Set it to NULL"),
				),
			)
			.child(html::button().text("Review the change"))
			.into(),
	])
}

fn confirm_edit_view(links: &Links, table: &str, change: &Edit) -> HtmlNode {
	let action = links.href(&format!("/table/{table}/edit"), &[]);
	let key = serde_json::to_string(&change.key).unwrap_or_default();
	let value = change.value.clone();
	let shown = value.clone().unwrap_or_else(|| "NULL".into());

	let value_field = match value {
		Some(value) => html::input()
			.attr("type", "hidden")
			.attr("name", "value")
			.attr("value", value),
		None => html::input()
			.attr("type", "hidden")
			.attr("name", "null")
			.attr("value", "1"),
	};

	HtmlNode::Fragment(vec![
		html::p()
			.class("problem")
			.text(format!(
				"Set `{}` of the `{table}` row keyed {} to {shown}, as {}? It runs through the \
				 table's save, with its hooks, rules, policies, and audit log.",
				change.column,
				change.key.join(", "),
				links.viewer.describe()
			))
			.into(),
		html::form()
			.attr("method", "post")
			.attr("action", action)
			.child(post_fields(links))
			.child(
				html::input()
					.attr("type", "hidden")
					.attr("name", "key")
					.attr("value", key),
			)
			.child(
				html::input()
					.attr("type", "hidden")
					.attr("name", "column")
					.attr("value", change.column.clone()),
			)
			.child(value_field)
			.child(
				html::input()
					.attr("type", "hidden")
					.attr("name", "confirmed")
					.attr("value", "yes"),
			)
			.child(html::button().text("Confirm the change"))
			.text(" ")
			.child(
				html::a()
					.attr("href", links.href(&format!("/table/{table}"), &[]))
					.text("Cancel"),
			)
			.into(),
	])
}

fn confirm_delete_view(links: &Links, table: &str, key: &[String]) -> HtmlNode {
	let action = links.href(&format!("/table/{table}/delete"), &[]);
	let json = serde_json::to_string(key).unwrap_or_default();
	HtmlNode::Fragment(vec![
		html::p()
			.class("problem")
			.text(format!(
				"Delete the `{table}` row keyed {}, as {}? A table with a soft-delete column \
				 soft-deletes it; otherwise it's gone for good.",
				key.join(", "),
				links.viewer.describe()
			))
			.into(),
		html::form()
			.attr("method", "post")
			.attr("action", action)
			.child(post_fields(links))
			.child(
				html::input()
					.attr("type", "hidden")
					.attr("name", "key")
					.attr("value", json),
			)
			.child(
				html::input()
					.attr("type", "hidden")
					.attr("name", "confirmed")
					.attr("value", "yes"),
			)
			.child(html::button().text("Confirm the delete"))
			.text(" ")
			.child(
				html::a()
					.attr("href", links.href(&format!("/table/{table}"), &[]))
					.text("Cancel"),
			)
			.into(),
	])
}

fn schema_view(schema: &Schema) -> HtmlNode {
	let tables: Vec<HtmlNode> = schema
		.tables
		.iter()
		.map(|table| {
			let columns = table.columns.iter().map(|column| {
				let key = table.primary_key.contains(&column.name);
				html::tr()
					.child(
						html::td()
							.text(column.name.clone())
							.child_opt(key.then(|| HtmlNode::text(" (key)"))),
					)
					.child(html::td().text(format!("{:?}", column.ty)))
					.child(html::td().text(if column.nullable { "null" } else { "not null" }))
					.child(html::td().text(column.comment.clone().unwrap_or_default()))
			});
			let links = table.foreign_keys.iter().map(|key| {
				html::li().text(format!(
					"{} → {} ({}), on delete {:?}",
					key.columns.join(", "),
					key.references,
					key.referenced_columns.join(", "),
					key.on_delete
				))
			});
			let indexes = table.indexes.iter().map(|index| {
				html::li().text(format!(
					"{}{} ({})",
					if index.unique { "unique " } else { "" },
					index.name,
					index.columns.join(", ")
				))
			});
			HtmlNode::Fragment(vec![
				html::h2().text(table.name.to_string()).into(),
				html::p()
					.text(table.comment.clone().unwrap_or_default())
					.into(),
				html::table()
					.child(
						html::tr()
							.child(html::th().text("Column"))
							.child(html::th().text("Type"))
							.child(html::th().text("Null"))
							.child(html::th().text("About")),
					)
					.children(columns)
					.into(),
				html::ul().children(links).children(indexes).into(),
			])
		})
		.collect();

	HtmlNode::Fragment(vec![
		html::p()
			.text(
				"The tables this build of the app declares, as the next migration would see them.",
			)
			.into(),
		HtmlNode::Fragment(tables),
	])
}

fn migrations_view(links: &Links, migrations: &[MigrationRow]) -> HtmlNode {
	let rows: Vec<HtmlNode> = migrations
		.iter()
		.map(|migration| {
			let sql = migration.sql.clone().map(|sql| {
				html::tr().child(html::td().attr("colspan", "2").child(html::pre().text(sql)))
			});
			let mut items: Vec<HtmlNode> = vec![
				html::tr()
					.child(
						html::td().child(
							html::a()
								.attr(
									"href",
									links.href("/migrations", &[("show", migration.name.clone())]),
								)
								.text(migration.name.clone()),
						),
					)
					.child(html::td().text(if migration.applied {
						"applied"
					} else {
						"pending"
					}))
					.into(),
			];
			if let Some(sql) = sql {
				items.push(sql.into());
			}

			HtmlNode::Fragment(items)
		})
		.collect();

	html::table()
		.child(
			html::tr()
				.child(html::th().text("Migration"))
				.child(html::th().text("This database")),
		)
		.children(rows)
		.into()
}

fn policies_view(tables: &[(String, Result<Rules, String>)]) -> HtmlNode {
	let tables: Vec<HtmlNode> = tables
		.iter()
		.map(|(name, rules)| {
			let rules = match rules {
				Err(error) => html::p().class("problem").text(error.clone()).into(),
				Ok(rules) => HtmlNode::Fragment(
					rules
						.iter()
						.map(|(action, statement)| {
							let shown = match statement {
								None => "every row: no policy restricts it".to_string(),
								Some(statement) if statement.args.is_empty() => {
									statement.sql.clone()
								}

								Some(statement) => {
									format!("{}\n-- with {:?}", statement.sql, statement.args)
								}
							};

							HtmlNode::Fragment(vec![
								html::h3().text(format!("{action:?}")).into(),
								html::pre().text(shown).into(),
							])
						})
						.collect(),
				),
			};

			HtmlNode::Fragment(vec![html::h2().text(name.clone()).into(), rules])
		})
		.collect();

	HtmlNode::Fragment(vec![
		html::p()
			.text(
				"What this viewer may do to each table, as the SQL the database layer adds for \
				 them.",
			)
			.into(),
		HtmlNode::Fragment(tables),
	])
}

fn audit_view(links: &Links, entries: &[AuditEntry], page: u64) -> HtmlNode {
	let rows = entries.iter().map(|entry| {
		let json = |value: &Option<crate::Json<serde_json::Value>>| {
			value
				.as_ref()
				.map(|value| value.0.to_string())
				.unwrap_or_default()
		};
		html::tr()
			.child(html::td().text(entry.at.to_rfc3339()))
			.child(html::td().text(entry.table_name.clone()))
			.child(html::td().text(entry.row_key.clone()))
			.child(html::td().text(entry.op.to_string()))
			.child(
				html::td().text(
					entry
						.actor
						.map(|actor| actor.to_string())
						.unwrap_or_default(),
				),
			)
			.child(html::td().text(entry.reason.clone().unwrap_or_default()))
			.child(html::td().child(html::code().text(json(&entry.before))))
			.child(html::td().child(html::code().text(json(&entry.after))))
	});
	let previous = (page > 0).then(|| {
		html::a()
			.attr(
				"href",
				links.href("/audit", &[("page", (page - 1).to_string())]),
			)
			.text("← Newer")
	});
	let next = (entries.len() as u64 == super::PAGE).then(|| {
		html::a()
			.attr(
				"href",
				links.href("/audit", &[("page", (page + 1).to_string())]),
			)
			.text("Older →")
	});

	HtmlNode::Fragment(vec![
		html::p()
			.text("Newest first, as this viewer may read them.")
			.into(),
		html::nav()
			.class("pages")
			.child_opt(previous)
			.child_opt(next)
			.into(),
		html::table()
			.child(
				html::tr()
					.child(html::th().text("When"))
					.child(html::th().text("Table"))
					.child(html::th().text("Row"))
					.child(html::th().text("Change"))
					.child(html::th().text("Who"))
					.child(html::th().text("Why"))
					.child(html::th().text("Before"))
					.child(html::th().text("After")),
			)
			.children(rows)
			.into(),
	])
}

fn live_view(changes: &[Change]) -> HtmlNode {
	let rows = changes.iter().map(|change| {
		html::tr()
			.child(html::td().text(change.at.to_rfc3339()))
			.child(html::td().text(change.what.clone()))
	});
	HtmlNode::Fragment(vec![
		html::p()
			.text(
				"The changes this viewer hears of, newest first, since the studio began following \
				 them for this viewer. The page reloads every two seconds.",
			)
			.into(),
		html::table()
			.child(
				html::tr()
					.child(html::th().text("When"))
					.child(html::th().text("Rows")),
			)
			.children(rows)
			.into(),
	])
}
