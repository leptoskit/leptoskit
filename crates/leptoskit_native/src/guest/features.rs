//! The optional `leptoskit_wire_features` export, through which the host
//! offers the wire formats it reads beyond those every host reads.
//!
//! A host that predates the export never calls it, and the guest then sends
//! only what every host reads.

#![allow(unsafe_code)]

/// Records the wire features the host reads; see
/// [`READ_FEATURES`](crate::wire::READ_FEATURES).
#[unsafe(no_mangle)]
pub extern "C" fn leptoskit_wire_features(features: i64) {
	super::panic::install();
	crate::wire::offer_features(features.cast_unsigned());
}
