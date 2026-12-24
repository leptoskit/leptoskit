//! Stable-Rust callable syntax for signals and memos (`count()` reads the
//! value).
//!
//! Stable Rust does not permit implementing the `Fn` traits directly, so each
//! readable handle implements `Deref<Target = dyn Fn() -> T + Send + Sync>` via
//! the zero-allocation callable-types layout witness pattern:
//! <https://github.com/dtolnay/case-studies/tree/master/callable-types>.
#![allow(unsafe_code)]

use std::mem::MaybeUninit;
use std::ops::Deref;

use crate::memo::ArcMemo;
use crate::memo::Memo;
use crate::signal::ArcReadSignal;
use crate::signal::ArcRwSignal;
use crate::signal::ArcWriteSignal;
use crate::signal::ReadSignal;
use crate::signal::RwSignal;
use crate::signal::Signal;
use crate::signal::WriteSignal;
use crate::traits::Get;
use crate::traits::Set;

/// Reinterprets `&S` as `&dyn Fn() -> T + Send + Sync` using a zero-overhead
/// layout-verified closure witness `C`.
///
/// # Safety
///
/// `C` must have identical size and alignment to `S`, and any valid `S` must be
/// a valid `C`.
unsafe fn reinterpret<'a, C, S, T>(
	_witness: &C,
	source: &'a S,
) -> &'a (dyn Fn() -> T + Send + Sync + 'static)
where
	C: Fn() -> T + Send + Sync + 'static,
{
	// SAFETY: guaranteed by the caller and asserted before invocation.
	unsafe { &*std::ptr::from_ref(source).cast::<C>() }
}

/// Reinterprets `&S` as `&dyn Fn(T) + Send + Sync` using a zero-overhead
/// layout-verified closure witness `C`.
///
/// # Safety
///
/// `C` must have identical size and alignment to `S`, and any valid `S` must be
/// a valid `C`.
unsafe fn reinterpret_set<'a, C, S, T>(
	_witness: &C,
	source: &'a S,
) -> &'a (dyn Fn(T) + Send + Sync + 'static)
where
	C: Fn(T) + Send + Sync + 'static,
{
	// SAFETY: guaranteed by the caller and asserted before invocation.
	unsafe { &*std::ptr::from_ref(source).cast::<C>() }
}

macro_rules! impl_callable_get {
	($ty:ident $(where $($bound:tt)+)?) => {
		impl<T> Deref for $ty<T>
		where
			T: Clone + Send + Sync + 'static,
			$($($bound)+)?
		{
			type Target = dyn Fn() -> T + Send + Sync;

			fn deref(&self) -> &Self::Target {
				let unread = MaybeUninit::<Self>::uninit();
				let read = move || {
					// SAFETY: this closure is only ever invoked through the reference
					// returned below, whose bytes are the live `Self` behind `self`.
					unsafe { unread.assume_init_ref() }.get()
				};
				assert_eq!(size_of_val(&read), size_of::<Self>());
				assert_eq!(align_of_val(&read), align_of::<Self>());
				// SAFETY: size and alignment of `read` match `Self`, its sole
				// capture is `MaybeUninit<Self>`, and the returned reference
				// inherits the lifetime of `&self`.
				unsafe { reinterpret(&read, self) }
			}
		}
	};
}

macro_rules! impl_callable_set {
	($ty:ident) => {
		impl<T> Deref for $ty<T>
		where
			T: Send + Sync + 'static,
		{
			type Target = dyn Fn(T) + Send + Sync;

			fn deref(&self) -> &Self::Target {
				let unwritten = MaybeUninit::<Self>::uninit();
				let write = move |value: T| {
					// SAFETY: this closure is only ever invoked through the reference
					// returned below, whose bytes are the live `Self` behind `self`.
					unsafe { unwritten.assume_init_ref() }.set(value);
				};
				assert_eq!(size_of_val(&write), size_of::<Self>());
				assert_eq!(align_of_val(&write), align_of::<Self>());
				// SAFETY: size and alignment of `write` match `Self`, its sole
				// capture is `MaybeUninit<Self>`, and the returned reference
				// inherits the lifetime of `&self`.
				unsafe { reinterpret_set(&write, self) }
			}
		}
	};
}

impl_callable_get!(RwSignal);
impl_callable_get!(ReadSignal);
impl_callable_get!(ArcRwSignal);
impl_callable_get!(ArcReadSignal);
impl_callable_get!(Signal);
impl_callable_get!(Memo where T: PartialEq);
impl_callable_get!(ArcMemo where T: PartialEq);
impl_callable_set!(WriteSignal);

impl_callable_set!(ArcWriteSignal);
