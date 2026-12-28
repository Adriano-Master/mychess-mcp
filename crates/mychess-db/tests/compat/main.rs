//! The `compat` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had 111 of
//! them (`docs/roteiro.md`).
//!
//! Every file of `tests/compat/` is a module here, and the helpers of
//! `tests/common/` they share are loaded once, at the root.

mod compat_si4_bases;
mod compat_si4_smoke;
