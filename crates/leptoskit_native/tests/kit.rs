//! Cross-platform validation and interaction tests for the composable UI kit.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeSurface;
use leptoskit_native::Role;
use leptoskit_native::components::Accordion;
use leptoskit_native::components::AccordionItem;
use leptoskit_native::components::AlertDialog;
use leptoskit_native::components::Avatar;
use leptoskit_native::components::AvatarSize;
use leptoskit_native::components::Breadcrumb;
use leptoskit_native::components::BreadcrumbItem;
use leptoskit_native::components::Button;
use leptoskit_native::components::Callout;
use leptoskit_native::components::CalloutTone;
use leptoskit_native::components::EmptyState;
use leptoskit_native::components::Pagination;
use leptoskit_native::components::SegmentedControl;
use leptoskit_native::components::SegmentedOption;
use leptoskit_native::components::Sheet;
use leptoskit_native::components::SheetSide;
use leptoskit_native::components::Skeleton;
use leptoskit_native::components::SkeletonCircle;
use leptoskit_native::components::SkeletonText;
use leptoskit_native::components::StatCard;
use leptoskit_native::components::Text;
use leptoskit_native::components::Tooltip;
use leptoskit_native::components::View;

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
