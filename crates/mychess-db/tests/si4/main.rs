//! The `si4` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had 111 of
//! them (`docs/roteiro.md`).
//!
//! Every file of `tests/si4/` is a module here, and the helpers of
//! `tests/common/` they share are loaded once, at the root.

#[path = "../common/si4_builder.rs"]
mod si4_builder;
#[path = "../common/si4_write_support.rs"]
mod si4_write_support;

mod si4_corruption;
mod si4_header_entry;
mod si4_names;
mod si4_open;
mod si4_record;
mod si4_write_atomic;
mod si4_write_compact;
mod si4_write_compat;
mod si4_write_create_header;
mod si4_write_entry;
mod si4_write_games;
mod si4_write_names;
mod si4_write_pgn_roundtrip;
mod si4_write_si3;
