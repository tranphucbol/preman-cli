//! The Rust port of `packages/core/src/data/`: the rows a collection run iterates over, read from a
//! JSON or CSV file (`--iteration-data`), and the row each iteration gets.

#![forbid(unsafe_code)]

mod js;
pub mod rows;

pub use rows::{load, row_for};
