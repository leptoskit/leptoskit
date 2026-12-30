//! The rule catalog: every rule, its name in `leptoskit.toml`, and what it
//! asks of a project.

use std::fmt;

use leptoskit_config::LintLevel;
use leptoskit_config::LintRules;

/// One leptoskit lint rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rule {
	/// A capitalized function that returns a view is a component, so it
	/// carries `#[component]`: `Component::builder()` can then call it with
	/// named props, and rustc stops asking for a snake case name.
	ComponentAttribute,
	/// Component trees are written the way `[lint] markup` says: builder calls
	/// by default, or `view!` markup.
	MarkupStyle,
	/// A `View` with no classes, props, or handlers that wraps a single child
	/// adds a node and nothing else. Flutter's `avoid_unnecessary_containers`.
	RedundantView,
	/// An empty `View` sized only to push its siblings apart is better
	/// written as `gap-*` on the parent or a `Spacer()`. Flutter's
	/// `sized_box_for_whitespace`.
	SpacerView,
	/// A builder tree sets its properties before its children, so it reads
	/// top-down like markup. Flutter's `sort_child_properties_last`.
	ChildrenLast,
	/// An `Image` has an accessible name, or is marked decorative. The
	/// accessibility rules of React Native and Lynx apps.
	ImageLabel,
	/// Colors come from the theme rather than hand-written values. React
	/// Native's `no-color-literals`. Off by default.
	ColorLiteral,
	/// Dynamic JS code execution (`js_sys::eval`, `Function::new_*`,
	/// `Window::eval`) defeats static verification and CSP.
	NoDynamicEval,
	/// Opaque inline JS (`#[wasm_bindgen(inline_js = ...)]` or
	/// `RawHtml::trusted` containing `<script>` / `javascript:`).
	NoOpaqueInlineJs,
	/// External `<script>` or stylesheet URLs loaded without pinned integrity
	/// digests can mutate behavior after release verification.
	NoUnpinnedExternalAssets,
	/// Direct `std::env::var` reads of secret-looking environment variables
	/// bypass `[verify.capabilities].secrets` declarations.
	NoRawEnvSecret,
	/// Branching responses on `User-Agent`, forwarded IPs, or client hints
	/// alongside script/verifier strings can cloak behavior from auditors.
	NoResponseCloaking,
	/// Build scripts (`build.rs`) executing network clients or opaque shell
	/// commands break hermetic reproducible builds.
	NoOpaqueBuildScript,
	/// Raw magic-string keys passed to CMS slot/image/region/zone components
	/// bypass compile-time checks and pre-deploy orphan/deprecation detection.
	CmsNoRawKey,
	/// A `#[derive(cms::Slots)]` enum variant declared in the project is never
	/// referenced anywhere in source.
	CmsUnusedSlot,
	/// Source code still references a `#[derive(cms::Slots)]` variant marked
	/// deprecated.
	CmsDeprecatedSlot,
	/// A CMS slot, image slot, region, or document view omits `.fallback(...)`,
	/// `.empty_if_unpublished()`, and any variant-level `#[cms(fallback = "...")]`.
	CmsMissingFallback,
}

impl Rule {
	/// Every rule, in catalog order.
	pub const ALL: [Self; 17] = [
		Self::ComponentAttribute,
		Self::MarkupStyle,
		Self::RedundantView,
		Self::SpacerView,
		Self::ChildrenLast,
		Self::ImageLabel,
		Self::ColorLiteral,
		Self::NoDynamicEval,
		Self::NoOpaqueInlineJs,
		Self::NoUnpinnedExternalAssets,
		Self::NoRawEnvSecret,
		Self::NoResponseCloaking,
		Self::NoOpaqueBuildScript,
		Self::CmsNoRawKey,
		Self::CmsUnusedSlot,
		Self::CmsDeprecatedSlot,
		Self::CmsMissingFallback,
	];

	/// The six opt-in anti-obfuscation rules governed by `[lint].auditability`.
	pub const AUDITABILITY: [Self; 6] = [
		Self::NoDynamicEval,
		Self::NoOpaqueInlineJs,
		Self::NoUnpinnedExternalAssets,
		Self::NoRawEnvSecret,
		Self::NoResponseCloaking,
		Self::NoOpaqueBuildScript,
	];

	/// The four CMS content-safety rules.
	pub const CMS: [Self; 4] = [
		Self::CmsNoRawKey,
		Self::CmsUnusedSlot,
		Self::CmsDeprecatedSlot,
		Self::CmsMissingFallback,
	];

	/// Whether this rule belongs to the opt-in anti-obfuscation auditability suite.
	#[must_use]
	pub const fn is_auditability(self) -> bool {
		matches!(
			self,
			Self::NoDynamicEval
				| Self::NoOpaqueInlineJs
				| Self::NoUnpinnedExternalAssets
				| Self::NoRawEnvSecret
				| Self::NoResponseCloaking
				| Self::NoOpaqueBuildScript
		)
	}

	/// Whether this rule checks CMS slot key hygiene and fallbacks.
	#[must_use]
	pub const fn is_cms(self) -> bool {
		matches!(
			self,
			Self::CmsNoRawKey
				| Self::CmsUnusedSlot
				| Self::CmsDeprecatedSlot
				| Self::CmsMissingFallback
		)
	}

	/// The rule's key under `[lint.rules]`.
	#[must_use]
	pub const fn name(self) -> &'static str {
		match self {
			Self::ComponentAttribute => "component_attribute",
			Self::MarkupStyle => "markup_style",
			Self::RedundantView => "redundant_view",
			Self::SpacerView => "spacer_view",
			Self::ChildrenLast => "children_last",
			Self::ImageLabel => "image_label",
			Self::ColorLiteral => "color_literal",
			Self::NoDynamicEval => "no_dynamic_eval",
			Self::NoOpaqueInlineJs => "no_opaque_inline_js",
			Self::NoUnpinnedExternalAssets => "no_unpinned_external_assets",
			Self::NoRawEnvSecret => "no_raw_env_secret",
			Self::NoResponseCloaking => "no_response_cloaking",
			Self::NoOpaqueBuildScript => "no_opaque_build_script",
			Self::CmsNoRawKey => "cms_no_raw_key",
			Self::CmsUnusedSlot => "cms_unused_slot",
			Self::CmsDeprecatedSlot => "cms_deprecated_slot",
			Self::CmsMissingFallback => "cms_missing_fallback",
		}
	}

	/// The level a project's rules give this rule.
	#[must_use]
	pub const fn level(self, rules: &LintRules) -> LintLevel {
		match self {
			Self::ComponentAttribute => rules.component_attribute,
			Self::MarkupStyle => rules.markup_style,
			Self::RedundantView => rules.redundant_view,
			Self::SpacerView => rules.spacer_view,
			Self::ChildrenLast => rules.children_last,
			Self::ImageLabel => rules.image_label,
			Self::ColorLiteral => rules.color_literal,
			Self::NoDynamicEval => rules.no_dynamic_eval,
			Self::NoOpaqueInlineJs => rules.no_opaque_inline_js,
			Self::NoUnpinnedExternalAssets => rules.no_unpinned_external_assets,
			Self::NoRawEnvSecret => rules.no_raw_env_secret,
			Self::NoResponseCloaking => rules.no_response_cloaking,
			Self::NoOpaqueBuildScript => rules.no_opaque_build_script,
			Self::CmsNoRawKey => rules.cms_no_raw_key,
			Self::CmsUnusedSlot => rules.cms_unused_slot,
			Self::CmsDeprecatedSlot => rules.cms_deprecated_slot,
			Self::CmsMissingFallback => rules.cms_missing_fallback,
		}
	}
}

impl fmt::Display for Rule {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str(self.name())
	}
}
