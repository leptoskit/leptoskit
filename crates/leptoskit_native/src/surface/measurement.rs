//! Cached text and native-control measurement for the existing layout tree.

use leptoskit_yoga::NodeId;

use super::NativeSurface;
use super::TextMeasureCache;
use super::has_native_chrome;
use super::measured_content;
use crate::backend::Mutation;
use crate::backend::MutationList;
use crate::backend::NativeBackend;
use crate::props::NativeKind;
use crate::props::NativeProps;
use crate::text_scale::TextScale;

impl<B: NativeBackend> NativeSurface<B> {
	/// Replaces cached text metrics with the backend's current measurer and
	/// lays out again without replacing native widgets or event handlers.
	///
	/// Call after a host changes its font environment, such as display DPI or
	/// system text scale. Each returned measurer must still have immutable
	/// metrics: changing its results behind the layout cache is unsupported.
	pub fn refresh_text_measurer(&mut self) {
		self.measurer = self.backend.text_measurer();
		self.text_sizes.clear();
		let mut pending: Vec<_> = self.root.into_iter().collect();

		while let Some(id) = pending.pop() {
			pending.extend_from_slice(&self.shadows[id.index()].children);

			if let Some(cache) = &mut self.shadows[id.index()].text_cache {
				cache.sizes = [None; 2];
				self.yoga.clear_measure_cache(id);
			}
		}

		self.commit_layout();
	}

	/// Shows text at the size the person chose for their device, and lays out
	/// again when it changed. Every font size and fixed line height the app
	/// uses grows with it, in the text a backend draws as in what it measures,
	/// so a backend must not scale text itself.
	///
	/// Call it with the platform's setting before the first render, and again
	/// when the setting changes. Widgets, their handlers, and scroll offsets
	/// stay as they are.
	pub fn set_text_scale(&mut self, scale: TextScale) {
		if self.text_scale == scale {
			return;
		}

		self.text_scale = scale;
		let mut updates = MutationList::new();
		let mut pending: Vec<_> = self.root.into_iter().collect();

		while let Some(id) = pending.pop() {
			let shadow = &self.shadows[id.index()];
			pending.extend_from_slice(&shadow.children);

			if !shows_text(shadow.kind) {
				continue;
			}

			let kind = shadow.kind;
			let mut props = shadow.props.clone();

			// A scale isn't a request the app made, so nothing it asked for
			// once is carried out a second time.
			if let Some(rare) = props.rare.get_mut_if_set() {
				rare.focus_request = None;
				rare.reveal = None;
				rare.scroll_offset = None;
			}

			scale.apply(&mut props);
			updates.push(Mutation::UpdateProps {
				id,
				props: Box::new(props),
			});
			self.update_text_measure(id, kind, false);
		}

		self.backend.apply_owned(updates);
		self.commit_layout();
	}

	#[inline]
	pub(super) fn attach_text_measure(
		&mut self,
		id: NodeId,
		kind: NativeKind,
		props: &NativeProps,
	) {
		let style = self.text_scale.style(measured_style(kind, props));
		let native_chrome = has_native_chrome(kind, props);
		self.shadows[id.index()].text_cache = Some(TextMeasureCache::new(style, native_chrome));
		self.yoga.set_measured(id, true);
	}

	/// Refreshes cached text only when the existing measurement inputs change.
	pub(super) fn update_text_measure(
		&mut self,
		id: NodeId,
		kind: NativeKind,
		content_changed: bool,
	) {
		let has_content = measured_content(kind, &self.shadows[id.index()].props).is_some();

		if !has_content {
			if self.shadows[id.index()].text_cache.take().is_some() {
				self.yoga.set_measured(id, false);
			}

			return;
		}

		let style = self
			.text_scale
			.style(measured_style(kind, &self.shadows[id.index()].props));
		let native_chrome = has_native_chrome(kind, &self.shadows[id.index()].props);

		if let Some(cache) = &mut self.shadows[id.index()].text_cache {
			// Colors and the like do not change the text's size, so only a new
			// string, font, or native chrome invalidates layout.
			if content_changed || cache.style != style || cache.native_chrome != native_chrome {
				cache.style = style;
				cache.native_chrome = native_chrome;
				cache.sizes = [None; 2];
				self.yoga.clear_measure_cache(id);
			}
		} else {
			self.shadows[id.index()].text_cache = Some(TextMeasureCache::new(style, native_chrome));
			self.yoga.set_measured(id, true);
		}
	}
}

/// Whether a backend draws text of its own in a widget. The rest only hold
/// other widgets, or draw something else.
const fn shows_text(kind: NativeKind) -> bool {
	!matches!(
		kind,
		NativeKind::View
			| NativeKind::ScrollView
			| NativeKind::Pressable
			| NativeKind::Form
			| NativeKind::Modal
			| NativeKind::Popover
			| NativeKind::HiddenInput
			| NativeKind::Image
			| NativeKind::Vector
			| NativeKind::Slider
			| NativeKind::LinearProgressIndicator
			| NativeKind::ActivityIndicator
			| NativeKind::Rive
			| NativeKind::Scene3d
			| NativeKind::Video
			| NativeKind::Camera
			| NativeKind::Map
			| NativeKind::LivePhoto
	)
}

/// The style an element's text is measured in. Text fields keep their
/// platform's single-line height, whatever line height they inherit.
pub(super) fn measured_style(kind: NativeKind, props: &NativeProps) -> crate::props::TextStyle {
	let mut style = props.text_style();

	if matches!(kind, NativeKind::TextInput | NativeKind::PasswordInput) {
		style.line_height = None;
	}

	style
}
