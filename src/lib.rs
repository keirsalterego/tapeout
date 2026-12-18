//! tapeout: a boolean formula in, a verified two-layer chip layout out.
//!
//! I'm building a miniature of the path a real chip takes before it goes to
//! the factory: synthesis turns the formula into gates, placement puts the
//! gates on a grid, routing draws the wires, and then the layout is checked
//! twice from its own geometry, against the wiring rules (DRC) and against the
//! formula (LVS). Last, I work out the smallest set of test inputs that catches
//! every stuck wire that can change the answer.
//!
//! Everything here is exhaustive on purpose: at most 4 inputs means at most 16
//! truth-table rows, so every proof is "I tried every case", not "I sampled".
#![warn(missing_docs)]

// Each module documents itself with `//!` inside its own file. I keep outer
// `///` docs off these declarations, because rustdoc would then resolve the
// module's intra-doc links from here, where names like `Expr` are not in scope.

// Errors for every stage, with the exact user-facing texts and exit codes.
pub mod error;
// The pipeline stages (rustfmt sorts these; the flow is parse → synth →
// place → route → the checkers).
pub mod parse;
pub mod place;
pub mod route;
pub mod synth;
// Seedable randomness and the formula generator, for the self-checks. The
// spec calls generate.rs gen.rs, but `gen` is reserved in Rust 2024.
pub mod generate;
pub mod rng;
