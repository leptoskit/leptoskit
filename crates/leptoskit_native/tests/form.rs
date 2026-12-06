//! Native surface, wire ABI, and validation tests for `Form`, `HiddenInput`,
//! `ButtonType`, and named form control props.

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

use leptoskit_native::ButtonType;
use leptoskit_native::ControlTreeError;
use leptoskit_native::FormEnctype;
use leptoskit_native::FormMethod;
use leptoskit_native::HeadlessBackend;
use leptoskit_native::NativeEvent;
use leptoskit_native::NativeKind;
use leptoskit_native::NativeSurface;
use leptoskit_native::components::Button;
use leptoskit_native::components::Checkbox;
use leptoskit_native::components::Form;
use leptoskit_native::components::HiddenInput;
use leptoskit_native::components::Pressable;
use leptoskit_native::components::Text;
use leptoskit_native::components::TextInput;

#[test]
fn submit_button_press_submits_enclosing_form_natively() {
	let submits = Arc::new(AtomicUsize::new(0));
	let submits_clone = Arc::clone(&submits);

	let mut surface = NativeSurface::new(HeadlessBackend::new());
	let tree = Form()
		.action("/save")
		.method(FormMethod::Post)
		.enctype(FormEnctype::UrlEncoded)
		.on_submit(move || {
			submits_clone.fetch_add(1, Ordering::SeqCst);
		})
		.child(HiddenInput("csrf", "abc"))
		.child(TextInput().name("email").required(true).aria_label("Email"))
		.child(Button("Save").submit().test_id("save-btn"));

	surface.set_root(&tree);
	let form_id = surface.root().expect("form root");
	let button_id = surface.children(form_id)[2];

	assert_eq!(
		surface.dispatch_event(button_id, &NativeEvent::Press),
		leptoskit_native::EventOutcome::Handled
	);
	assert_eq!(submits.load(Ordering::SeqCst), 1);
}

#[test]
fn form_validation_rejects_form_inside_pressable_and_children_in_hidden_input() {
	let nested_form = Pressable("Open").child(Form());
	assert!(nested_form.validate().is_err());

	let hidden_with_child = HiddenInput("token", "123").child(Text("nope"));
	assert_eq!(
		hidden_with_child.validate(),
		Err(ControlTreeError::Children {
			kind: NativeKind::HiddenInput,
		})
	);
}

#[test]
fn form_props_and_safe_action_policy() {
	let form = Form()
		.action("javascript:alert(1)")
		.method(FormMethod::Post)
		.enctype(FormEnctype::Multipart)
		.novalidate(true);
	assert_eq!(form.props.form_action(), None);
	assert_eq!(form.props.form_method(), Some(FormMethod::Post));
	assert_eq!(form.props.form_enctype(), Some(FormEnctype::Multipart));
	assert!(form.props.form_novalidate());

	let safe = Form().action("/projects/update");
	assert_eq!(safe.props.form_action(), Some("/projects/update"));

	let checkbox = Checkbox(false)
		.name("repositories[]")
		.value("acme/app")
		.indeterminate(true)
		.required(true);
	assert_eq!(checkbox.props.name(), Some("repositories[]"));
	assert_eq!(checkbox.props.value.as_deref(), Some("acme/app"));
	assert!(checkbox.props.indeterminate());
	assert!(checkbox.props.required());

	assert_eq!(
		Button("Reset")
			.button_type(ButtonType::Reset)
			.props
			.button_type(),
		ButtonType::Reset
	);
}

#[cfg(feature = "serde")]
#[test]
fn wire_codes_roundtrip_form_and_hidden_input() {
	use leptoskit_native::wire;

	for kind in [
		NativeKind::Form,
		NativeKind::HiddenInput,
		NativeKind::Select,
		NativeKind::NumberInput,
		NativeKind::FileInput,
		NativeKind::ColorPicker,
		NativeKind::RichText,
	] {
		let code = wire::kind_code(kind).expect("built-in kind has code");
		assert_eq!(wire::kind(code), Some(kind));
	}
}

#[test]
fn number_file_color_and_date_builders_carry_props() {
	use leptoskit_native::Keyboard;
	use leptoskit_native::components::ColorPicker;
	use leptoskit_native::components::DatePicker;
	use leptoskit_native::components::DateTimePicker;
	use leptoskit_native::components::FileInput;
	use leptoskit_native::components::NumberInput;
	use leptoskit_native::components::TimePicker;

	let num = NumberInput()
		.name("qty")
		.min("1")
		.max("99")
		.step("0.5")
		.value("4");
	assert_eq!(num.props.name(), Some("qty"));
	assert_eq!(num.props.numeric_min(), Some("1"));
	assert_eq!(num.props.numeric_max(), Some("99"));
	assert_eq!(num.props.step(), Some("0.5"));
	assert_eq!(num.props.value.as_deref(), Some("4"));

	let file = FileInput()
		.name("avatar")
		.accept("image/png,image/jpeg")
		.multiple(true);
	assert_eq!(file.props.name(), Some("avatar"));
	assert_eq!(file.props.accept(), Some("image/png,image/jpeg"));
	assert!(file.props.multiple());

	let color = ColorPicker().name("accent").value("#3b82f6");
	assert_eq!(color.props.name(), Some("accent"));
	assert_eq!(color.props.value.as_deref(), Some("#3b82f6"));

	assert_eq!(DatePicker().props.keyboard, Some(Keyboard::Date));
	assert_eq!(TimePicker().props.keyboard, Some(Keyboard::Time));
	assert_eq!(DateTimePicker().props.keyboard, Some(Keyboard::DateTime));
}

#[test]
fn rich_text_and_link_rel_target_builders_work() {
	use leptoskit_native::LinkTarget;
	use leptoskit_native::components::Link;
	use leptoskit_native::components::RichText;
	use leptoskit_native::components::SanitizedHtml;

	let rich = RichText("<h2>Hello</h2><p>Safe <strong>text</strong></p><script>bad()</script>");
	assert_eq!(
		rich.props.rich_html().as_deref(),
		Some("<h2>Hello</h2><p>Safe <strong>text</strong></p>")
	);
	assert_eq!(rich.props.text.as_deref(), Some("Hello\nSafe text"));

	let alias = SanitizedHtml("<p>Notes</p>");
	assert_eq!(alias.props.text.as_deref(), Some("Notes"));

	let link = Link("Docs", "https://leptoskit.dev")
		.target(LinkTarget::NewTab)
		.rel("nofollow external");
	assert_eq!(link.props.href(), Some("https://leptoskit.dev"));
	assert_eq!(link.props.link_target(), LinkTarget::NewTab);
	assert_eq!(link.props.link_target_attr(), Some("_blank"));
	assert_eq!(link.props.link_rel(), Some("nofollow external"));

	let framed = Link("Preview", "/preview").target_name("preview-pane");
	assert_eq!(framed.props.link_target_attr(), Some("preview-pane"));
}
