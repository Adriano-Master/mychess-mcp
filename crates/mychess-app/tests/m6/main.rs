//! The `m6` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had more of
//! them than the disk could hold (`docs/roteiro.md`).
//!
//! Every file of `tests/m6/` is a module here, and the helpers
//! they share are loaded once, at the root.

#[path = "../m6_1b_common/mod.rs"]
mod m6_1b_common;
#[path = "../m6_2c_common/mod.rs"]
mod m6_2c_common;
#[path = "../m6_3b_common/mod.rs"]
mod m6_3b_common;
#[path = "../m6_4_common/mod.rs"]
mod m6_4_common;

mod m6_1b_contract_forms;
mod m6_1b_contract_saved;
mod m6_1b_contract_search;
mod m6_1b_forms;
mod m6_1b_saved;
mod m6_1b_search;
mod m6_2c_contract_editor;
mod m6_2c_contract_saved;
mod m6_2c_contract_search;
mod m6_2c_editor;
mod m6_2c_saved;
mod m6_2c_search;
mod m6_3b_extra_finder;
mod m6_3b_extra_player_info;
mod m6_3b_extra_spelling;
mod m6_3b_finder;
mod m6_3b_fixes;
mod m6_3b_fixes2;
mod m6_3b_player_info;
mod m6_3b_spelling;
mod m6_4_charts;
mod m6_4_crosstable;
mod m6_4_extra_charts;
mod m6_4_extra_crosstable;
mod m6_4_extra_tracker;
mod m6_4_fix_round;
mod m6_4_fixes;
mod m6_4_tracker;
mod m6_spelling_followups;
