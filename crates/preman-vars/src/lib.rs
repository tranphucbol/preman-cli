//! The Rust port of `packages/core/src/vars/` (`core::vars` in the glossary): the layered variable
//! [`store`], `{{token}}` substitution in [`interpolate`], an authored string or list resolved
//! where no script runs in [`template`], and the deterministic half of the `{{$name}}` generators
//! in [`dynamic`] (which names exist, and what preman suggests for one that does not).
//!
//! Dynamic values come from an injected [`interpolate::DynamicSource`]; the faker-js generators
//! themselves are random and stay with the caller.

pub mod dynamic;
pub mod interpolate;
pub mod store;
pub mod template;

#[cfg(test)]
mod tests;
