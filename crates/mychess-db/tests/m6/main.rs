//! The `m6` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had 111 of
//! them (`docs/roteiro.md`).
//!
//! Every file of `tests/m6/` is a module here, and the helpers of
//! `tests/common/` they share are loaded once, at the root.

#[path = "../common/m3_3a_support.rs"]
mod m3_3a_support;
#[path = "../common/m6_1a_contract_support.rs"]
mod m6_1a_contract_support;
#[path = "../common/m6_1a_support.rs"]
mod m6_1a_support;
#[path = "../common/m6_3a_support.rs"]
mod m6_3a_support;
#[path = "../common/m6_4a_support.rs"]
mod m6_4a_support;
#[path = "../common/m6_4bc_support.rs"]
mod m6_4bc_support;

mod m6_1a_board;
mod m6_1a_compat;
mod m6_1a_contract_board;
mod m6_1a_contract_material;
mod m6_1a_contract_moves;
mod m6_1a_contract_saved;
mod m6_1a_material;
mod m6_1a_moves;
mod m6_1a_perf;
mod m6_1a_presets;
mod m6_1a_saved;
mod m6_1a_scan;
mod m6_2a_pattern_contract;
mod m6_2a_pattern_eval;
mod m6_2a_pattern_eval_contract;
mod m6_2a_pattern_model;
mod m6_2b_contract_presets;
mod m6_2b_contract_scan;
mod m6_2b_contract_store;
mod m6_2b_presets;
mod m6_2b_scan;
mod m6_2b_store;
mod m6_3a_contract_finder;
mod m6_3a_contract_match;
mod m6_3a_contract_parse;
mod m6_3a_contract_write;
mod m6_3a_spelling;
mod m6_3a_tables;
mod m6_3a_write;
mod m6_4a_select;
mod m6_4a_table;
mod m6_4b_damage;
mod m6_4b_histogram;
mod m6_4b_rating;
mod m6_4b_stats;
mod m6_4c_property;
mod m6_4c_tracker;
