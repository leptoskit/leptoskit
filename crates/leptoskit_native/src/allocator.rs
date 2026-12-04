//! A size-class allocator for the native Wasm guest.
//!
//! A guest that rebuilds its screen after an event allocates a few thousand
//! blocks of a handful of sizes and frees most of them in the next frame:
//! element lists, strings, and node lists. The allocator Rust gives
//! `wasm32-unknown-unknown`, dlmalloc, is charged about 1,750 units of fuel to
//! place a block the size of an element list, a fifth of such a frame's fuel.
//! This one keeps a free list per size class, so taking or returning one of
//! those blocks is a few dozen instructions, and hands larger or over-aligned
//! requests to the allocator beneath it.
//!
//! A block returned to a class stays with that class: the guest's heap grows
//! to the most each class held at once and does not shrink back.
#![allow(
	unsafe_code,
	reason = "an allocator hands out raw memory, and its free lists live in the blocks they link"
)]

use std::alloc::GlobalAlloc;
use std::alloc::Layout;
use std::cell::UnsafeCell;
use std::ptr;

/// The alignment every class block has, and the most a request may ask for
/// before it goes to the allocator beneath.
const ALIGN: usize = 16;
/// The largest request a class serves: a list of twenty elements fits.
const MAX_SMALL: usize = 16 * 1024;
/// How much a refill takes from the allocator beneath at once.
const CHUNK: usize = 64 * 1024;
/// Sizes up to this step by `ALIGN`; past it, each power of two splits into
/// four classes, so a block wastes at most a fifth of itself.
const LINEAR: usize = 128;
/// Classes: eight below `LINEAR`, then four per power of two up to
/// `MAX_SMALL`.
const CLASSES: usize =
	8 + 4 * (MAX_SMALL.trailing_zeros() as usize - LINEAR.trailing_zeros() as usize);

/// The class that serves `size`, which is at most `MAX_SMALL` and not zero.
#[inline]
const fn class_of(size: usize) -> usize {
	if size <= LINEAR {
		return size.div_ceil(ALIGN) - 1;
	}

	let last = size - 1;
	// `size` lies in (2^power, 2^(power + 1)].
	let power = (usize::BITS - 1 - last.leading_zeros()) as usize;
	let step = (last >> (power - 2)) & 3;
	8 + (power - LINEAR.trailing_zeros() as usize) * 4 + step
}

/// The size of a block of `class`.
#[inline]
const fn class_size(class: usize) -> usize {
	if class < 8 {
		return (class + 1) * ALIGN;
	}

	let power = (class - 8) / 4 + LINEAR.trailing_zeros() as usize;
	let step = (class - 8) % 4;
	(1 << power) + (step + 1) * (1 << (power - 2))
}

/// Whether `layout` is served by a class.
#[inline]
const fn is_small(layout: Layout) -> bool {
	layout.size() <= MAX_SMALL && layout.align() <= ALIGN
}

struct State {
	/// The first free block of each class; each free block holds the next.
	free: [*mut u8; CLASSES],
	/// The unused rest of the last chunk.
	next: usize,
	end: usize,
}

/// Serves small requests from per-class free lists over `B`, and every other
/// request from `B` itself.
pub(crate) struct Allocator<B> {
	backing: B,
	state: UnsafeCell<State>,
}

// SAFETY: the guest runs on one thread: `wasm32-unknown-unknown` without the
// `atomics` feature has no way to start another, so the state is never
// reached from two threads.
#[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
unsafe impl<B: Sync> Sync for Allocator<B> {}

impl<B: GlobalAlloc> Allocator<B> {
	pub(crate) const fn new(backing: B) -> Self {
		Self {
			backing,
			state: UnsafeCell::new(State {
				free: [ptr::null_mut(); CLASSES],
				next: 0,
				end: 0,
			}),
		}
	}

	/// A block of `class`, from its free list or the current chunk.
	///
	/// # Safety
	///
	/// No other call into this allocator may be running.
	#[inline]
	#[expect(
		clippy::cast_ptr_alignment,
		reason = "every class block starts at an `ALIGN` boundary"
	)]
	unsafe fn take(&self, class: usize) -> *mut u8 {
		// SAFETY: the caller rules out any other access to the state.
		let state = unsafe { &mut *self.state.get() };
		let head = state.free[class];

		if !head.is_null() {
			// SAFETY: a free block holds the address of the next one in its
			// first word, written by `give`, and is aligned for it.
			state.free[class] = unsafe { head.cast::<*mut u8>().read() };
			return head;
		}

		let size = class_size(class);

		if state.end - state.next < size {
			// The rest of this chunk is too small for the block: it is left
			// unused, at most a block's worth.
			// SAFETY: the layout is non-zero and its alignment a power of two.
			let chunk = unsafe {
				self.backing
					.alloc(Layout::from_size_align_unchecked(CHUNK, ALIGN))
			};

			if chunk.is_null() {
				return chunk;
			}

			state.next = chunk.addr();
			state.end = state.next + CHUNK;
		}

		let block = state.next;
		state.next += size;
		ptr::with_exposed_provenance_mut(block)
	}

	/// Returns `block` to the free list of `class`.
	///
	/// # Safety
	///
	/// `block` came from `take(class)` and is no longer used, and no other
	/// call into this allocator may be running.
	#[inline]
	#[expect(
		clippy::cast_ptr_alignment,
		reason = "every class block starts at an `ALIGN` boundary"
	)]
	unsafe fn give(&self, block: *mut u8, class: usize) {
		// SAFETY: the caller rules out any other access to the state.
		let state = unsafe { &mut *self.state.get() };
		// SAFETY: the block is at least `ALIGN` bytes, aligned to it, and
		// unused, so its first word can hold the link.
		unsafe { block.cast::<*mut u8>().write(state.free[class]) };
		state.free[class] = block;
	}
}

// SAFETY: every block handed out is either a class block of at least the
// requested size at an `ALIGN` boundary, carved from chunks that are never
// returned, or comes from `B` with the caller's layout; a block is returned
// to wherever its layout says it came from.
unsafe impl<B: GlobalAlloc> GlobalAlloc for Allocator<B> {
	// Every allocation of the guest comes through the global allocator's
	// shim, which called this as a function of its own, and in the
	// interpreter a call costs as much as taking a block.
	#[expect(
		clippy::inline_always,
		reason = "the shim is this function's only caller on the hot path"
	)]
	#[inline(always)]
	unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
		if is_small(layout) {
			// SAFETY: the guest is single-threaded, so nothing else is in
			// the allocator.
			unsafe { self.take(class_of(layout.size())) }
		} else {
			// SAFETY: the caller's layout has a non-zero size.
			unsafe { self.backing.alloc(layout) }
		}
	}

	#[expect(
		clippy::inline_always,
		reason = "the shim is this function's only caller on the hot path"
	)]
	#[inline(always)]
	unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
		if is_small(layout) {
			// SAFETY: a small layout's block came from its class, and the
			// caller no longer uses it.
			unsafe { self.give(block, class_of(layout.size())) };
		} else {
			// SAFETY: a large layout's block came from the backing allocator
			// with this layout.
			unsafe { self.backing.dealloc(block, layout) };
		}
	}

	#[inline]
	unsafe fn realloc(&self, block: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
		// SAFETY: the caller guarantees `new_size`, rounded up to the
		// alignment, does not overflow.
		let new_layout = unsafe { Layout::from_size_align_unchecked(new_size, layout.align()) };

		match (is_small(layout), is_small(new_layout)) {
			(true, true) if class_of(layout.size()) == class_of(new_size) => block,
			// SAFETY: both blocks belong to the backing allocator.
			(false, false) => unsafe { self.backing.realloc(block, layout, new_size) },
			_ => {
				// SAFETY: `new_layout` has a non-zero size.
				let moved = unsafe { self.alloc(new_layout) };

				if !moved.is_null() {
					// SAFETY: both blocks hold at least the smaller size and
					// do not overlap; the old one is then returned unused.
					unsafe {
						ptr::copy_nonoverlapping(block, moved, layout.size().min(new_size));
						self.dealloc(block, layout);
					}
				}

				moved
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use std::alloc::System;

	use super::*;

	#[test]
	fn classes_cover_every_size_with_little_waste() {
		let mut previous = 0;

		for class in 0..CLASSES {
			let size = class_size(class);
			assert!(size > previous, "class {class} grows");
			assert_eq!(size % ALIGN, 0, "class {class} keeps blocks aligned");
			assert_eq!(class_of(size), class, "a class's own size maps to it");
			assert_eq!(
				class_of(previous + 1),
				class,
				"the size past the last class maps here"
			);
			previous = size;
		}

		assert_eq!(previous, MAX_SMALL);

		for size in 1..=MAX_SMALL {
			let block = class_size(class_of(size));
			assert!(block >= size, "{size} fits its class");
			assert!(
				size <= ALIGN || block * 4 <= size * 5 + ALIGN * 4,
				"{size} wastes at most a fifth in a {block}-byte block"
			);
		}
	}

	#[test]
	fn blocks_hold_their_contents_until_freed_and_are_reused() {
		let allocator = Allocator::new(System);
		let sizes = [
			1, 15, 16, 17, 100, 128, 129, 784, 3136, 11_760, 16_384, 16_385, 100_000,
		];
		let mut blocks = Vec::new();

		for round in 0..3_u8 {
			for (index, &size) in sizes.iter().enumerate() {
				let layout = Layout::from_size_align(size, 8).unwrap();
				// SAFETY: the layout is non-zero.
				let block = unsafe { allocator.alloc(layout) };
				assert!(!block.is_null());
				assert_eq!(block.addr() % 8, 0);
				let fill = round.wrapping_mul(31).wrapping_add(index as u8);
				// SAFETY: the block holds `size` bytes.
				unsafe { ptr::write_bytes(block, fill, size) };
				blocks.push((block, layout, fill));
			}
		}

		for &(block, layout, fill) in &blocks {
			// SAFETY: every block is live and was filled whole.
			let bytes = unsafe { std::slice::from_raw_parts(block, layout.size()) };
			assert!(
				bytes.iter().all(|&byte| byte == fill),
				"no block overlaps another"
			);
		}

		for (block, layout, _) in blocks {
			// SAFETY: each block is freed once with its own layout.
			unsafe { allocator.dealloc(block, layout) };
		}

		// A freed block is the next one its class hands out.
		let layout = Layout::from_size_align(784, 8).unwrap();
		// SAFETY: the layout is non-zero.
		let first = unsafe { allocator.alloc(layout) };
		// SAFETY: freed once with its layout.
		unsafe { allocator.dealloc(first, layout) };
		// SAFETY: the layout is non-zero.
		let again = unsafe { allocator.alloc(layout) };
		assert_eq!(again, first);
		// SAFETY: freed once with its layout.
		unsafe { allocator.dealloc(again, layout) };
	}

	#[test]
	fn realloc_keeps_contents_across_classes_and_the_backing() {
		let allocator = Allocator::new(System);
		let mut layout = Layout::from_size_align(8, 8).unwrap();
		// SAFETY: the layout is non-zero.
		let mut block = unsafe { allocator.alloc(layout) };

		for (index, byte) in (0..8_u8).enumerate() {
			// SAFETY: the block holds eight bytes.
			unsafe { block.add(index).write(byte) };
		}

		for new_size in [12, 100, 784, 20_000, 200_000, 3_000, 9] {
			// SAFETY: the block is live, with this layout.
			block = unsafe { allocator.realloc(block, layout, new_size) };
			assert!(!block.is_null());
			layout = Layout::from_size_align(new_size, 8).unwrap();
			// SAFETY: the block holds at least eight bytes.
			let bytes = unsafe { std::slice::from_raw_parts(block, 8) };
			assert_eq!(
				bytes,
				[0, 1, 2, 3, 4, 5, 6, 7],
				"after growing to {new_size}"
			);
		}

		// SAFETY: freed once with its layout.
		unsafe { allocator.dealloc(block, layout) };
	}

	#[test]
	fn over_aligned_requests_go_to_the_backing_allocator() {
		let allocator = Allocator::new(System);
		let layout = Layout::from_size_align(64, 64).unwrap();
		// SAFETY: the layout is non-zero.
		let block = unsafe { allocator.alloc(layout) };
		assert_eq!(block.addr() % 64, 0);
		// SAFETY: freed once with its layout.
		unsafe { allocator.dealloc(block, layout) };
	}
}
