//! Mutation testing for the leptoskit workspace.
//!
//! [cargo-mutants](https://mutants.rs) makes small changes to the code, such
//! as `<` for `<=`, and runs the package's tests against each. A change that no
//! test notices is a mistake that could be merged unnoticed.
//!
//! This crate decides which changes are worth making and reports the result:
//!
//! - cargo-mutants reads source without evaluating `cfg`, so it also changes
//!   code that this machine doesn't build, and then reports that no test
//!   noticed. Most of this repository's platform code is like that on any one
//!   machine. [`left_out`] finds it, so that it's left out.
//! - Each package is tested on its own, so one whose tests already fail
//!   doesn't stop the others.

pub mod left_out;
pub mod predicate;
pub mod report;
pub mod run;
