//! The `m3` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had 111 of
//! them (`docs/roteiro.md`).
//!
//! Every file of `tests/m3/` is a module here, and the helpers of
//! `tests/common/` they share are loaded once, at the root.

#[path = "../common/m3_3a_support.rs"]
mod m3_3a_support;
#[path = "../common/m3_3b_support.rs"]
mod m3_3b_support;

mod m3_3a_filter;
mod m3_3a_gaps;
mod m3_3a_header_search;
mod m3_3b_export;
mod m3_3b_import;
mod m3_3b_roundtrip;
mod m3_3c_pgn_database;
mod m3_5_sort;
mod m3_7_saved_search;
mod m3_8_create_cleanup;
