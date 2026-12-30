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

/// The part of a window that is painted, in the window's own pixels.
#[derive(Clone, Copy)]
struct Part {
	window: HWND,
	area: RECT,
}

impl Part {
	/// What `dc` lets be painted of `window`: a long label in a page only
	/// needs what shows of it. `None` when that is nothing.
	fn visible(window: HWND, dc: HDC) -> Option<Self> {
		let mut client = RECT::default();
		let mut clip = RECT::default();
		let mut area = RECT::default();
		// SAFETY: The window and its DC are live, and the calls fill locals.
		unsafe {
			GetClientRect(window, &raw mut client).ok()?;
			GetClipBox(dc, &raw mut clip);
			IntersectRect(&raw mut area, &raw const client, &raw const clip)
				.as_bool()
				.then_some(Self { window, area })
		}
	}

	/// All of `window`.
	fn whole(window: HWND) -> Option<Self> {
		let mut area = RECT::default();
		// SAFETY: As above.
		unsafe { GetClientRect(window, &raw mut area) }.ok()?;
		Some(Self { window, area })
	}

	const fn size(&self) -> [i32; 2] {
		[
			self.area.right - self.area.left,
			self.area.bottom - self.area.top,
		]
	}

	/// Where `other` starts, seen from the corner of this part.
	fn find(&self, other: HWND) -> POINT {
		let mut corner = [POINT::default()];
		// SAFETY: Both windows are live and belong to this thread.
		unsafe {
			MapWindowPoints(Some(other), Some(self.window), &mut corner);
		}
		POINT {
			x: corner[0].x - self.area.left,
			y: corner[0].y - self.area.top,
		}
	}

	/// Tells which children of `around` are in this part. Layout has placed
	/// them, so this asks Windows for one place, not for one of each child.
	fn holds(&self, around: &Widget) -> impl Fn(&Widget) -> bool + use<> {
		let mut from = self.find(around.content());

		if around.document.is_some() {
			// Children are laid out from the outside of the border.
			let border = around.props.borrow().border_width.unwrap_or(0.0).max(0.0);
			let border = (border * around.scale()).round() as i32;
			from.x -= border;
			from.y -= border;
		}

		let [width, height] = self.size();

		move |child| {
			let scale = child.scale();
			let [x, y, _, _] = child.layout.get();
			let [left, top, right, bottom] = child.composition_bounds.get();
			// Whether a side of the child is in the part. Each place is
			// rounded to a pixel, which may be the next one here.
			let meets = |from: i32, at: f32, start: f32, end: f32, length: i32| {
				let [start, end] = [start, end].map(|edge| (at + edge) * scale + from as f32);
				start < end && start - 1.0 < length as f32 && end + 1.0 > 0.0
			};

			meets(from.x, x, left, right, width) && meets(from.y, y, top, bottom, height)
		}
	}
}

/// A picture that takes the place of a part of a window.
struct Canvas {
	dc: HDC,
	bitmap: HBITMAP,
	previous: HGDIOBJ,
	part: Part,
}

impl Canvas {
	/// An unpainted canvas with the pixel format of `dc`, or `None` when
	/// Windows has no room for it.
	fn new(dc: HDC, part: Part) -> Option<Self> {
		let [width, height] = part.size();
		// SAFETY: The caller lends a live DC. Both new handles go to the canvas,
		// or are given back here.
		unsafe {
			let memory = CreateCompatibleDC(Some(dc));

			if memory.is_invalid() {
				return None;
			}

			let bitmap = CreateCompatibleBitmap(dc, width, height);

			if bitmap.is_invalid() {
				let _ = DeleteDC(memory);
				return None;
			}

			let previous = SelectObject(memory, bitmap.into());

			Some(Self {
				dc: memory,
				bitmap,
				previous,
				part,
			})
		}
	}

	/// A brush that paints this picture.
	fn into_brush(self) -> Option<Brush> {
		// SAFETY: A bitmap makes a brush only once no DC has it selected. The
		// brush keeps a copy, so the canvas can go.
		let brush = unsafe {
			SelectObject(self.dc, self.previous);
			CreatePatternBrush(self.bitmap)
		};
		(!brush.is_invalid()).then_some(Brush(brush))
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
/// what is drawn behind it, and `dc` set to put it in its place. `None` for a
/// label with a background of its own, for one on a single color, which its
/// own brush has, and when Windows has no room for the picture.
pub(crate) fn brush(label: &Widget, window: HWND, dc: HDC) -> Option<Brush> {
	if !label.shows_behind() {
		return None;
	}

	let part = Part::visible(window, dc)?;
	let layers = layers(label, part)?;
	let canvas = Canvas::new(dc, part)?;
	let [right, bottom] = part.size();
	let all = RECT {
		right,
		bottom,
		..RECT::default()
	};
	// SAFETY: The canvas and the label's brush are live.
	unsafe {
		FillRect(canvas.dc, &raw const all, label.brush.borrow().0);
	}

	for layer in layers.iter().rev() {
		// SAFETY: The saved state is restored right after.
		unsafe {
			let saved = SaveDC(canvas.dc);
			paint_own(&layer.around, &canvas);
			let _ = RestoreDC(canvas.dc, saved);
		}

		for widget in &layer.under {
			paint_all(widget, &canvas)?;
		}
	}

	let brush = canvas.into_brush()?;
	// SAFETY: The caller lends a live DC.
	unsafe {
		let _ = SetBrushOrgEx(dc, part.area.left, part.area.top, None);
	}
	Some(brush)
}

/// What is behind `part` of `label`, from the nearest to the first that covers
/// all of the label, or `None` when that is a single color.
fn layers(label: &Widget, part: Part) -> Option<Vec<Layer>> {
	let mut current = label.this()?;
	let mut layers = Vec::new();
	let mut plain = true;

	loop {
		let parent = current.parent.borrow().upgrade();
		let Some(around) = parent else {
			break;
		};
		let holds = part.holds(&around);
		let under = around
			.children
			.borrow()
			.iter()
			.take_while(|child| !Rc::ptr_eq(child, &current))
			.filter(|child| child.shell.is_none() && holds(child) && child.visible())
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
/// `None` when Windows has no room for the group.
fn paint_all(widget: &Rc<Widget>, canvas: &Canvas) -> Option<()> {
	let opacity = widget.group_opacity();

	if opacity >= 1.0 {
		return paint_group(widget, canvas);
	}

	let [width, height] = canvas.part.size();
	let group = Canvas::new(canvas.dc, canvas.part)?;
	// SAFETY: Both canvases are live and of one size.
	unsafe {
		let _ = BitBlt(
			group.dc,
			0,
			0,
			width,
			height,
			Some(canvas.dc),
			0,
			0,
			SRCCOPY,
		);
		paint_group(widget, &group)?;
		let _ = AlphaBlend(
			canvas.dc,
			0,
			0,
			width,
			height,
			group.dc,
			0,
			0,
			width,
			height,
			BLENDFUNCTION {
				BlendOp: AC_SRC_OVER as u8,
				BlendFlags: 0,
				SourceConstantAlpha: (opacity * 255.0).round() as u8,
				AlphaFormat: 0,
			},
		);
	}
	Some(())
}

fn paint_group(widget: &Rc<Widget>, canvas: &Canvas) -> Option<()> {
	// SAFETY: The saved state is restored at the end.
	let saved = unsafe { SaveDC(canvas.dc) };
	paint_own(widget, canvas);

	if widget.document.is_some() {
		let at = canvas.part.find(widget.frame);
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

	let holds = canvas.part.holds(widget);
	let painted = widget
		.children
		.borrow()
		.iter()
		.filter(|child| child.shell.is_none() && holds(child) && child.visible())
		.try_for_each(|child| paint_all(child, canvas));

	// SAFETY: As above.
	unsafe {
		let _ = RestoreDC(canvas.dc, saved);
	}
	painted
}

/// Paints what `widget` itself draws, and leaves the canvas clipped to the
/// widget when that clips what it holds.
fn paint_own(widget: &Widget, canvas: &Canvas) {
	let at = canvas.part.find(widget.frame);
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

	// Windows doesn't paint an empty window either.
	if bounds.right <= 0 || bounds.bottom <= 0 {
		return;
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

/// Has the labels in front of `widget` paint again after it changed what they
/// show of it on its own, outside a batch.
pub(crate) fn repaint_labels_over(widget: &Widget) {
	let (Some(mut current), Some(changed)) = (widget.this(), Part::whole(widget.composition))
	else {
		return;
	};

	loop {
		let parent = current.parent.borrow().upgrade();
		let Some(around) = parent else {
			return;
		};

		let children = around.children.borrow();
		let in_front = children
			.iter()
			.skip_while(|child| !Rc::ptr_eq(child, &current))
			.skip(1);
		repaint_labels(in_front, &around, changed);
		drop(children);

		current = around;
	}
}

/// Has the labels in `widgets`, children of `around`, paint again where they
/// are over the `changed` part.
fn repaint_labels<'a>(
	widgets: impl Iterator<Item = &'a Rc<Widget>>,
	around: &Widget,
	changed: Part,
) {
	let holds = changed.holds(around);

	for widget in widgets {
		if widget.shell.is_some() || !holds(widget) || !widget.visible() {
			continue;
		}

		if widget.shows_behind() {
			for window in [Some(widget.frame), widget.control].into_iter().flatten() {
				// SAFETY: The windows are live; painting comes later.
				unsafe {
					let _ = InvalidateRect(Some(window), None, false);
				}
			}
		}

		repaint_labels(widget.children.borrow().iter(), widget, changed);
	}
}

/// Whether all of `inner` is in `outer`, on the screen.
fn contains(outer: HWND, inner: HWND) -> bool {
	let place = |window| {
		let mut place = RECT::default();
		// SAFETY: The window is live, and the query fills a local.
		unsafe { GetWindowRect(window, &raw mut place) }
			.is_ok()
			.then_some(place)
	};
	place(outer)
		.zip(place(inner))
		.is_some_and(|(outer, inner)| {
			outer.left <= inner.left
				&& outer.top <= inner.top
				&& outer.right >= inner.right
				&& outer.bottom >= inner.bottom
		})
}
