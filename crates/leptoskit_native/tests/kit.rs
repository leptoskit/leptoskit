//! Cross-platform validation and interaction tests for the composable UI kit.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit_native::Element;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeProps;
use leptoskit_native::NativeSurface;
use leptoskit_native::Progress;
use leptoskit_native::ProgressValue;
use leptoskit_native::PropValue;
use leptoskit_native::Role;
use leptoskit_native::Tristate;
use leptoskit_native::components::Accordion;
use leptoskit_native::components::AccordionItem;
use leptoskit_native::components::ActivityIndicator;
use leptoskit_native::components::AlertDialog;
use leptoskit_native::components::Avatar;
use leptoskit_native::components::AvatarSize;
use leptoskit_native::components::Breadcrumb;
use leptoskit_native::components::BreadcrumbItem;
use leptoskit_native::components::Button;
use leptoskit_native::components::Callout;
use leptoskit_native::components::CalloutTone;
use leptoskit_native::components::Checkbox;
use leptoskit_native::components::ComponentLabels;
use leptoskit_native::components::EmptyState;
use leptoskit_native::components::LinearProgressIndicator;
use leptoskit_native::components::Pagination;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::SegmentedControl;
use leptoskit_native::components::SegmentedOption;
use leptoskit_native::components::Sheet;
use leptoskit_native::components::SheetSide;
use leptoskit_native::components::Skeleton;
use leptoskit_native::components::SkeletonCircle;
use leptoskit_native::components::SkeletonText;
use leptoskit_native::components::StatCard;
use leptoskit_native::components::Text;
use leptoskit_native::components::ToastOptions;
use leptoskit_native::components::ToastViewport;
use leptoskit_native::components::Toaster;
use leptoskit_native::components::Tooltip;
use leptoskit_native::components::View;
use leptoskit_native::components::provide_component_labels;
use leptoskit_reactive::Get as _;
use leptoskit_reactive::Owner;
use leptoskit_reactive::RwSignal;
use leptoskit_reactive::Set as _;

#[test]
fn composable_ui_kit_commits_cleanly_on_headless_surface() {
	let confirmed = Arc::new(AtomicUsize::new(0));
	let confirmed_clone = Arc::clone(&confirmed);

	let tree = View()
		.child(Callout(
			CalloutTone::Warning,
			"Maintenance",
			"Scheduled window tonight.",
		))
		.child(Avatar("Ada Lovelace", None, AvatarSize::Md))
		.child(Avatar(
			"Grace Hopper",
			Some("asset://grace.png"),
			AvatarSize::Lg,
		))
		.child(Skeleton(120.0, 16.0))
		.child(SkeletonCircle(32.0))
		.child(SkeletonText(3))
		.child(Breadcrumb(&[
			BreadcrumbItem::link("Home", "/"),
			BreadcrumbItem::link("Projects", "/projects"),
			BreadcrumbItem::current("LeptosKit"),
		]))
		.child(Pagination(2, 5, |_| {}))
		.child(SegmentedControl(
			"Billing interval",
			&[
				SegmentedOption::new("monthly", "Monthly"),
				SegmentedOption::new("yearly", "Yearly"),
			],
			"yearly",
			|_| {},
		))
		.child(Accordion(
			"faq",
			vec![
				AccordionItem::new("a", "First question", Text("First answer")),
				AccordionItem::new("b", "Second question", Text("Second answer")),
			],
			Some(0),
			|_| {},
		))
		.child(Button("Info").id("tip-anchor"))
		.child(Tooltip("tip-anchor", "Helpful tip", true))
		.child(AlertDialog(
			"delete",
			"Delete project?",
			"This action cannot be undone.",
			"Delete",
			"Cancel",
			true,
			move || {
				confirmed_clone.fetch_add(1, Ordering::SeqCst);
			},
			|| {},
		))
		.child(Sheet(
			"filters",
			"Filter results",
			SheetSide::Right,
			false,
			|| {},
			Text("Filter controls"),
		))
		.child(EmptyState(
			"No deployments yet",
			"Push your first build to see it here.",
			Some(Button("Deploy now")),
		))
		.child(StatCard("Active users", "12,480", Some("+14%")));

	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(1280.0, 800.0);
	surface.set_root(&tree);

	// Verify key ARIA semantics survived intact.
	assert_eq!(tree.children[0].props.aria().role, Some(Role::Status));
	assert_eq!(tree.children[1].props.aria().role, Some(Role::Img));
	assert_eq!(tree.children[6].props.aria().role, Some(Role::Navigation));
	assert_eq!(tree.children[7].props.aria().role, Some(Role::Navigation));
	assert_eq!(tree.children[8].props.aria().role, Some(Role::RadioGroup));
	assert_eq!(tree.children[11].props.aria().role, Some(Role::Tooltip));
	assert_eq!(tree.children[12].props.aria().role, Some(Role::AlertDialog));
}

/// Every text and accessible name in `element`, in order.
fn words(element: &Element) -> Vec<String> {
	let own = [&element.props.text, &element.props.accessibility_label];

	own.into_iter()
		.flatten()
		.cloned()
		.chain(element.children.iter().flat_map(words))
		.collect()
}

#[test]
fn built_in_words_follow_the_apps_language() {
	let screen = || {
		let mut toaster = Toaster::default();
		toaster.info(
			"Guardado",
			ToastOptions {
				duration: Some(std::time::Duration::ZERO),
				..ToastOptions::default()
			},
		);
		// A toast shows its button once it has opened.
		let now = std::time::Instant::now();
		toaster.poll(now);
		toaster.poll(now + std::time::Duration::from_secs(1));

		words(
			&View()
				.child(Breadcrumb(&[]))
				.child(Pagination(1, 1, |_| {}))
				.child(Sheet("s", "T", SheetSide::Right, true, || {}, View()))
				.child(ToastViewport(
					toaster.state(),
					Arc::new(|_| {}),
					Arc::new(|_, _| {}),
				)),
		)
	};
	let labels = |language: &str| ComponentLabels {
		breadcrumb: format!("{language} breadcrumb"),
		pagination: format!("{language} pagination"),
		previous: format!("{language} previous"),
		next: format!("{language} next"),
		close: format!("{language} close"),
		notifications: format!("{language} notifications"),
		dismiss_notification: format!("{language} dismiss"),
		partially_checked: format!("{language} partially"),
		tab: format!("{language} tab"),
		link: format!("{language} link"),
		loading: format!("{language} loading"),
		..ComponentLabels::default()
	};
	let expect = |shown: &[String], labels: ComponentLabels| {
		for word in [
			labels.breadcrumb,
			labels.pagination,
			labels.previous,
			labels.next,
			labels.close,
			labels.notifications,
			labels.dismiss_notification,
		] {
			assert!(shown.contains(&word), "{word} is missing from {shown:?}");
		}

		for mixed in [
			Checkbox(false).indeterminate(true),
			View().aria_checked(Tristate::Mixed),
			View().aria_pressed(Tristate::Mixed),
		] {
			let words = mixed.props.extra.get(NativeProps::MIXED_LABEL);
			assert_eq!(
				words,
				Some(&PropValue::Str(labels.partially_checked.clone()))
			);
		}
	};

	Owner::new().with(|| {
		expect(&screen(), ComponentLabels::default());

		let language = RwSignal::new("es");
		provide_component_labels(move || labels(language.get()));
		expect(&screen(), labels("es"));

		language.set("fr");
		expect(&screen(), labels("fr"));

		assert_eq!(
			ActivityIndicator(true).props.accessibility_label.as_deref(),
			Some("fr loading")
		);
		let bar = |progress| {
			LinearProgressIndicator(progress)
				.props
				.aria()
				.value_text
				.clone()
		};
		assert_eq!(
			bar(Progress::Indeterminate).as_deref(),
			Some("fr loading"),
			"a bar without a fraction"
		);
		let half = ProgressValue::new(0.5).expect("a fraction");
		assert_eq!(bar(Progress::Determinate(half)), None, "its fraction");

		let word = |element: &Element| element.props.extra.get(NativeProps::ROLE_LABEL).cloned();
		let link = Pressable("Docs").href("/docs");
		assert_eq!(word(&link), Some(PropValue::Str("fr link".to_owned())));
		let tab = link.role(Role::Tab);
		assert_eq!(word(&tab), Some(PropValue::Str("fr tab".to_owned())));
		assert_eq!(word(&tab.role(Role::Button)), None);
	});
}

#[test]
fn skeleton_text_lines_stay_within_container_width() {
	let tree = View().class("w-[200px]").child(SkeletonText(2));
	let mut surface = NativeSurface::new(HeadlessBackend::new());
	surface.set_viewport(400.0, 200.0);
	surface.set_root(&tree);

	let root = surface.root().expect("root committed");
	let stack = surface.children(root)[0];
	let lines = surface.children(stack);
	assert_eq!(lines.len(), 2);

	let first = surface.frame(lines[0]).expect("first line frame");
	let second = surface.frame(lines[1]).expect("second line frame");
	assert!((first.width - 200.0).abs() < 0.01, "got {}", first.width);
	assert!((second.width - 130.0).abs() < 0.01, "got {}", second.width);
}
