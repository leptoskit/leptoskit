//! The service: what `lk` runs when an app declares `[services.analytics]`.
//!
//! Two ways in, one pipeline:
//!
//! - `POST v1/batch` takes the binary batch format ([`crate::wire`]), which
//!   leptoskit's own clients send.
//! - The `capture` operation takes the same events as JSON, for clients in
//!   other languages and for curl.
//!
//! Both validate on the request's task ([`accept`]), queue the rows, and
//! answer once the batch writer has committed them ([`ingest`]).
//!
//! Crash reports come in on their own, at `POST v1/crashes`, which takes
//! [`crash::Report`](crate::crash::Report)s and nothing else
//! ([`crash_store`]). The names of a web build's functions come from the
//! app's server, at `POST v1/crashes/names` ([`crash_names`]).
//!
//! With only the `ops` feature, this module is the service's reads: the
//! operations in [`query`], [`read`], and [`crashes`] and the views they
//! answer with, for a caller such as the admin or the app's own server.
//! Their bodies, and the rest of the service, come with the `service`
//! feature.

#[cfg(feature = "service")]
pub mod accept;
#[cfg(feature = "service")]
pub mod catalogue;
#[cfg(feature = "service")]
pub mod channel;
#[cfg(feature = "service")]
pub mod crash_names;
#[cfg(feature = "service")]
pub mod crash_store;
pub mod crashes;
#[cfg(feature = "service")]
pub mod groups;

#[cfg(feature = "service")]
pub mod ingest;
#[cfg(feature = "service")]
pub mod limits;
#[cfg(feature = "service")]
pub mod managed;
#[cfg(feature = "service")]
pub mod otlp;
#[cfg(feature = "service")]
pub mod persons;
pub mod query;
pub mod read;
mod schema;
#[cfg(feature = "service")]
mod serve;
#[cfg(feature = "service")]
pub mod sessions;
#[cfg(feature = "service")]
pub mod tables;
pub mod tail;
/// The throwaway server the Postgres tests share with the other crates'.
#[cfg(all(test, feature = "postgres"))]
#[allow(dead_code, reason = "these tests use part of what it offers")]
#[path = "../../../leptoskit_db/tests/support/postgres.rs"]
mod test_postgres;
#[cfg(feature = "service")]
pub mod ua;

pub use schema::MIGRATION_SQL;
#[cfg(feature = "service")]
pub use serve::*;
