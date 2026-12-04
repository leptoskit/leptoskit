//! The graph recorder, in a test binary of its own: an installed observer
//! hears every thread, and its history keeps only the newest entries, so
//! other tests running beside it could push this test's entries out.

use std::sync::Arc;

use leptoskit_reactive::GraphRecorder;
use leptoskit_reactive::Observer;
use leptoskit_reactive::observer;
use leptoskit_reactive::prelude::*;

#[test]
fn observer_graph_recorder_explains_why_effect_ran() {
	let recorder = GraphRecorder::new();
	let _prev = observer::set_observer(Arc::clone(&recorder) as Arc<dyn Observer>);

	let owner = Owner::new_root(None);
	let (sig_id, memo_id, eff_id) = owner.with(|| {
		let count = RwSignal::new(1_i32);
		let doubled = Memo::new(move |_| count() * 2);
		let eff = Effect::new(move |_| {
			let _ = doubled();
		});
		recorder.label_node(count.id(), "count");
		recorder.label_node(doubled.id(), "doubled");
		recorder.label_node(eff.id(), "render_effect");

		count.set(2);
		(count.id(), doubled.id(), eff.id())
	});

	let snap = recorder.snapshot();
	assert!(snap.nodes[&sig_id].subscribers.contains(&memo_id));
	assert!(snap.nodes[&memo_id].subscribers.contains(&eff_id));
	assert_eq!(snap.nodes[&sig_id].label.as_deref(), Some("count"));

	let chain = snap.why_ran(eff_id);
	let chain_nodes: Vec<_> = chain.iter().map(|entry| entry.node).collect();
	assert!(chain_nodes.contains(&sig_id), "chain: {chain_nodes:?}");
	assert!(chain_nodes.contains(&memo_id), "chain: {chain_nodes:?}");
	assert!(chain_nodes.contains(&eff_id), "chain: {chain_nodes:?}");
	assert!(
		chain
			.iter()
			.any(|entry| entry.node == sig_id && entry.is_write)
	);

	owner.dispose();
	observer::clear_observer();
}
