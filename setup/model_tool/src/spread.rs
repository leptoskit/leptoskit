//! Work shared out to threads whose answers come back in the order they were asked for.
//! Nothing is summed across threads, so any number of them gives the same bits. Without
//! the `host` feature one thread does it all.
#[cfg(feature = "host")]
use rayon::prelude::*;

/// Items that one thread takes at a time when each is a small piece of arithmetic.
const CHUNK: usize = 1024;

/// `work` of every item, each worth a thread of its own.
pub fn each<T: Sync, R: Send>(items: &[T], work: impl Fn(&T) -> R + Sync + Send) -> Vec<R> {
	#[cfg(feature = "host")]
	return items.par_iter().map(work).collect();

	#[cfg(not(feature = "host"))]
	items.iter().map(work).collect()
}

/// `work` of every index below `count`, many to a thread.
pub fn count<R: Send>(count: usize, work: impl Fn(usize) -> R + Sync + Send) -> Vec<R> {
	#[cfg(feature = "host")]
	return (0..count)
		.into_par_iter()
		.with_min_len(CHUNK)
		.map(work)
		.collect();

	#[cfg(not(feature = "host"))]
	{
		let _ = CHUNK;
		(0..count).map(work).collect()
	}
}
