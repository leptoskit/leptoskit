//! End-to-end integration tests for `#[derive(Props)]`, `#[slot]`, prop-struct
//! uppercase `#[component]` / `#[island]`, `#[derive(Store, Patch)]`, and
//! `#[lazy]`.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit::prelude::*;
use leptoskit::reactive::ArcStore;
use leptoskit::reactive::Effect;
use leptoskit::reactive::Get as _;
use leptoskit::reactive::Owner;
use leptoskit::reactive::Patch;
use leptoskit::reactive::Set as _;
use leptoskit::reactive::Store;
use leptoskit::split::SplitLoaderError;

#[slot]
#[derive(Clone, Debug)]
struct CardHeader {
	#[prop(into)]
	title: String,
	#[prop(optional, into)]
	subtitle: Option<String>,
	#[prop(optional)]
	children: Children,
}

#[slot]
#[derive(Clone, Debug)]
struct CardAction {
	#[prop(into)]
	label: String,
	#[prop(default = false)]
	primary: bool,
}

#[derive(Props)]
struct CardProps {
	#[prop(into)]
	title: String,
	#[prop(optional, into)]
	badge: Option<String>,
	#[prop(optional_no_strip)]
	footer_note: Option<String>,
	#[prop(default = true)]
	elevated: bool,
	#[prop(slot)]
	header: Option<CardHeader>,
	#[prop(slot)]
	actions: Vec<CardAction>,
	#[prop(optional)]
	children: Children,
}

#[component]
fn Card(props: CardProps) -> impl IntoView {
	let mut root = View().class(if props.elevated {
		"p-4 rounded-lg"
	} else {
		"p-4"
	});
	if let Some(header) = props.header {
		root = root.child(Text(header.title)).children(header.children);
		if let Some(sub) = header.subtitle {
			root = root.child(Text(sub));
		}
	}
	root = root.child(Text(props.title));
	if let Some(badge) = props.badge {
		root = root.child(Text(badge));
	}
	if let Some(note) = props.footer_note {
		root = root.child(Text(note));
	}
	for action in props.actions {
		let prefix = if action.primary { "*" } else { "" };
		root = root.child(Button(format!("{prefix}{}", action.label)));
	}
	root.children(props.children)
}

#[derive(Props)]
struct GenericBannerProps<'a, T: std::fmt::Display> {
	item: &'a T,
	#[prop(into)]
	prefix: String,
}

#[component]
fn GenericBanner<T: std::fmt::Display>(props: GenericBannerProps<'_, T>) -> impl IntoView {
	Text(format!("{}: {}", props.prefix, props.item))
}

#[derive(Props)]
struct ClapProps {
	#[prop(default = 1)]
	start: u32,
}

#[island(lazy)]
fn Clap(ClapProps { start }: ClapProps) -> impl IntoView {
	Button(format!("Clap {start}"))
}

#[derive(Props)]
struct ExplicitProps {
	#[prop(into)]
	label: String,
}

#[component(props)]
fn CustomParamName(cfg: ExplicitProps) -> impl IntoView {
	Text(cfg.label)
}

#[test]
fn props_slots_and_uppercase_component_builder_work_end_to_end() {
	let built = Card::builder()
		.title("Account")
		.badge("Pro")
		.footer_note(Some("Synced".to_owned()))
		.header(
			CardHeader::builder()
				.title("Settings")
				.subtitle("Preferences")
				.child(Text("Header extra"))
				.build(),
		)
		.actions(CardAction::builder().label("Save").primary(true).build())
		.actions(CardAction::builder().label("Cancel").build())
		.extend_actions([CardAction::builder().label("Help").build()])
		.child(Text("First child"))
		.child(Text("Second child"))
		.build();

	let texts: Vec<&str> = built
		.children
		.iter()
		.filter_map(|el| el.props.text.as_deref())
		.collect();
	assert_eq!(
		texts,
		[
			"Settings",
			"Header extra",
			"Preferences",
			"Account",
			"Pro",
			"Synced",
			"*Save",
			"Cancel",
			"Help",
			"First child",
			"Second child",
		]
	);

	// Direct invocation with constructed props struct also works identically.
	let direct = Card(CardProps::builder().title("Direct").elevated(false).build()).into_view();
	assert_eq!(direct.children.len(), 1);
	assert_eq!(direct.children[0].props.text.as_deref(), Some("Direct"));
}

#[test]
fn generic_destructured_and_island_prop_struct_components_work() {
	let number = 42_u32;
	let banner = GenericBanner::builder()
		.item(&number)
		.prefix("Answer")
		.build();
	assert_eq!(banner.props.text.as_deref(), Some("Answer: 42"));

	assert_eq!(Clap::ISLAND_NAME, "Clap");
	const {
		assert!(Clap::ISLAND_LAZY);
	}
	let clap = Clap::builder().start(7).build();
	assert_eq!(clap.props.text.as_deref(), Some("Clap 7"));

	let custom = CustomParamName::builder().label("Explicit").build();
	assert_eq!(custom.props.text.as_deref(), Some("Explicit"));
}

#[derive(Clone, Debug, Default, PartialEq, Store, Patch)]
struct NestedMeta {
	version: u32,
	#[patch(replace)]
	tag: String,
}

#[derive(Clone, Debug, Default, PartialEq, Patch)]
enum PanelMode {
	#[default]
	Closed,
	Open {
		width: u32,
	},
}

#[derive(Clone, Debug, Default, PartialEq, Store, Patch)]
struct WorkspaceState {
	title: String,
	count: u32,
	meta: NestedMeta,
	mode: PanelMode,
}

#[test]
fn derive_store_and_patch_isolate_siblings_and_nested_fields() {
	let owner = Owner::new();
	owner.with(|| {
		let store = ArcStore::new(WorkspaceState {
			title: "Draft".to_owned(),
			count: 1,
			meta: NestedMeta {
				version: 1,
				tag: "alpha".to_owned(),
			},
			mode: PanelMode::Open { width: 240 },
		});

		let title_runs = Arc::new(AtomicUsize::new(0));
		let count_runs = Arc::new(AtomicUsize::new(0));
		let version_runs = Arc::new(AtomicUsize::new(0));

		let tr = Arc::clone(&title_runs);
		let title_field = store.clone().title();
		let _e1 = Effect::new(move |_| {
			let _ = title_field.get();
			tr.fetch_add(1, Ordering::SeqCst);
		});

		let cr = Arc::clone(&count_runs);
		let count_field = store.clone().count();
		let _e2 = Effect::new(move |_| {
			let _ = count_field.get();
			cr.fetch_add(1, Ordering::SeqCst);
		});

		let vr = Arc::clone(&version_runs);
		let version_field = store.clone().meta().version();
		let _e3 = Effect::new(move |_| {
			let _ = version_field.get();
			vr.fetch_add(1, Ordering::SeqCst);
		});

		assert_eq!(title_runs.load(Ordering::SeqCst), 1);
		assert_eq!(count_runs.load(Ordering::SeqCst), 1);
		assert_eq!(version_runs.load(Ordering::SeqCst), 1);

		// Writing a nested subfield leaves sibling top-level fields untouched.
		store.clone().meta().version().set(2);
		assert_eq!(title_runs.load(Ordering::SeqCst), 1);
		assert_eq!(count_runs.load(Ordering::SeqCst), 1);
		assert_eq!(version_runs.load(Ordering::SeqCst), 2);

		// Patching only `count` leaves `title` and `meta.version` completely
		// quiet.
		store.patch(WorkspaceState {
			title: "Draft".to_owned(),
			count: 99,
			meta: NestedMeta {
				version: 2,
				tag: "alpha".to_owned(),
			},
			mode: PanelMode::Open { width: 240 },
		});
		assert_eq!(title_runs.load(Ordering::SeqCst), 1);
		assert_eq!(count_runs.load(Ordering::SeqCst), 2);
		assert_eq!(version_runs.load(Ordering::SeqCst), 2);
		assert_eq!(store.clone().count().get(), 99);
	});
	owner.dispose();
}

#[leptoskit::lazy]
#[allow(clippy::unnecessary_wraps)]
fn split_greeting(name: String) -> Result<String, SplitLoaderError> {
	Ok(format!("hello {name}"))
}

#[leptoskit::lazy(sync_chunk, infallible)]
fn split_double(n: u32) -> u32 {
	n * 2
}

#[test]
fn lazy_macro_defaults_to_fallible_and_supports_infallible() {
	let fut_a = split_greeting("world".to_owned());
	let fut_b = split_double(21);

	let waker = std::task::Waker::noop();
	let mut cx = std::task::Context::from_waker(waker);

	let mut fut_a = std::pin::pin!(fut_a);
	match fut_a.as_mut().poll(&mut cx) {
		std::task::Poll::Ready(Ok(val)) => assert_eq!(val, "hello world"),
		other => panic!("expected Ready(Ok), got {other:?}"),
	}

	let mut fut_b = std::pin::pin!(fut_b);
	assert_eq!(fut_b.as_mut().poll(&mut cx), std::task::Poll::Ready(42));
}
