//! The tablebench client: the leptoskit runtime benchmark app.
//!
//! A keyed table with the js-framework-benchmark scenario set — create rows,
//! partial update, swap, remove, select, append, clear — plus an increment
//! button for click throughput. Every scenario is a real DOM button whose
//! handler mutates signals, so the measured path is the one a user hits.
//!
//! Each row's label is its own signal: the keyed list reuses nodes by key
//! and does not re-run children for unchanged keys, so fine-grained updates
//! ride the row's own reactivity instead of rebuilding the list. Labels come
//! from the shared `bench.js` glue so every framework renders byte-identical
//! text for the same row id.

use std::cell::RefCell;
use std::collections::HashMap;
use std::collections::HashSet;
use std::rc::Rc;

use leptoskit_reactive::Dispose as _;
use leptoskit_reactive::Get as _;
use leptoskit_reactive::GetUntracked as _;
use leptoskit_reactive::Owner;
use leptoskit_reactive::RenderEffect;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set as _;
use leptoskit_reactive::Update as _;
use leptoskit_reactive::With as _;
use leptoskit_reactive::WithUntracked as _;
use leptoskit_reactive::batch;
use leptoskit_reactive::on_cleanup;
use leptoskit_reactive::untrack;
use leptoskit_web::MountedHandle;
use send_wrapper::SendWrapper;
use wasm_bindgen::JsCast as _;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen]
extern "C" {
	#[wasm_bindgen(js_namespace = ["window", "__bench"], js_name = labelFor)]
	fn label_for(id: u32) -> String;

	#[wasm_bindgen(js_namespace = ["window", "__bench"])]
	fn mounted();
}

/// One keyed row: a stable id and a fine-grained label signal.
#[derive(Clone, Copy)]
struct Row {
	id: u32,
	label: RwSignal<String>,
}

/// Rendered into the DOM so the build-speed benchmark's incremental scenario
/// can rewrite it and produce a genuinely different wasm module: a comment
/// edit would compile to identical bytes and the pipeline would, correctly,
/// skip wasm-bindgen.
const BENCH_STAMP: &str = "stamp-0";

/// Builds `count` rows starting at `start`, with labels from the shared glue.
fn build_rows(start: u32, count: u32) -> Vec<Row> {
	(start..start + count)
		.map(|id| Row {
			id,
			label: RwSignal::new(label_for(id)),
		})
		.collect()
}

struct RowEntry {
	owner: Owner,
	label: RwSignal<String>,
	tr: web_sys::Element,
}

struct TableState {
	order: Vec<u32>,
	entries: HashMap<u32, RowEntry>,
}

fn attach_click(target: &web_sys::Element, mut handler: impl FnMut() + 'static) {
	let closure = Closure::<dyn FnMut(web_sys::Event)>::new(move |_| handler());
	let _ = target.add_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
	let guard = SendWrapper::new((target.clone(), closure));
	on_cleanup(move || {
		let (target, closure) = guard.take();
		let _ =
			target.remove_event_listener_with_callback("click", closure.as_ref().unchecked_ref());
	});
}

fn add_button(
	doc: &web_sys::Document,
	parent: &web_sys::Element,
	id: &str,
	label: &str,
	on_click: impl FnMut() + 'static,
) {
	let button = doc.create_element("button").expect("create button");
	let _ = button.set_attribute("id", id);
	button.set_text_content(Some(label));
	attach_click(&button, on_click);
	let _ = parent.append_child(&button);
}

fn create_row_entry(
	doc: &web_sys::Document,
	row: Row,
	selected: RwSignal<Option<u32>>,
) -> RowEntry {
	let owner = Owner::new_root(None);
	let tr = owner.with(|| {
		let tr = doc.create_element("tr").expect("create tr");
		let id_text = row.id.to_string();
		let _ = tr.set_attribute("data-id", &id_text);
		tr.set_class_name(if selected.get_untracked() == Some(row.id) {
			"row selected"
		} else {
			"row"
		});

		let td_id = doc.create_element("td").expect("create td");
		td_id.set_class_name("col-id");
		td_id.set_text_content(Some(&id_text));
		let _ = tr.append_child(&td_id);

		let td_label = doc.create_element("td").expect("create td");
		td_label.set_class_name("col-label");
		let label_text = doc.create_text_node("");
		let _ = td_label.append_child(&label_text);
		let row_id = row.id;
		attach_click(&td_label, move || selected.set(Some(row_id)));

		let label_node = SendWrapper::new(label_text);
		let label_signal = row.label;
		RenderEffect::new(move |_| {
			label_signal.with(|text| label_node.set_data(text));
		});

		let _ = tr.append_child(&td_label);
		tr
	});

	RowEntry {
		owner,
		label: row.label,
		tr,
	}
}

fn longest_increasing_subsequence(pairs: &[(usize, usize)]) -> HashSet<usize> {
	let n = pairs.len();
	let mut result = HashSet::new();

	if n == 0 {
		return result;
	}

	let mut tails: Vec<usize> = Vec::with_capacity(n);
	let mut prev: Vec<Option<usize>> = vec![None; n];

	for i in 0..n {
		let val = pairs[i].1;
		let pos = tails.partition_point(|&tail_i| pairs[tail_i].1 < val);

		if pos > 0 {
			prev[i] = Some(tails[pos - 1]);
		}

		if pos == tails.len() {
			tails.push(i);
		} else {

			tails[pos] = i;
		}
	}

	let mut cur = tails.last().copied();

	while let Some(idx) = cur {
		result.insert(pairs[idx].0);
		cur = prev[idx];
	}

	result
}

fn reconcile_rows(
	doc: &web_sys::Document,
	tbody: &web_sys::Element,
	state: &mut TableState,
	next_rows: &[Row],
	selected: RwSignal<Option<u32>>,
) {
	if next_rows.is_empty() {
		if !state.order.is_empty() {
			tbody.set_text_content(Some(""));

			for (_, entry) in state.entries.drain() {
				entry.owner.dispose();
				entry.label.dispose();
			}

			state.order.clear();
		}

		return;
	}

	// Fast path: fresh creation into an empty table.
	if state.order.is_empty() {
		let frag = doc.create_document_fragment();
		state.entries.reserve(next_rows.len());
		state.order.reserve(next_rows.len());

		for &row in next_rows {
			let entry = create_row_entry(doc, row, selected);
			let _ = frag.append_child(&entry.tr);
			state.entries.insert(row.id, entry);

			state.order.push(row.id);
		}

		let _ = tbody.append_child(&frag);

		return;
	}

	// Fast path: pure append onto the existing prefix.
	if next_rows.len() > state.order.len()
		&& state
			.order
			.iter()
			.enumerate()
			.all(|(idx, &id)| next_rows[idx].id == id)
	{
		let start = state.order.len();
		let frag = doc.create_document_fragment();
		state.entries.reserve(next_rows.len() - start);
		state.order.reserve(next_rows.len() - start);

		for &row in &next_rows[start..] {
			let entry = create_row_entry(doc, row, selected);

			let _ = frag.append_child(&entry.tr);
			state.entries.insert(row.id, entry);
			state.order.push(row.id);
		}

		let _ = tbody.append_child(&frag);

		return;
	}

	let next_ids: HashSet<u32> = next_rows.iter().map(|row| row.id).collect();

	if state.order.iter().all(|id| !next_ids.contains(id)) {
		tbody.set_text_content(Some(""));

		for (_, entry) in state.entries.drain() {
			entry.owner.dispose();
			entry.label.dispose();
		}

		state.order.clear();
		let frag = doc.create_document_fragment();

		state.entries.reserve(next_rows.len());
		state.order.reserve(next_rows.len());

		for &row in next_rows {
			let entry = create_row_entry(doc, row, selected);
			let _ = frag.append_child(&entry.tr);
			state.entries.insert(row.id, entry);
			state.order.push(row.id);
		}

		let _ = tbody.append_child(&frag);

		return;
	}

	let mut old_pos: HashMap<u32, usize> = HashMap::with_capacity(state.order.len());
	let mut surviving_idx = 0usize;

	for &id in &state.order {
		if next_ids.contains(&id) {
			old_pos.insert(id, surviving_idx);
			surviving_idx += 1;
		} else if let Some(entry) = state.entries.remove(&id) {
			let _ = tbody.remove_child(&entry.tr);

			entry.owner.dispose();
			entry.label.dispose();
		}
	}

	let matched_seq: Vec<(usize, usize)> = next_rows
		.iter()
		.enumerate()
		.filter_map(|(new_idx, row)| old_pos.get(&row.id).map(|&old_idx| (new_idx, old_idx)))
		.collect();
	let lis = longest_increasing_subsequence(&matched_seq);

	let mut anchor: Option<web_sys::Node> = None;

	for (new_idx, &row) in next_rows.iter().enumerate().rev() {
		let tr_node: web_sys::Node = if let Some(entry) = state.entries.get(&row.id) {
			let node: web_sys::Node = entry.tr.clone().into();

			if !lis.contains(&new_idx) {
				let _ = tbody.insert_before(&node, anchor.as_ref());
			}

			node
		} else {

			let entry = create_row_entry(doc, row, selected);
			let node: web_sys::Node = entry.tr.clone().into();
			let _ = tbody.insert_before(&node, anchor.as_ref());
			state.entries.insert(row.id, entry);
			node
		};

		anchor = Some(tr_node);
	}

	state.order.clear();
	state.order.extend(next_rows.iter().map(|row| row.id));
}

/// Mounts the benchmark interface into `document.body`.
fn mount_table_bench() {
	let doc = web_sys::window()
		.expect("browser window")
		.document()
		.expect("browser document");
	let body = doc.body().expect("document.body");

	let rows = RwSignal::new(Vec::<Row>::new());
	let next_id = RwSignal::new(1_u32);
	let selected = RwSignal::new(None::<u32>);
	let count = RwSignal::new(0_u32);

	let create = move |total: u32| {
		let start = next_id.get_untracked();
		rows.set(build_rows(start, total));
		next_id.set(start + total);
	};
	let append = move |total: u32| {
		let start = next_id.get_untracked();
		let extra = build_rows(start, total);
		rows.update(|current| current.extend(extra));
		next_id.set(start + total);
	};

	let controls = doc.create_element("div").expect("create div");
	let _ = controls.set_attribute("id", "controls");
	let _ = controls.set_attribute("data-stamp", BENCH_STAMP);

	add_button(&doc, &controls, "create-1000", "create 1000", move || {
		create(1000);
	});
	add_button(&doc, &controls, "create-10000", "create 10000", move || {
		create(10000);
	});
	add_button(&doc, &controls, "append-1000", "append 1000", move || {
		append(1000);
	});
	add_button(
		&doc,
		&controls,
		"update-every-10th",
		"update every 10th",
		move || {
			batch(|| {
				rows.with_untracked(|current| {
					for row in current.iter().step_by(10) {
						row.label.update(|label| {
							label.push_str(" !!!");
						});
					}
				});
			});
		},
	);
	add_button(&doc, &controls, "swap-rows", "swap rows", move || {
		rows.update(|current| {
			if current.len() > 998 {
				current.swap(1, 998);
			}
		});
	});
	add_button(&doc, &controls, "remove-row", "remove row", move || {
		rows.update(|current| {
			if current.len() > 500 {
				current.remove(500);
			}
		});
	});
	add_button(&doc, &controls, "select-row", "select row", move || {
		selected.set(rows.with_untracked(|current| current.get(42).map(|row| row.id)));
	});
	add_button(&doc, &controls, "clear", "clear", move || {
		rows.set(Vec::new());
	});

	add_button(&doc, &controls, "increment", "increment", move || {
		count.update(|value| *value += 1);
	});

	let count_span = doc.create_element("span").expect("create span");
	let _ = count_span.set_attribute("id", "count-label");
	let _ = count_span.append_child(&doc.create_text_node("count: "));
	let count_text = doc.create_text_node("0");
	let _ = count_span.append_child(&count_text);
	let _ = controls.append_child(&count_span);

	let count_node = SendWrapper::new(count_text);
	RenderEffect::new(move |_| {
		count_node.set_data(&count.get().to_string());
	});

	let selected_span = doc.create_element("span").expect("create span");
	let _ = selected_span.set_attribute("id", "selected-label");
	let _ = selected_span.append_child(&doc.create_text_node("selected: "));
	let selected_text = doc.create_text_node("none");
	let _ = selected_span.append_child(&selected_text);
	let _ = controls.append_child(&selected_span);

	let selected_node = SendWrapper::new(selected_text);
	RenderEffect::new(move |_| {
		let text = selected
			.get()
			.and_then(|id| {
				rows.with(|current| {
					current
						.iter()
						.find(|row| row.id == id)
						.map(|row| row.label.get())
				})
			})
			.unwrap_or_else(|| "none".to_owned());
		selected_node.set_data(&text);
	});

	let table = doc.create_element("table").expect("create table");
	let tbody = doc.create_element("tbody").expect("create tbody");
	let _ = tbody.set_attribute("id", "tbody");
	let _ = table.append_child(&tbody);

	let table_state = Rc::new(RefCell::new(TableState {
		order: Vec::new(),
		entries: HashMap::new(),
	}));

	let rows_state = SendWrapper::new(Rc::clone(&table_state));
	let rows_doc = SendWrapper::new(doc);
	let rows_tbody = SendWrapper::new(tbody);
	RenderEffect::new(move |_| {
		rows.with(|current| {
			untrack(|| {
				let mut state = rows_state.borrow_mut();
				reconcile_rows(&rows_doc, &rows_tbody, &mut state, current, selected);
			});
		});
	});

	let sel_state = SendWrapper::new(Rc::clone(&table_state));
	RenderEffect::new(move |prev: Option<Option<u32>>| -> Option<u32> {
		let next = selected.get();
		let state = sel_state.borrow();
		if let Some(Some(old_id)) = prev
			&& prev != Some(next)
			&& let Some(entry) = state.entries.get(&old_id)
		{
			entry.tr.set_class_name("row");
		}
		if let Some(new_id) = next
			&& let Some(entry) = state.entries.get(&new_id)
		{
			entry.tr.set_class_name("row selected");
		}
		next
	});

	let cleanup_state = SendWrapper::new(table_state);
	on_cleanup(move || {
		let mut state = cleanup_state.borrow_mut();
		for (_, entry) in state.entries.drain() {
			entry.owner.dispose();
			entry.label.dispose();
		}

		state.order.clear();
	});

	let _ = body.append_child(&controls);
	let _ = body.append_child(&table);
}

/// Boots the app and marks the interface mounted for the startup metric.
#[wasm_bindgen(start)]
fn start() {
	let owner = Owner::new_root(None);
	owner.with(mount_table_bench);
	MountedHandle::new(owner).forget();
	mounted();
}
