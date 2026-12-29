//! What is drawn behind a label.
//!
//! A Win32 child window covers the ones under it, so a label without a
//! background of its own paints again what they show, and then its text.

use std::rc::Rc;

use windows::Win32::Foundation::HWND;
use windows::Win32::Foundation::POINT;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

use crate::backend::Widget;
use crate::drawing::Brush;
use crate::drawing::draw_text;
use crate::drawing::rgb;
use crate::drawing::text_flags;

/// A picture that takes the place of a window.
struct Canvas {
	dc: HDC,
	bitmap: HBITMAP,
	previous: HGDIOBJ,
	size: RECT,
}

impl Canvas {
	/// An unpainted canvas with the pixel format of `dc`.
	fn new(dc: HDC, size: RECT) -> Self {
		// SAFETY: The caller lends a live DC; the canvas owns both new handles.
		unsafe {
			let memory = CreateCompatibleDC(Some(dc));
			let bitmap = CreateCompatibleBitmap(dc, size.right, size.bottom);
			assert!(
				!memory.is_invalid() && !bitmap.is_invalid(),
				"Windows could not allocate a label's background"
			);
			let previous = SelectObject(memory, bitmap.into());

			Self {
				dc: memory,
				bitmap,
				previous,
				size,
			}
		}
	}

	/// A brush that paints this picture.
	fn into_brush(self) -> Brush {
		// SAFETY: A bitmap makes a brush only once no DC has it selected. The
		// brush keeps a copy, so the canvas can go.
		let brush = unsafe {
			SelectObject(self.dc, self.previous);
			CreatePatternBrush(self.bitmap)
		};
		assert!(!brush.is_invalid(), "Windows could not allocate a brush");
		Brush(brush)
	}
}

impl Drop for Canvas {
	fn drop(&mut self) {
		// SAFETY: Both handles have this one owner, and the bitmap is
		// deselected before it goes.
		unsafe {
			SelectObject(self.dc, self.previous);
			let _ = DeleteObject(self.bitmap.into());
			let _ = DeleteDC(self.dc);
		}
	}
}

/// A widget around a label, and those of its children that are under the label.
struct Layer {
	around: Rc<Widget>,
	under: Vec<Rc<Widget>>,
}

/// A brush that paints `window`, the frame or the control of `label`, with
/// what is drawn behind it. `None` for a label with a background of its own,
/// and for one on a single color, which its own brush has.
pub(crate) fn brush(label: &Widget, window: HWND, dc: HDC) -> Option<Brush> {
	if !label.shows_behind() {
		return None;
	}

	let layers = layers(label)?;
	let mut size = RECT::default();
	// SAFETY: The window is live, and the query fills a local.
	unsafe { GetClientRect(window, &raw mut size) }.ok()?;

	if size.right <= 0 || size.bottom <= 0 {
		return None;
	}

	let canvas = Canvas::new(dc, size);
	// SAFETY: The canvas and the label's brush are live.
	unsafe {
		FillRect(canvas.dc, &raw const size, label.brush.borrow().0);
	}

	for layer in layers.iter().rev() {
		// SAFETY: The saved state is restored right after.
		unsafe {
			let saved = SaveDC(canvas.dc);
			paint_own(&layer.around, &canvas, window);
			let _ = RestoreDC(canvas.dc, saved);
		}

		for widget in &layer.under {
			paint_all(widget, &canvas, window);
		}
	}

	Some(canvas.into_brush())
}

/// What is behind `label`, from the nearest to the first that covers all of
/// it, or `None` when that is a single color.
fn layers(label: &Widget) -> Option<Vec<Layer>> {
	let mut current = label.this()?;
	let mut layers = Vec::new();
	let mut plain = true;

	loop {
		let parent = current.parent.borrow().upgrade();
		let Some(around) = parent else {
			break;
		};
		let under = around
			.children
			.borrow()
			.iter()
			.take_while(|child| !Rc::ptr_eq(child, &current))
			.filter(|child| {
				child.shell.is_none() && child.visible() && overlap(child.composition, label.frame)
			})
			.cloned()
			.collect::<Vec<_>>();
		// A page fills its whole document, wherever it is scrolled to.
		let covers = around.document.is_some()
			|| around.paints_frame() && contains(around.frame, label.frame);
		plain &= under.is_empty() && !around.has_picture() && (covers || !around.paints_frame());
		let last = covers || around.shell.is_some();
		layers.push(Layer {
			around: Rc::clone(&around),
			under,
		});

		if last {
			break;
		}

		current = around;
	}

	(!plain).then_some(layers)
}

/// Paints `widget` and everything in it, as one group with its opacity.
fn paint_all(widget: &Rc<Widget>, canvas: &Canvas, window: HWND) {
	if widget.shell.is_some() || !widget.visible() {
		return;
	}

	let opacity = widget.group_opacity();

	if opacity >= 1.0 {
		paint_group(widget, canvas, window);
		return;
	}

	let RECT { right, bottom, .. } = canvas.size;
	let group = Canvas::new(canvas.dc, canvas.size);
	// SAFETY: Both canvases are live and of one size.
	unsafe {
		let _ = BitBlt(
			group.dc,
			0,
			0,
			right,
			bottom,
			Some(canvas.dc),
			0,
			0,
			SRCCOPY,
		);
		paint_group(widget, &group, window);
		let _ = AlphaBlend(
			canvas.dc,
			0,
			0,
			right,
			bottom,
			group.dc,
			0,
			0,
			right,
			bottom,
			BLENDFUNCTION {
				BlendOp: AC_SRC_OVER as u8,
				BlendFlags: 0,
				SourceConstantAlpha: (opacity * 255.0).round() as u8,
				AlphaFormat: 0,
			},
		);
	}
}

fn paint_group(widget: &Rc<Widget>, canvas: &Canvas, window: HWND) {
	// SAFETY: The saved state is restored at the end.
	let saved = unsafe { SaveDC(canvas.dc) };
	paint_own(widget, canvas, window);

	if widget.document.is_some() {
		let at = origin(widget, window);
		let view = widget.viewport();
		// SAFETY: The canvas is live.
		unsafe {
			IntersectClipRect(
				canvas.dc,
				at.x + view.left,
				at.y + view.top,
				at.x + view.right,
				at.y + view.bottom,
			);
		}
	}

	for child in widget.children.borrow().iter() {
		paint_all(child, canvas, window);
	}

	// SAFETY: As above.
	unsafe {
		let _ = RestoreDC(canvas.dc, saved);
	}
}

/// Paints what `widget` itself draws, and leaves the canvas clipped to the
/// widget when that clips what it holds.
fn paint_own(widget: &Widget, canvas: &Canvas, window: HWND) {
	let at = origin(widget, window);
	let mut bounds = RECT::default();

	// SAFETY: The windows and the canvas are live. Clipping copies the region.
	unsafe {
		if GetClientRect(widget.frame, &raw mut bounds).is_err() {
			return;
		}

		if widget.clips() {
			let shape = widget
				.rounded_region()
				.unwrap_or_else(|| CreateRectRgn(0, 0, bounds.right, bounds.bottom));
			OffsetRgn(shape, at.x, at.y);
			ExtSelectClipRgn(canvas.dc, Some(shape), RGN_AND);
			let _ = DeleteObject(shape.into());
		}

		if widget.paints_frame() && !widget.shows_behind() {
			let mut frame = bounds;
			let _ = OffsetRect(&raw mut frame, at.x, at.y);
			FillRect(canvas.dc, &raw const frame, widget.brush.borrow().0);
		}
	}

	crate::events::paint_content(widget, canvas.dc, bounds, at);

	if widget.is_label() {
		let props = widget.props.borrow();
		let mut space = widget.control_box();

		// SAFETY: The canvas and the font are live.
		unsafe {
			let _ = OffsetRect(&raw mut space, at.x, at.y);
			let previous = SelectObject(canvas.dc, widget.font.borrow().0.into());
			SetTextColor(canvas.dc, rgb(widget.foreground()));
			SetBkMode(canvas.dc, TRANSPARENT);
			draw_text(
				canvas.dc,
				props.text.as_deref().unwrap_or_default(),
				&mut space,
				text_flags(props.text_style()),
			);
			SelectObject(canvas.dc, previous);
		}
	}
}

/// Where the frame of `widget` starts in `window`.
fn origin(widget: &Widget, window: HWND) -> POINT {
	let mut corner = [POINT::default()];
	// SAFETY: Both windows are live and belong to this thread.
	unsafe {
		MapWindowPoints(Some(widget.frame), Some(window), &mut corner);
	}
	corner[0]
}

/// Has the labels in front of `widget` paint again after it changed what they
/// show of it on its own, outside a batch.
pub(crate) fn repaint_labels_over(widget: &Widget) {
	let Some(mut current) = widget.this() else {
		return;
	};

	loop {
		let parent = current.parent.borrow().upgrade();
		let Some(around) = parent else {
			return;
		};

		for front in around
			.children
			.borrow()
			.iter()
			.skip_while(|child| !Rc::ptr_eq(child, &current))
			.skip(1)
		{
			repaint_labels(front, widget.composition);
		}

		current = around;
	}
}

fn repaint_labels(widget: &Widget, changed: HWND) {
	if widget.shell.is_some() || !widget.visible() || !overlap(widget.composition, changed) {
		return;
	}

	if widget.shows_behind() {
		for window in [Some(widget.frame), widget.control].into_iter().flatten() {
			// SAFETY: The windows are live; painting comes later.
			unsafe {
				let _ = InvalidateRect(Some(window), None, false);
			}
		}
	}

	for child in widget.children.borrow().iter() {
		repaint_labels(child, changed);
	}
}

/// Where two windows are on the screen.
fn places(windows: [HWND; 2]) -> Option<[RECT; 2]> {
	let mut places = [RECT::default(); 2];

	for (window, place) in windows.into_iter().zip(&mut places) {
		// SAFETY: The windows are live, and the query fills a local.
		unsafe { GetWindowRect(window, place) }.ok()?;
	}

	Some(places)
}

fn overlap(one: HWND, other: HWND) -> bool {
	places([one, other]).is_some_and(|[one, other]| {
		one.left < other.right
			&& other.left < one.right
			&& one.top < other.bottom
			&& other.top < one.bottom
	})
}

fn contains(outer: HWND, inner: HWND) -> bool {
	places([outer, inner]).is_some_and(|[outer, inner]| {
		outer.left <= inner.left
			&& outer.top <= inner.top
			&& outer.right >= inner.right
			&& outer.bottom >= inner.bottom
	})
}
