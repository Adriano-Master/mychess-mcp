//! The `m5` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had more of
//! them than the disk could hold (`docs/roteiro.md`).
//!
//! Every file of `tests/m5/` is a module here, and the helpers
//! they share are loaded once, at the root.

#[path = "../m5_2_common/mod.rs"]
mod m5_2_common;
#[path = "../m5_4b_common/mod.rs"]
mod m5_4b_common;
#[path = "../m5_7b_common/mod.rs"]
mod m5_7b_common;

mod m5_2_tree_adjust;
mod m5_2_tree_click;
mod m5_2_tree_errors;
mod m5_2_tree_proptest;
mod m5_2_tree_pure;
mod m5_2_tree_refresh;
mod m5_2_tree_regress_filter;
mod m5_2_tree_regress_lock;
mod m5_2_tree_regress_race;
mod m5_2_tree_table;
mod m5_2bc_best;
mod m5_2bc_lock;
mod m5_2bc_open_tree;
mod m5_2bc_training;
mod m5_3_scid_database_flag;
mod m5_3b_contract_invalidation;
mod m5_3b_contract_jobs;
mod m5_3b_contract_prefs;
mod m5_3b_fixes_race;
mod m5_3b_fixes_race2;
mod m5_3b_invalidation;
mod m5_3b_jobs;
mod m5_3b_prefs;
mod m5_4b_contract_files;
mod m5_4b_contract_jobs;
mod m5_4b_contract_quit;
mod m5_4b_contract_view;
mod m5_4b_fixes_review;
mod m5_4b_mask_files;
mod m5_4b_mask_tree;
mod m5_6b_book_pending;
mod m5_6d_book_export;
mod m5_6d_fixes;
mod m5_7b_browser;
mod m5_7b_classify;
mod m5_7b_identify_novelty;
mod m5_fixes_app;
