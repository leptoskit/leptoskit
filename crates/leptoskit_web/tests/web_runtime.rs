//! End-to-end integration tests for `leptoskit_web`: HTML escaping, semantic
//! element rendering, keyed/memoized DOM reconciliation, controlled inputs,
//! single-pass hydration + `MemorySharedContext` roundtrip, islands, Async SSR
//! suspense settlement, `MetaContext`, `ErrorBoundary`, `FlightRecorder`
//! breadcrumbs, and direct Axum 0.8 routing.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
#[cfg(feature = "ssr")]
use std::time::Duration;

use leptoskit_native::Color;
use leptoskit_native::EventOutcome;
use leptoskit_native::FocusRequest;
use leptoskit_native::PathData;
use leptoskit_native::Role;
use leptoskit_native::TextSpan;
use leptoskit_native::VectorPath;
use leptoskit_native::ViewBox;
use leptoskit_native::components::Button;
use leptoskit_native::components::Checkbox;
use leptoskit_native::components::Heading;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;
use leptoskit_native::components::Vector;
use leptoskit_native::components::View;
use leptoskit_native::reactive::For;
use leptoskit_native::reactive::Show;
use leptoskit_native::remember::remember;
use leptoskit_reactive::Get as _;
use leptoskit_reactive::GetUntracked as _;
use leptoskit_reactive::Memo;
use leptoskit_reactive::Owner;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set as _;
use leptoskit_reactive::flight_recorder;
use leptoskit_web::HYDRATION_SCRIPT_ID;
use leptoskit_web::HtmlNode;
use leptoskit_web::MemoryDom;
#[cfg(feature = "ssr")]
use leptoskit_web::MetaContext;
use leptoskit_web::RawHtml;
use leptoskit_web::ShellOptions;
use leptoskit_web::SsrOptions;
#[cfg(feature = "ssr")]
use leptoskit_web::SuspenseContext;
use leptoskit_web::compile_element;
use leptoskit_web::error_boundary;
use leptoskit_web::error_boundary_catching;
use leptoskit_web::escape_html_attr;
use leptoskit_web::escape_html_text;
use leptoskit_web::escape_json_for_script;
use leptoskit_web::html;
use leptoskit_web::hydrate_island_from_json;
use leptoskit_web::load_split;
use leptoskit_web::register_island;
use leptoskit_web::render_document_sync;
use leptoskit_web::render_element_to_string;
use leptoskit_web::render_island;
use leptoskit_web::render_to_string;
#[cfg(feature = "ssr")]
use leptoskit_web::set_meta;
#[cfg(feature = "ssr")]
use leptoskit_web::set_title;
#[cfg(feature = "ssr")]
use leptoskit_web::suspense;
use leptoskit_web::vdom::VElement;
use leptoskit_web::vdom::VNode;
use leptoskit_web::vdom::diff_node;
use serde::Deserialize;
use serde::Serialize;

/// Writes the settled value into the page's shared context, as a resource
/// does once its future finishes.
#[cfg(feature = "ssr")]
fn write_settled(shared: Option<&dyn leptoskit_reactive::SharedContext>) {
	if let Some(shared) = shared {
		let id = shared.next_id();
		shared.write_data(id, r#""Settled From Async""#.to_owned());
	}
}

#[test]
fn xss_escaping_and_raw_html_safety() {
	assert_eq!(
		escape_html_text("<script>alert('x') & \"y\"</script>"),
		"&lt;script&gt;alert('x') &amp; \"y\"&lt;/script&gt;"
	);
	assert_eq!(
		escape_html_attr("a\"b'c<d>e&f"),
		"a&quot;b&#x27;c&lt;d&gt;e&amp;f"
	);

	let hostile_json = r#"{"msg":"</script><!--\u2028\u2029<script>"}"#;
	let safe = escape_json_for_script(hostile_json);
	assert!(!safe.contains("</script>"), "escaped json: {safe}");
	assert!(!safe.contains("<!--"), "escaped json: {safe}");
	assert!(safe.contains("<\\/script>"), "escaped json: {safe}");
	assert!(safe.contains("<\\!--"), "escaped json: {safe}");

	let node = html::div()
		.attr("data-payload", "\" onclick=\"alert(1)")
		.text("<img src=x onerror=alert(1)>")
		.raw_html(RawHtml::trusted("<b>trusted</b>"));
	let rendered = node.to_html_string();
	assert!(rendered.contains("&quot; onclick=&quot;alert(1)"));
	assert!(rendered.contains("&lt;img src=x onerror=alert(1)&gt;"));
	assert!(rendered.contains("<b>trusted</b>"));
}

#[test]
fn semantic_element_tailwind_and_vector_svg_rendering() {
	let path = VectorPath::new(PathData::parse("M 0 0 L 10 10 Z").unwrap())
		.fill(Color::rgba(0x10, 0x20, 0x30, 0xff));
	let view_box = ViewBox::new(0.0, 0.0, 10.0, 10.0).unwrap();

	let tree = View()
		.role(Role::Main)
		.class("p-4 gap-2")
		.child(View().role(Role::Banner).child(Heading(1, "Dashboard")))
		.child(
			View()
				.role(Role::Region)
				.aria_label("Login")
				.child(Text("Email").id("email-lbl"))
				.child(
					TextInput()
						.id("email-field")
						.value("alice@example.com")
						.aria_labelled_by(["email-lbl"]),
				),
		)
		.child(Vector(view_box).path(path).aria_label("Logo"));

	let html = render_element_to_string(tree);
	assert!(html.contains("<style data-lk-styles>"), "{html}");
	assert!(html.contains("<main "), "{html}");
	assert!(html.contains("<header "), "{html}");
	assert!(html.contains("<h1 "), "{html}");
	assert!(html.contains("<section "), "{html}");
	assert!(html.contains("<label "), "{html}");
	assert!(html.contains("for=\"email-field\""), "{html}");

	assert!(html.contains("value=\"alice@example.com\""), "{html}");
	assert!(html.contains("<svg "), "{html}");
	assert!(html.contains("viewBox=\"0 0 10 10\""), "{html}");
	assert!(html.contains("fill=\"#102030ff\""), "{html}");
	assert!(
		!html.contains("role=\"main\""),
		"implied role omitted: {html}"
	);
}

#[test]
fn memory_dom_reactive_updates_preserve_nodes_and_remember_state() {
	let owner = Owner::new();
	let count = owner.with(|| RwSignal::new(1_u32));
	let dom = MemoryDom::new();

	let handle = dom.mount_element(move || {
		let seen = remember(|| 0_u32);
		let current = count.get();
		let renders = seen.get_untracked() + 1;
		seen.set(renders);
		View()
			.test_id("root")
			.child(Text(format!("count={current},renders={renders}")).test_id("label"))
	});

	let initial_root = dom.root_id().unwrap();
	let initial_label = dom.find_by_testid("label").unwrap();
	assert!(dom.to_html().contains("count=1,renders=1"));

	count.set(2);
	assert!(dom.to_html().contains("count=2,renders=2"));
	// Same DOM node IDs reused in place!
	assert_eq!(dom.root_id().unwrap(), initial_root);
	assert_eq!(dom.find_by_testid("label").unwrap(), initial_label);
	assert!(dom.stats().text_updates >= 1);

	handle.dispose();
	// After dispose, updates no longer re-run the unmounted render effect.
	let commits_before = dom.stats().commits;
	count.set(3);
	assert_eq!(dom.stats().commits, commits_before);
}

/// `Show` and `For` update without the screen around them, and the screen is
/// built again without them. Neither loses what was remembered inside.
#[test]
fn a_part_of_the_screen_keeps_what_it_remembers() {
	let owner = Owner::new();
	let (screen, part, rows) = owner.with(|| {
		(
			RwSignal::new(1_u32),
			RwSignal::new(1_u32),
			RwSignal::new(vec!["a", "b"]),
		)
	});
	let count = || {
		let builds = remember(|| 0_u32);
		builds.set(builds.get_untracked() + 1);
		builds.get_untracked()
	};
	let dom = MemoryDom::new();
	let handle = dom.mount_element(move || {
		View()
			.child(Text(format!("screen {}", screen.get())))
			.child(Show(
				move || part.get() > 0,
				move || Text(format!("part {} built {}", part.get(), count())),
			))
			.child(For(
				move || rows.get(),
				|row| *row,
				move |row| Text(format!("row {row} built {}", count())),
			))
	});
	let shows = |texts: &[&str]| {
		let html = dom.to_html();
		for text in texts {
			assert!(html.contains(text), "{text} in {html}");
		}
	};
	shows(&["part 1 built 1", "row a built 1", "row b built 1"]);
	part.set(2);
	shows(&["part 2 built 2", "row a built 1"]);
	screen.set(2);
	shows(&[
		"screen 2",
		"part 2 built 3",
		"row a built 2",
		"row b built 2",
	]);
	// A row takes its value with it, and a new one starts its own.
	rows.set(vec!["c", "b"]);
	shows(&["row c built 1", "row b built 3"]);
	rows.set(vec!["b", "a"]);
	shows(&["row b built 4", "row a built 1"]);
	part.set(0);
	part.set(3);
	shows(&["part 3 built 1"]);
	handle.dispose();
}

/// The screen and each of its parts render under an effect of their own, which
/// disposes what it made before it runs again. What a remembered value was made
/// from stays with the value.
#[test]
fn what_a_remembered_value_is_made_from_survives_rebuilds() {
	let owner = Owner::new();
	let (screen, part, price) =
		owner.with(|| (RwSignal::new(1_u32), RwSignal::new(1_u32), RwSignal::new(5)));

	let total = move || remember(move || Memo::new(move |_| price.get() * 2)).get();
	let dom = MemoryDom::new();
	let handle = dom.mount_element(move || {
		let total_here = total();
		View()
			.child(Text(format!(
				"screen {} {}",
				screen.get(),
				total_here.get()
			)))
			.child(Show(
				move || part.get() > 0,
				move || Text(format!("part {} {}", part.get(), total().get())),
			))
	});

	let shows = |texts: [&str; 2]| {
		let html = dom.to_html();

		for text in texts {
			assert!(html.contains(text), "{text} in {html}");
		}
	};
	shows(["screen 1 10", "part 1 10"]);

	part.set(2);
	part.set(3);
	shows(["screen 1 10", "part 3 10"]);

	screen.set(2);
	screen.set(3);
	shows(["screen 3 10", "part 3 10"]);

	price.set(6);
	shows(["screen 3 12", "part 3 12"]);
	handle.dispose();
}

/// An app that hydrates makes its state in the first build, under a root of its
/// own, and its later builds only read it. A focus request kept there is still
/// good after the screen is built again.
#[test]
fn a_focus_request_made_in_an_apps_own_root_survives_rebuilds() {
	let owner = Owner::new();
	let count = owner.with(|| RwSignal::new(1_u32));
	let dom = MemoryDom::new();
	let root = std::sync::OnceLock::new();
	let handle = dom.mount_element(move || {
		let (root, field) = root.get_or_init(|| {
			let root = Owner::new_root(None);
			let field = root.with(FocusRequest::new);
			(root, field)
		});
		root.with(|| {
			View()
				.child(Text(format!("count {}", count.get())))
				.child(TextInput().aria_label("Email").focus_on(field))
		})
	});
	count.set(2);
	count.set(3);
	let html = dom.to_html();
	assert!(html.contains("count 3"), "{html}");
	handle.dispose();
}

#[test]
fn keyed_reconciliation_reuses_nodes_and_minimizes_moves() {
	let owner = Owner::new();
	let items = owner.with(|| RwSignal::new(vec!["a", "b", "c", "d"]));
	let dom = MemoryDom::new();

	let _handle = dom.mount_element(move || {
		let list = items.get();
		let mut root = View().test_id("list");
		for item in list {
			root = root.child(
				View()
					.key(item)
					.test_id(format!("row-{item}"))
					.child(Text(item)),
			);
		}

		root
	});

	let row_a = dom.find_by_testid("row-a").unwrap();
	let row_b = dom.find_by_testid("row-b").unwrap();
	let row_c = dom.find_by_testid("row-c").unwrap();
	let row_d = dom.find_by_testid("row-d").unwrap();
	let created_before = dom.stats().nodes_created;

	// Move only "d" to the front: a, b, c stay in increasing order (LIS length 3),
	// so only 1 node moves and 0 new nodes are created!
	items.set(vec!["d", "a", "b", "c"]);

	assert_eq!(dom.find_by_testid("row-a").unwrap(), row_a);
	assert_eq!(dom.find_by_testid("row-b").unwrap(), row_b);
	assert_eq!(dom.find_by_testid("row-c").unwrap(), row_c);
	assert_eq!(dom.find_by_testid("row-d").unwrap(), row_d);
	assert_eq!(dom.stats().nodes_created, created_before);
	assert_eq!(dom.stats().nodes_moved, 1);

	let list_id = dom.find_by_testid("list").unwrap();
	assert_eq!(dom.children_of(list_id), vec![row_d, row_a, row_b, row_c]);
}

#[test]
fn memo_hash_short_circuits_diff_node() {
	let make = |version: u64, text: &str| {
		let mut el = VElement::new("div");
		el.memo_hash = Some(version);
		el.children.push(VNode::Text(text.to_owned()));
		VNode::Element(Box::new(el))
	};

	let a = make(42, "original");
	let b_same_memo = make(42, "ignored because memo matched");
	assert!(diff_node(&a, &b_same_memo).is_none());

	let c_diff_memo = make(43, "changed");
	assert!(diff_node(&a, &c_diff_memo).is_some());
}

#[test]
fn controlled_inputs_event_bubbling_and_disabled_guards() {
	let owner = Owner::new();
	let text = owner.with(|| RwSignal::new("ok".to_owned()));
	let checked = owner.with(|| RwSignal::new(false));
	let outer_clicks = Arc::new(AtomicUsize::new(0));
	let inner_clicks = Arc::new(AtomicUsize::new(0));
	let outer_clicks_c = Arc::clone(&outer_clicks);
	let inner_clicks_c = Arc::clone(&inner_clicks);

	let dom = MemoryDom::new();
	let _handle = dom.mount_element(move || {
		let outer_c = Arc::clone(&outer_clicks_c);
		let inner_c = Arc::clone(&inner_clicks_c);
		View()
			.on_press(move || {
				outer_c.fetch_add(1, Ordering::SeqCst);
			})
			.child(Button("Tap").test_id("btn").on_press(move || {
				inner_c.fetch_add(1, Ordering::SeqCst);
			}))
			.child(Button("Locked").test_id("disabled-btn").enabled(false))
			.child(
				TextInput()
					.test_id("name")
					.aria_label("Name")
					.value(text.get())
					.on_change(move |proposed| {
						// Reject digits: controlled input must restore committed value.
						if proposed.chars().all(char::is_alphabetic) {
							text.set(proposed.to_owned());
						}
					}),
			)
			.child(
				Checkbox(checked.get())
					.test_id("agree")
					.aria_label("Agree")
					.on_toggle(move |next| checked.set(next)),
			)
	});

	// Clicking inner button handles event and stops propagation to outer View.
	let btn = dom.find_by_testid("btn").unwrap();
	assert_eq!(dom.dispatch_click(btn), EventOutcome::Handled);
	assert_eq!(inner_clicks.load(Ordering::SeqCst), 1);
	assert_eq!(outer_clicks.load(Ordering::SeqCst), 0);

	// Clicking disabled button is ignored completely.
	let disabled = dom.find_by_testid("disabled-btn").unwrap();
	assert_eq!(dom.dispatch_click(disabled), EventOutcome::Unhandled);
	assert_eq!(outer_clicks.load(Ordering::SeqCst), 0);

	// Controlled input accepts alphabetic text and rejects digits.
	let input = dom.find_by_testid("name").unwrap();
	dom.dispatch_input(input, "hello");
	assert_eq!(text.get_untracked(), "hello");
	assert_eq!(dom.node_prop(input, "value").as_deref(), Some("hello"));

	dom.dispatch_input(input, "12345");
	assert_eq!(text.get_untracked(), "hello");
	assert_eq!(dom.node_prop(input, "value").as_deref(), Some("hello"));

	// Controlled checkbox toggles state cleanly.
	let checkbox = dom.find_by_testid("agree").unwrap();
	dom.dispatch_toggle(checkbox, true);
	assert!(checked.get_untracked());
	assert_eq!(dom.node_prop(checkbox, "checked").as_deref(), Some("true"));
}

#[test]
fn a_field_without_a_value_keeps_what_the_person_typed() {
	let owner = Owner::new();
	let heard = owner.with(|| RwSignal::new(String::new()));
	let shown = owner.with(|| RwSignal::new(None::<String>));
	let dom = MemoryDom::new();
	let _handle = dom.mount_element(move || {
		let field = TextInput()
			.test_id("name")
			.aria_label("Name")
			.placeholder(format!("{} letters", heard.get().len()))
			.on_change(move |next| heard.set(next.to_owned()));

		match shown.get() {
			Some(value) => field.value(value),
			None => field,
		}
	});
	let input = dom.find_by_testid("name").unwrap();
	assert_eq!(dom.node_attr(input, "value"), None);

	dom.dispatch_input(input, "hi");
	assert_eq!(heard.get_untracked(), "hi");
	assert_eq!(
		dom.node_attr(input, "placeholder").as_deref(),
		Some("2 letters")
	);
	assert_eq!(dom.node_prop(input, "value").as_deref(), Some("hi"));

	// The app's own value replaces it, and taking that away empties the field.
	shown.set(Some("Ada".to_owned()));
	assert_eq!(dom.node_prop(input, "value").as_deref(), Some("Ada"));
	shown.set(None);
	assert_eq!(
		dom.node_prop(input, "value").unwrap_or_default(),
		String::new()
	);
}

#[test]
fn a_page_is_in_the_language_of_its_outermost_element() {
	let options = SsrOptions::new(ShellOptions::new("demo_app").lang("en-GB"));
	let page = |node: HtmlNode| render_document_sync(&options, || {}, || node).html;

	assert!(
		page(View().language("ar").child(Text("مرحبا")).into())
			.starts_with("<!DOCTYPE html><html lang=\"ar\"")
	);
	// Words in another language do not speak for the page.
	let quote = View()
		.child(Text("Her motto:"))
		.child(Text("Per aspera").language("la"));
	assert!(page(quote.into()).starts_with("<!DOCTYPE html><html lang=\"en-GB\""));
}

#[test]
fn single_pass_hydration_reuses_nodes_and_replays_shared_context() {
	// 1. Server render writes hydration payload slot 0 via SharedContext.
	let options = SsrOptions::new(ShellOptions::new("demo_app"));
	let ssr = render_document_sync(
		&options,
		|| {},
		|| {
			let shared = Owner::current_shared_context().expect("ssr shared context");
			let id = shared.next_id();
			shared.write_data(id, r#""server-seeded""#.to_owned());
			html::div()
				.attr("data-testid", "greeting")
				.text("server-seeded")
				.into()
		},
	);
	assert!(ssr.html.contains(HYDRATION_SCRIPT_ID), "{}", ssr.html);
	assert_eq!(ssr.hydration_entries, 1);

	// Extract payload JSON between script tags.
	let marker = format!("id=\"{HYDRATION_SCRIPT_ID}\" type=\"application/json\">");
	let start = ssr.html.find(&marker).unwrap() + marker.len();
	let end = ssr.html[start..].find("</script>").unwrap() + start;
	let payload_json = &ssr.html[start..end];

	// 2. Seed MemoryDom with the server VNode and hydrate.
	let dom = MemoryDom::new();
	let initial = compile_element(View().test_id("greeting").child(Text("server-seeded"))).root;
	dom.seed_from_vnode(&initial);
	let original_root = dom.root_id().unwrap();

	let hydrated_value = Arc::new(leptoskit_reactive::sync::Mutex::new(String::new()));
	let hydrated_value_c = Arc::clone(&hydrated_value);
	let _handle = dom.hydrate(Some(payload_json), move || {
		let shared = Owner::current_shared_context().expect("hydrate shared context");
		if shared.is_hydrating() {
			let id = shared.next_id();
			if let Some(raw) = shared.read_data(id) {
				let parsed: String = serde_json::from_str(&raw).unwrap();
				*hydrated_value_c.lock() = parsed;
			}
		}

		let current = hydrated_value_c.lock().clone();
		compile_element(View().test_id("greeting").child(Text(current))).root
	});

	assert_eq!(*hydrated_value.lock(), "server-seeded");
	assert_eq!(dom.root_id().unwrap(), original_root);
	assert_eq!(dom.stats().hydration_mismatches, 0);
	assert!(dom.stats().nodes_reused >= 2);
}

#[test]
fn hydration_mismatch_records_flight_recorder_breadcrumb() {
	flight_recorder::set_enabled(true);
	flight_recorder::clear();

	let dom = MemoryDom::new();
	let mut server_el = VElement::new("section");
	server_el.children.push(VNode::Text("old".to_owned()));
	dom.seed_from_vnode(&VNode::Element(Box::new(server_el)));

	let _handle = dom.hydrate(None, || {
		let mut client_el = VElement::new("article");
		client_el.children.push(VNode::Text("new".to_owned()));
		VNode::Element(Box::new(client_el))
	});

	assert_eq!(dom.stats().hydration_mismatches, 1);
	assert!(dom.to_html().contains("<article>new</article>"));

	let trail = flight_recorder::snapshot();
	assert!(
		trail
			.iter()
			.any(|ev| ev.tag.as_deref() == Some("dom.hydration_mismatch")),
		"expected dom.hydration_mismatch breadcrumb in {trail:?}"
	);
}

#[test]
fn islands_serialize_and_hydrate_from_json() {
	#[derive(Serialize, Deserialize)]
	struct CounterProps {
		initial: i32,
	}

	register_island("TestCounterIsland", |props: CounterProps| {
		let mut el = VElement::new("button");
		el.children
			.push(VNode::Text(format!("Count: {}", props.initial)));
		VNode::Element(Box::new(el))
	});

	let ssr_node = render_island(
		"TestCounterIsland",
		&CounterProps { initial: 7 },
		true,
		VNode::Text("Count: 7".to_owned()),
	);
	let markup = ssr_node.to_html_string();
	assert!(markup.contains("<lk-island "), "{markup}");
	assert!(
		markup.contains("data-lk-island=\"TestCounterIsland\""),
		"{markup}"
	);
	assert!(markup.contains("data-lk-lazy=\"true\""), "{markup}");
	assert!(markup.contains("Count: 7"), "{markup}");

	let hydrated = hydrate_island_from_json("TestCounterIsland", r#"{"initial":42}"#).unwrap();
	assert_eq!(hydrated.to_html_string(), "<button>Count: 42</button>");
}

#[test]
fn error_boundary_and_fallible_split_loader() {
	let recovered = error_boundary(
		|| -> Result<HtmlNode, &'static str> { Err("boom") },
		|err| html::p().text(format!("recovered: {err}")).into(),
	);
	assert_eq!(recovered.to_html_string(), "<p>recovered: boom</p>");

	let caught = error_boundary_catching(
		|| -> HtmlNode { panic!("kaboom") },
		|msg| html::span().text(format!("caught: {msg}")).into(),
	);
	assert_eq!(caught.to_html_string(), "<span>caught: kaboom</span>");

	let rt = tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.unwrap();
	let err = rt
		.block_on(load_split("chart_chunk", async {
			Err::<(), &str>("network offline")
		}))
		.unwrap_err();
	assert_eq!(err.chunk, "chart_chunk");
	assert!(err.to_string().contains("network offline"));
}

#[cfg(feature = "ssr")]
#[tokio::test]
async fn async_ssr_waits_for_suspense_flushes_meta_and_csp_nonces() {
	let loaded = Arc::new(leptoskit_reactive::sync::Mutex::new(None::<String>));
	let loaded_for_app = Arc::clone(&loaded);
	let started = Arc::new(AtomicUsize::new(0));
	let started_for_app = Arc::clone(&started);

	let options = SsrOptions::new(
		ShellOptions::new("cloud_app")
			.site_pkg_dir("admin/pkg")
			.islands(true)
			.csp_nonce("nonce-xyz-123")
			.lang("en-GB"),
	)
	.timeout(Duration::from_secs(2));

	let output = leptoskit_web::render_document_async(&options, move || {
		set_title("Async SSR Page");
		set_meta("description", "Zero-Tachys SSR");
		if let Some(meta) = MetaContext::current() {
			meta.set_html_attr("data-theme", "dark");
			meta.set_body_class("app-body");
		}

		let loaded_inner = Arc::clone(&loaded_for_app);
		let started_inner = Arc::clone(&started_for_app);
		suspense(
			|| html::p().text("Loading...").into(),
			move || {
				if let Some(data) = loaded_inner.lock().clone() {
					return html::main()
						.child(HtmlNode::native(View().class("p-2").child(Text(data))))
						.into();
				}
				if started_inner.fetch_add(1, Ordering::SeqCst) == 0
					&& let Some(ctx) = SuspenseContext::current()
				{
					let guard = ctx.increment();
					let shared = Owner::current_shared_context();
					let slot = Arc::clone(&loaded_inner);
					tokio::spawn(async move {
						tokio::time::sleep(Duration::from_millis(25)).await;
						*slot.lock() = Some("Settled From Async".to_owned());
						write_settled(shared.as_deref());
						drop(guard);
					});
				}
				html::p().text("Pending").into()
			},
		)
	})
	.await;

	assert!(output.settled);
	assert_eq!(output.hydration_entries, 1);
	assert!(
		output
			.html
			.starts_with("<!DOCTYPE html><html lang=\"en-GB\" data-theme=\"dark\">")
	);
	assert!(
		output.html.contains("<title>Async SSR Page</title>"),
		"{}",
		output.html
	);
	assert!(
		output.html.contains("content=\"Zero-Tachys SSR\""),
		"{}",
		output.html
	);
	assert!(
		output.html.contains("class=\"app-body\""),
		"{}",
		output.html
	);
	assert!(
		output.html.contains("nonce=\"nonce-xyz-123\""),
		"{}",
		output.html
	);
	assert!(output.html.contains("hydrate_islands"), "{}", output.html);

	assert!(
		output.html.contains("/admin/pkg/cloud_app.js"),
		"{}",
		output.html
	);
	assert!(
		output.html.contains("Settled From Async"),
		"{}",
		output.html
	);
	assert!(!output.html.contains("Loading..."), "{}", output.html);
}

#[cfg(feature = "axum")]
#[tokio::test]
async fn axum_router_handles_ssr_params_headers_and_redirects() {
	use axum::Router;
	use axum::body::Body;
	use axum::http::HeaderName;
	use axum::http::HeaderValue;
	use axum::http::Request;
	use axum::http::StatusCode;
	use http_body_util::BodyExt as _;
	use leptoskit_web::LeptoskitRoutes as _;
	use leptoskit_web::RequestParts;
	use leptoskit_web::ResponseOptions;
	use leptoskit_web::axum::normalize_axum_path;
	use leptoskit_web::redirect;
	use tower::ServiceExt as _;

	assert_eq!(
		normalize_axum_path("/users/:id/files/*rest"),
		"/users/{id}/files/{*rest}"
	);
	assert_eq!(normalize_axum_path("/"), "/");

	let options = SsrOptions::new(ShellOptions::new("my_app"));
	let app = Router::new().leptoskit_routes(options, ["/", "/users/:id", "/old"], || {
		let parts = RequestParts::current().expect("RequestParts in SSR context");
		match parts.path() {
			"/old" => {
				redirect("/new");
				html::div().text("redirecting").into()
			}
			path => {
				if let Some(resp) = ResponseOptions::current() {
					resp.set_status(StatusCode::ACCEPTED);
					resp.insert_header(
						HeaderName::from_static("x-leptoskit"),
						HeaderValue::from_static("zero-tachys"),
					);
				}

				html::h1().text(format!("Path: {path}")).into()
			}
		}
	});

	// Parameterized route returns custom status, header, and rendered HTML.
	let response = app
		.clone()
		.oneshot(
			Request::builder()
				.uri("/users/42")
				.body(Body::empty())
				.unwrap(),
		)
		.await
		.unwrap();
	assert_eq!(response.status(), StatusCode::ACCEPTED);
	assert_eq!(
		response.headers().get("x-leptoskit").unwrap(),
		"zero-tachys"
	);
	let body = response.into_body().collect().await.unwrap().to_bytes();
	let html = String::from_utf8(body.to_vec()).unwrap();
	assert!(html.contains("<h1>Path: /users/42</h1>"), "{html}");

	// Redirect route emits 302 Found + Location header.
	let redir = app
		.oneshot(Request::builder().uri("/old").body(Body::empty()).unwrap())
		.await
		.unwrap();
	assert_eq!(redir.status(), StatusCode::FOUND);
	assert_eq!(redir.headers().get("location").unwrap(), "/new");
}

#[test]
fn render_to_string_renders_fragment_cleanly() {
	let rendered = render_to_string(|| {
		HtmlNode::fragment([
			html::h2().text("Hello").into(),
			html::p().text("World").into(),
		])
	});
	assert_eq!(rendered, "<h2>Hello</h2><p>World</p>");
}

#[test]
fn overlay_dismiss_and_tree_scan_flags() {
	use leptoskit_native::FocusRequest;
	use leptoskit_native::RadioGroup;
	use leptoskit_native::Reveal;
	use leptoskit_native::ScrollAlign;
	use leptoskit_native::ScrollOffset;
	use leptoskit_native::components::Modal;
	use leptoskit_native::components::Popover;
	use leptoskit_native::components::Radio;
	use leptoskit_native::components::ScrollView;

	let owner = Owner::new();
	let (modal_open, popover_open, focus_req, reveal_req) = owner.with(|| {
		let focus_req = FocusRequest::new();
		focus_req.request();
		let reveal_req = Reveal::new();
		reveal_req.request();
		(
			RwSignal::new(true),
			RwSignal::new(true),
			focus_req,
			reveal_req,
		)
	});
	let dom = MemoryDom::new();

	let _handle = dom.mount_element(move || {
		View()
			.child(Button("Trigger").id("trigger"))
			.child(
				Radio(RadioGroup::new("plan").unwrap(), true)
					.aria_label("Starter")
					.test_id("radio"),
			)
			.child(
				ScrollView()
					.scroll_offset(ScrollOffset::new(0.0, 24.0))
					.child(
						Text("Target")
							.focus_on(focus_req)
							.reveal_on(reveal_req, ScrollAlign::Nearest),
					),
			)
			.child(
				Modal(modal_open.get())
					.test_id("modal")
					.on_dismiss(move || {
						modal_open.set(false);
					})
					.child(Text("Dialog body")),
			)
			.child(
				Popover("trigger", popover_open.get())
					.test_id("popover")
					.on_dismiss(move || {
						popover_open.set(false);
					})
					.child(Text("Popover body")),
			)
	});

	let scan = dom.last_scan();
	assert!(scan.has_overlays);
	assert!(scan.has_radios);
	assert!(scan.wants_focus);
	assert!(scan.scrolls);
	assert!(scan.reveals);
	assert!(scan.any());

	let modal_id = dom.find_by_testid("modal").unwrap();
	assert_eq!(
		dom.node_attr(modal_id, "data-lk-modal").as_deref(),
		Some("open")
	);
	assert_eq!(dom.dispatch_dismiss(modal_id), EventOutcome::Handled);
	assert!(!modal_open.get_untracked());
	assert_eq!(
		dom.node_attr(modal_id, "data-lk-modal").as_deref(),
		Some("closed")
	);

	let popover_id = dom.find_by_testid("popover").unwrap();
	assert_eq!(
		dom.node_attr(popover_id, "data-lk-popover").as_deref(),
		Some("open")
	);
	assert_eq!(dom.dispatch_dismiss(popover_id), EventOutcome::Handled);
	assert!(!popover_open.get_untracked());
	assert_eq!(
		dom.node_attr(popover_id, "data-lk-popover").as_deref(),
		Some("closed")
	);
}

#[test]
fn form_submit_dispatch_and_indeterminate_prop() {
	use leptoskit_native::FormMethod;
	use leptoskit_native::components::Form;

	let owner = Owner::new();
	let submits = owner.with(|| RwSignal::new(0_u32));
	let indeterminate = owner.with(|| RwSignal::new(true));
	let dom = MemoryDom::new();

	let _handle = dom.mount_element(move || {
		Form()
			.test_id("signup-form")
			.action("/signup")
			.method(FormMethod::Post)
			.on_submit(move || submits.set(submits.get_untracked() + 1))
			.child(
				Checkbox(false)
					.test_id("mixed-box")
					.name("items[]")
					.value("all")
					.indeterminate(indeterminate.get())
					.aria_label("Select all"),
			)
			.child(Button("Submit").submit().test_id("submit-btn"))
	});

	let form_id = dom.find_by_testid("signup-form").unwrap();
	let box_id = dom.find_by_testid("mixed-box").unwrap();
	let btn_id = dom.find_by_testid("submit-btn").unwrap();

	assert_eq!(
		dom.node_prop(box_id, "indeterminate").as_deref(),
		Some("true")
	);
	assert_eq!(dom.node_attr(btn_id, "type").as_deref(), Some("submit"));

	assert_eq!(dom.dispatch_submit(form_id), EventOutcome::Handled);
	assert_eq!(submits.get_untracked(), 1);

	indeterminate.set(false);
	assert_eq!(
		dom.node_prop(box_id, "indeterminate").as_deref(),
		Some("false")
	);
}

#[test]
fn controlled_select_updates_value_and_dispatches_change() {
	use leptoskit_native::components::Select;

	let owner = Owner::new();
	let selected = owner.with(|| RwSignal::new("starter".to_owned()));
	let dom = MemoryDom::new();

	let _handle = dom.mount_element(move || {
		Select()
			.test_id("plan-select")
			.name("plan")
			.aria_label("Plan")
			.value(selected.get())
			.option("starter", "Starter")
			.option("pro", "Pro")
			.option("team", "Team")
			.on_change(move |next| selected.set(next.to_owned()))
	});

	let select_id = dom.find_by_testid("plan-select").unwrap();
	assert_eq!(
		dom.node_prop(select_id, "value").as_deref(),
		Some("starter")
	);
	assert_eq!(dom.dispatch_input(select_id, "pro"), EventOutcome::Handled);
	assert_eq!(selected.get_untracked(), "pro");
	assert_eq!(dom.node_prop(select_id, "value").as_deref(), Some("pro"));
}

#[test]
fn controlled_number_color_and_file_inputs_dispatch_change() {
	use leptoskit_native::components::ColorPicker;
	use leptoskit_native::components::FileInput;
	use leptoskit_native::components::NumberInput;

	let owner = Owner::new();
	let amount = owner.with(|| RwSignal::new("10".to_owned()));
	let color = owner.with(|| RwSignal::new("#22c55e".to_owned()));
	let file_name = owner.with(|| RwSignal::new(String::new()));
	let dom = MemoryDom::new();

	let _handle = dom.mount_element(move || {
		View()
			.child(
				NumberInput()
					.test_id("amount-input")
					.aria_label("Amount")
					.min("0")
					.max("100")
					.step("5")
					.value(amount.get())
					.on_change(move |v| amount.set(v.to_owned())),
			)
			.child(
				ColorPicker()
					.test_id("color-input")
					.aria_label("Accent")
					.value(color.get())
					.on_change(move |v| color.set(v.to_owned())),
			)
			.child(
				FileInput()
					.test_id("file-input")
					.aria_label("Upload")
					.accept(".png")
					.value(file_name.get())
					.on_change(move |v| file_name.set(v.to_owned())),
			)
	});

	let num_id = dom.find_by_testid("amount-input").unwrap();
	let color_id = dom.find_by_testid("color-input").unwrap();
	let file_id = dom.find_by_testid("file-input").unwrap();

	assert_eq!(dom.dispatch_input(num_id, "25"), EventOutcome::Handled);
	assert_eq!(amount.get_untracked(), "25");
	assert_eq!(dom.node_prop(num_id, "value").as_deref(), Some("25"));

	assert_eq!(
		dom.dispatch_input(color_id, "#ef4444"),
		EventOutcome::Handled
	);
	assert_eq!(color.get_untracked(), "#ef4444");
	assert_eq!(dom.node_prop(color_id, "value").as_deref(), Some("#ef4444"));

	// File inputs never set DOM `.value` property directly, only `data-lk-value`.
	assert_eq!(dom.node_prop(file_id, "value"), None);
	assert_eq!(
		dom.dispatch_input(file_id, "report.png"),
		EventOutcome::Handled
	);
	assert_eq!(file_name.get_untracked(), "report.png");
	assert_eq!(
		dom.node_attr(file_id, "data-lk-value").as_deref(),
		Some("report.png")
	);
}

#[test]
fn fine_grained_bindings_update_dom_in_place_without_screen_rebuild() {
	let owner = Owner::new();
	let count = owner.with(|| RwSignal::new(0_u32));
	let bg = owner.with(|| RwSignal::new(Color::rgba(0x11, 0x22, 0x33, 0xff)));
	let fg = owner.with(|| RwSignal::new(Color::rgba(0xaa, 0xbb, 0xcc, 0xff)));
	let opacity = owner.with(|| RwSignal::new(1.0_f32));
	let input_val = owner.with(|| RwSignal::new("hello".to_owned()));
	let checked = owner.with(|| RwSignal::new(false));
	let enabled = owner.with(|| RwSignal::new(true));

	let hidden = owner.with(|| RwSignal::new(false));
	let screen_builds = Arc::new(AtomicUsize::new(0));
	let builds_ref = Arc::clone(&screen_builds);

	let dom = MemoryDom::new();
	let handle = dom.mount_element(move || {
		builds_ref.fetch_add(1, Ordering::Relaxed);
		View()
			.test_id("card")
			.bind_background(move || bg.get())
			.bind_opacity(move || opacity.get())
			.bind_hidden(move || hidden.get())
			.child(
				Text(move || format!("Count: {}", count.get()))
					.test_id("counter-label")
					.bind_color(move || fg.get()),
			)
			.child(
				TextInput()
					.test_id("bound-input")
					.aria_label("Name")
					.bind_value(move || input_val.get())
					.bind_enabled(move || enabled.get()),
			)
			.child(
				Checkbox(false)
					.test_id("bound-check")
					.aria_label("Agree")
					.bind_checked(move || checked.get()),
			)
	});

	assert_eq!(screen_builds.load(Ordering::Relaxed), 1);
	assert_eq!(dom.stats().commits, 1);
	assert!(dom.to_html().contains("Count: 0"));

	let card_id = dom.find_by_testid("card").unwrap();
	let label_id = dom.find_by_testid("counter-label").unwrap();
	let input_id = dom.find_by_testid("bound-input").unwrap();
	let check_id = dom.find_by_testid("bound-check").unwrap();

	// Mutating every bound signal must patch only the targeted leaf nodes
	// with ZERO screen rebuilds (`screen_builds == 1`, `commits == 1`).
	count.set(42);
	bg.set(Color::rgba(0xfe, 0xdc, 0xba, 0xff));
	fg.set(Color::rgba(0x01, 0x02, 0x03, 0xff));
	opacity.set(0.5);
	input_val.set("world".to_owned());
	checked.set(true);
	enabled.set(false);
	hidden.set(true);

	assert_eq!(screen_builds.load(Ordering::Relaxed), 1);
	assert_eq!(dom.stats().commits, 1);
	assert!(dom.to_html().contains("Count: 42"));
	assert!(dom.node_attr(card_id, "style").is_some_and(
		|s| s.contains("background-color:#fedcbaff")
			&& s.contains("opacity:0.5")
			&& s.contains("display:none")
	));
	assert_eq!(
		dom.node_attr(card_id, "aria-hidden").as_deref(),
		Some("true")
	);
	assert!(
		dom.node_attr(label_id, "style")
			.is_some_and(|s| s.contains("color:#010203ff"))
	);
	assert_eq!(dom.node_prop(input_id, "value").as_deref(), Some("world"));
	assert_eq!(
		dom.node_attr(input_id, "aria-disabled").as_deref(),
		Some("true")
	);

	assert!(dom.node_attr(input_id, "disabled").is_some());
	assert_eq!(dom.node_prop(check_id, "checked").as_deref(), Some("true"));

	// Bound text must remain XSS-escaped when serialized to HTML.
	count.set(7);
	let xss_val = "<script>alert(1)</script>";
	input_val.set(xss_val.to_owned());
	let html = dom.to_html();
	assert!(!html.contains("<script>alert(1)</script>"), "{html}");

	// Dropping the mount handle disposes all binding effects cleanly.
	drop(handle);
	let updates_before = dom.stats().text_updates;
	count.set(999);
	assert_eq!(dom.stats().text_updates, updates_before);
}

/// A run that turns bold gets a class and its rule, and one that turns plain
/// again loses the class.
#[test]
fn a_run_changes_its_style_in_place() {
	let bold = Owner::new().with(|| RwSignal::new(false));
	let dom = MemoryDom::new();
	let handle = dom.mount_element(move || {
		let run = TextSpan::new("total");
		let run = if bold.get() { run.bold() } else { run };
		View().child(Text("").spans([TextSpan::new("The "), run]))
	});
	let plain = "<span>The </span><span>total</span>";
	assert!(dom.to_html().contains(plain), "{}", dom.to_html());

	bold.set(true);
	let html = dom.to_html();
	assert!(!html.contains(" style="), "{html}");
	let (before, _) = html.split_once("\">total<").expect("a styled run");
	let (_, class) = before.rsplit_once("class=\"").expect("a class");
	let rule = format!(".{class}{{font-weight:700;}}");
	assert!(dom.stylesheet().contains(&rule), "{rule} in {html}");

	bold.set(false);
	assert!(dom.to_html().contains(plain), "{}", dom.to_html());
	handle.dispose();
}

#[test]
fn fine_grained_bindings_outperform_full_tree_rebuilds() {
	let owner = Owner::new();
	let coarse_sig = owner.with(|| RwSignal::new(0_u32));
	let fine_sig = owner.with(|| RwSignal::new(0_u32));
	let coarse_dom = MemoryDom::new();
	let fine_dom = MemoryDom::new();

	// 128-node screen with one changing label.
	let _coarse_handle = coarse_dom.mount_element(move || {
		let mut root = View().class("p-4 gap-2");
		for i in 0..120 {
			root = root.child(Text(format!("Static row #{i}")).class("text-sm"));
		}

		root.child(Text(format!("Live: {}", coarse_sig.get())).test_id("live"))
	});
	let _fine_handle = fine_dom.mount_element(move || {
		let mut root = View().class("p-4 gap-2");
		for i in 0..120 {
			root = root.child(Text(format!("Static row #{i}")).class("text-sm"));
		}

		root.child(Text(move || format!("Live: {}", fine_sig.get())).test_id("live"))
	});

	let iterations = 200_u32;
	let t0 = std::time::Instant::now();

	for i in 1..=iterations {
		coarse_sig.set(i);
	}

	let coarse_elapsed = t0.elapsed();

	let t1 = std::time::Instant::now();

	for i in 1..=iterations {
		fine_sig.set(i);
	}

	let fine_elapsed = t1.elapsed();

	assert_eq!(coarse_dom.stats().commits, (iterations as usize) + 1);
	assert_eq!(fine_dom.stats().commits, 1);
	assert_eq!(fine_dom.stats().text_updates, iterations as usize);
	assert!(fine_dom.to_html().contains("Live: 200"));
	assert!(
		fine_elapsed < coarse_elapsed,
		"expected fine-grained bindings ({fine_elapsed:?}) to be faster than full-tree rebuilds ({coarse_elapsed:?})"
	);
}

#[test]
fn memory_dom_dispatches_pointer_hover_wheel_context_and_layout_events() {
	use std::sync::Mutex;

	use leptoskit_native::LayoutRect;
	use leptoskit_native::NativeEvent;
	use leptoskit_native::PointerEvent;
	use leptoskit_native::PointerKind;
	use leptoskit_native::PointerPhase;
	use leptoskit_native::WheelEvent;

	let log: Arc<Mutex<Vec<&'static str>>> = Arc::new(Mutex::new(Vec::new()));
	let log_parent_ptr = Arc::clone(&log);
	let log_parent_hover = Arc::clone(&log);
	let log_parent_wheel = Arc::clone(&log);
	let log_parent_ctx = Arc::clone(&log);
	let log_child_hover = Arc::clone(&log);
	let log_child_layout = Arc::clone(&log);

	let dom = MemoryDom::new();
	let _handle = dom.mount_element(move || {
		let log_parent_ptr = Arc::clone(&log_parent_ptr);
		let log_parent_hover = Arc::clone(&log_parent_hover);
		let log_parent_wheel = Arc::clone(&log_parent_wheel);
		let log_parent_ctx = Arc::clone(&log_parent_ctx);
		let log_child_hover = Arc::clone(&log_child_hover);
		let log_child_layout = Arc::clone(&log_child_layout);
		View()
			.test_id("parent")
			.on_pointer(move |_| {
				log_parent_ptr.lock().unwrap().push("parent-ptr");
				EventOutcome::Handled
			})
			.on_hover(move |_| {
				log_parent_hover.lock().unwrap().push("parent-hover");
			})
			.on_wheel(move |_| {
				log_parent_wheel.lock().unwrap().push("parent-wheel");
				EventOutcome::Handled
			})
			.on_context_menu(move |_, _| {
				log_parent_ctx.lock().unwrap().push("parent-ctx");
				EventOutcome::Handled
			})
			.child(
				View()
					.test_id("child")
					.on_hover(move |entered| {
						log_child_hover.lock().unwrap().push(if entered {
							"child-enter"
						} else {
							"child-leave"
						});
					})
					.on_layout(move |_| {
						log_child_layout.lock().unwrap().push("child-layout");
					}),
			)
	});

	let child = dom.find_by_testid("child").unwrap();

	// Hover and Layout stay on target and never bubble to parent.
	assert_eq!(
		dom.dispatch_event(child, &NativeEvent::Hover { entered: true }),
		EventOutcome::Handled
	);
	assert_eq!(
		dom.dispatch_event(
			child,
			&NativeEvent::Layout(LayoutRect {
				x: 0.0,
				y: 0.0,
				width: 100.0,
				height: 40.0,
			})
		),
		EventOutcome::Handled
	);

	// Pointer, Wheel, and ContextMenu bubble from child to parent.
	assert_eq!(
		dom.dispatch_event(
			child,
			&NativeEvent::Pointer(PointerEvent {
				phase: PointerPhase::Down,
				x: 10.0,
				y: 12.0,
				local_x: 5.0,
				local_y: 6.0,
				pointer_id: 1,
				kind: PointerKind::Mouse,
				button: 0,
				pressure: 0.5,
			})
		),
		EventOutcome::Handled
	);
	assert_eq!(
		dom.dispatch_event(
			child,
			&NativeEvent::Wheel(WheelEvent {
				delta_x: 0.0,
				delta_y: 24.0,
				ctrl: false,
				shift: false,
				alt: false,
				meta: false,
			})
		),
		EventOutcome::Handled
	);
	assert_eq!(
		dom.dispatch_event(child, &NativeEvent::ContextMenu { x: 8.0, y: 9.0 }),
		EventOutcome::Handled
	);

	assert_eq!(
		*log.lock().unwrap(),
		vec![
			"child-enter",
			"child-layout",
			"parent-ptr",
			"parent-wheel",
			"parent-ctx"
		]
	);
}

#[test]
fn memory_dom_error_boundary_and_suspense_recover_reactively() {
	use leptoskit_native::ErrorBoundary;
	use leptoskit_native::Suspense;

	let owner = Owner::new();
	let state = owner.with(|| RwSignal::new(Ok::<&'static str, &'static str>("ok")));
	let pending = owner.with(|| RwSignal::new(None::<&'static str>));

	let dom = MemoryDom::new();
	let _handle = dom.mount_element(move || {
		View()
			.child(ErrorBoundary(
				move || state.get().map(Text),
				|err| Text(format!("err:{err}")),
			))
			.child(Suspense(
				|| Text("waiting"),
				move || pending.get().map(Text),
			))
	});

	let html = dom.to_html();
	assert!(html.contains("ok") && html.contains("waiting"), "{html}");

	state.set(Err("timeout"));
	pending.set(Some("done"));
	let html = dom.to_html();
	assert!(
		html.contains("err:timeout") && html.contains("done"),
		"{html}"
	);

	state.set(Ok("back"));
	let html = dom.to_html();
	assert!(
		html.contains("back") && !html.contains("err:timeout"),
		"{html}"
	);
}

#[test]
fn fine_grained_for_region_reuses_keyed_nodes_without_screen_rebuild() {
	use leptoskit_native::reactive::For;

	let owner = Owner::new();
	let items = owner.with(|| RwSignal::new(vec!["a", "b", "c", "d"]));
	let screen_builds = Arc::new(AtomicUsize::new(0));
	let builds_ref = Arc::clone(&screen_builds);
	let region_runs = Arc::new(AtomicUsize::new(0));
	let region_runs_ref = Arc::clone(&region_runs);

	let dom = MemoryDom::new();
	let handle = dom.mount_element(move || {
		builds_ref.fetch_add(1, Ordering::Relaxed);
		let runs = Arc::clone(&region_runs_ref);
		View().test_id("root").child(
			For(
				move || {
					runs.fetch_add(1, Ordering::Relaxed);
					items.get()
				},
				|item| *item,
				|item| View().test_id(format!("row-{item}")).child(Text(item)),
			)
			.test_id("for-list"),
		)
	});

	assert_eq!(screen_builds.load(Ordering::Relaxed), 1);
	assert_eq!(dom.stats().commits, 1);

	let row_a = dom.find_by_testid("row-a").unwrap();
	let row_b = dom.find_by_testid("row-b").unwrap();
	let row_c = dom.find_by_testid("row-c").unwrap();
	let row_d = dom.find_by_testid("row-d").unwrap();
	let created_before_reorder = dom.stats().nodes_created;

	// Reordering keyed `For` items moves only the out-of-order row and creates zero nodes,
	// without rebuilding the enclosing screen.
	items.set(vec!["d", "a", "b", "c"]);
	assert_eq!(screen_builds.load(Ordering::Relaxed), 1);
	assert_eq!(dom.stats().commits, 1);
	assert_eq!(dom.find_by_testid("row-a").unwrap(), row_a);
	assert_eq!(dom.find_by_testid("row-b").unwrap(), row_b);
	assert_eq!(dom.find_by_testid("row-c").unwrap(), row_c);
	assert_eq!(dom.find_by_testid("row-d").unwrap(), row_d);
	assert_eq!(dom.stats().nodes_created, created_before_reorder);
	assert_eq!(dom.stats().nodes_moved, 1);
	let list_id = dom.find_by_testid("for-list").unwrap();
	assert_eq!(dom.children_of(list_id), vec![row_d, row_a, row_b, row_c]);

	// Inserting and deleting inside `For` updates only that region.
	items.set(vec!["d", "b", "e"]);
	assert_eq!(screen_builds.load(Ordering::Relaxed), 1);
	assert_eq!(dom.stats().commits, 1);
	assert!(dom.find_by_testid("row-a").is_none());
	assert!(dom.find_by_testid("row-e").is_some());

	// Disposing the mount handle disposes child region effects (no signal leaks).
	drop(handle);
	let runs_after_drop = region_runs.load(Ordering::Relaxed);
	items.set(vec!["x", "y"]);
	assert_eq!(region_runs.load(Ordering::Relaxed), runs_after_drop);
	assert_eq!(screen_builds.load(Ordering::Relaxed), 1);
}

#[test]
fn fine_grained_show_error_boundary_and_suspense_regions_isolate_updates() {
	use leptoskit_native::ErrorBoundary;
	use leptoskit_native::Suspense;
	use leptoskit_native::reactive::Show;

	let owner = Owner::new();
	let show_banner = owner.with(|| RwSignal::new(false));
	let boundary_state = owner.with(|| RwSignal::new(Ok::<&'static str, &'static str>("ok")));
	let pending = owner.with(|| RwSignal::new(None::<&'static str>));

	let screen_builds = Arc::new(AtomicUsize::new(0));
	let builds_ref = Arc::clone(&screen_builds);

	let dom = MemoryDom::new();
	let handle = dom.mount_element(move || {
		builds_ref.fetch_add(1, Ordering::Relaxed);
		View()
			.test_id("root")
			.child(
				Show(
					move || show_banner.get(),
					|| {
						Text("dynamic banner")
							.test_id("banner")
							.class("text-[#123456]")
					},
				)
				.test_id("show-slot"),
			)
			.child(ErrorBoundary(
				move || boundary_state.get().map(Text),
				|err| Text(format!("err:{err}")),
			))
			.child(Suspense(
				|| Text("loading"),
				move || pending.get().map(Text),
			))
	});

	assert_eq!(screen_builds.load(Ordering::Relaxed), 1);
	assert_eq!(dom.stats().commits, 1);
	assert!(!dom.stylesheet().contains("#123456"));

	// Toggling `Show` introduces a new CSS scope into `dom.stylesheet()` incrementally.
	show_banner.set(true);
	assert_eq!(screen_builds.load(Ordering::Relaxed), 1);
	assert_eq!(dom.stats().commits, 1);
	assert!(dom.find_by_testid("banner").is_some());
	assert!(
		dom.stylesheet().contains("rgb(18, 52, 86)") || dom.stylesheet().contains("#123456"),
		"expected newly mounted region CSS in stylesheet: {}",
		dom.stylesheet()
	);

	// Updating `ErrorBoundary` and `Suspense` leaves the enclosing screen untouched.
	boundary_state.set(Err("offline"));
	pending.set(Some("ready"));
	assert_eq!(screen_builds.load(Ordering::Relaxed), 1);
	assert_eq!(dom.stats().commits, 1);
	let html = dom.to_html();
	assert!(
		html.contains("err:offline") && html.contains("ready"),
		"{html}"
	);

	drop(handle);
	show_banner.set(false);
	boundary_state.set(Ok("recovered"));
	pending.set(None);
	assert_eq!(screen_builds.load(Ordering::Relaxed), 1);
}

#[test]
fn parse_hydration_payload_matches_serde_json_for_escapes_and_unicode() {
	use std::collections::BTreeMap;

	use leptoskit_web::dom::parse_hydration_payload;

	let mut source = BTreeMap::new();
	source.insert(0_u64, String::new());
	source.insert(
		1,
		String::from(r#"{"nested":"quote \" slash \\ line\n\t\r"}"#),
	);
	source.insert(
		42,
		String::from("emoji: 🚀 café \u{0008}\u{000C} </script>"),
	);
	let encoded = serde_json::to_string(&source).unwrap();
	let parsed = parse_hydration_payload(&encoded);
	assert_eq!(parsed.len(), source.len());
	for (k, v) in source {
		assert_eq!(parsed.get(&k).map(String::as_str), Some(v.as_str()));
	}

	// Surrogate pair escape emitted by non-Rust encoders.
	let surrogate = parse_hydration_payload(r#" { "7" : "hi \uD83D\uDE80" } "#);
	assert_eq!(surrogate.get(&7).map(String::as_str), Some("hi 🚀"));

	// Raw JSON values (objects, arrays, numbers, booleans, null) decode verbatim.
	let raw = parse_hydration_payload(r#"{"1":123,"2":{"ok":true},"3":[1,null]}"#);
	assert_eq!(raw.get(&1).map(String::as_str), Some("123"));
	assert_eq!(raw.get(&2).map(String::as_str), Some(r#"{"ok":true}"#));
	assert_eq!(raw.get(&3).map(String::as_str), Some("[1,null]"));

	// Empty and malformed inputs fall back to empty map without panicking.
	assert!(parse_hydration_payload("{}").is_empty());
	assert!(parse_hydration_payload("not json").is_empty());
	assert!(parse_hydration_payload(r#"{"bad":"key"}"#).is_empty());
	assert!(parse_hydration_payload(r#"{"1":tru}"#).is_empty());
	assert!(parse_hydration_payload(r#"{"1":01}"#).is_empty());
	assert!(parse_hydration_payload(r#"{"1":}"#).is_empty());
}

#[test]
fn shell_options_links_static_tailwind_stylesheet_when_enabled() {
	let without = ShellOptions::new("demo")
		.hydration_scripts()
		.to_html_string();
	assert!(!without.contains("leptoskit-tailwind.css"), "{without}");

	let with = ShellOptions::new("demo")
		.site_pkg_dir("assets/pkg")
		.static_tailwind(true)
		.hydration_scripts()
		.to_html_string();
	assert!(
		with.contains(r#"<link rel="stylesheet" href="/assets/pkg/leptoskit-tailwind.css">"#),
		"{with}"
	);
}

/// A folder of the test's own, removed when the test ends.
struct SiteRoot(std::path::PathBuf);

impl SiteRoot {
	fn new(name: &str) -> Self {
		let path = std::env::temp_dir().join(format!("{name}-{}", std::process::id()));
		std::fs::create_dir_all(&path).expect("the site root");
		Self(path)
	}

	fn write_head(&self, html: &str) -> std::path::PathBuf {
		let path = self.0.join("leptoskit-head.html");
		std::fs::write(&path, html).expect("the fragment");
		path
	}
}

impl Drop for SiteRoot {
	fn drop(&mut self) {
		let _ = std::fs::remove_dir_all(&self.0);
	}
}

#[test]
fn documents_start_with_the_theme_the_build_wrote() {
	let site = SiteRoot::new("leptoskit-theme-head");
	let file = site.write_head(
		"<link rel=\"preload\" href=\"/assets/hand.ttf\" as=\"font\" \
		 /><style>:root{--brand:#e4572e;}</style><script>document.fonts</script>",
	);
	let render = |options: &SsrOptions| {
		render_document_sync(
			options,
			|| {},
			|| {
				if let Some(meta) = MetaContext::current() {
					meta.add_head_node(html::style().raw_html(RawHtml::trusted("body{margin:0}")));
				}
				html::main().text("Hello").into()
			},
		)
		.html
	};

	let options = SsrOptions::new(ShellOptions::new("demo").theme_head_file(&file));
	let html = render(&options);
	let theme = html
		.find("<style>:root{--brand:#e4572e;}</style>")
		.unwrap_or_else(|| panic!("the theme is not in {html}"));
	assert!(html.contains("href=\"/assets/hand.ttf\""), "{html}");
	assert!(
		theme < html.find("body{margin:0}").expect("the app's own style"),
		"the app's styles come later, so they can override the theme: {html}"
	);
	assert!(theme < html.find("</head>").expect("a head"), "{html}");

	// A policy that only allows what has a nonce allows these.
	let strict = SsrOptions::new(
		ShellOptions::new("demo")
			.theme_head_file(&file)
			.csp_nonce("n0nce"),
	);
	let html = render(&strict);
	assert!(
		html.contains(
			"<style nonce=\"n0nce\">:root{--brand:#e4572e;}</style><script \
			 nonce=\"n0nce\">document.fonts</script>"
		),
		"{html}"
	);

	// `leptoskit dev` writes the file again on a `[theme]` edit, and the
	// server that is already running serves the new one.
	site.write_head("<style>:root{--brand:rebeccapurple;}</style>");
	let html = render(&options);
	assert!(html.contains("--brand:rebeccapurple;"), "{html}");
	assert!(!html.contains("#e4572e"), "{html}");

	// An app that drops its theme has no file, and that is not an error.
	std::fs::remove_file(&file).expect("the fragment");
	assert!(!render(&options).contains("--brand"));
}
