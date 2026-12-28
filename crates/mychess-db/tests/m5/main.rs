//! The `m5` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had 111 of
//! them (`docs/roteiro.md`).
//!
//! Every file of `tests/m5/` is a module here, and the helpers of
//! `tests/common/` they share are loaded once, at the root.

#[path = "../common/m3_3a_support.rs"]
mod m3_3a_support;
#[path = "../common/m5_1_support.rs"]
mod m5_1_support;
#[path = "../common/m5_3_support.rs"]
mod m5_3_support;
#[path = "../common/m5_7_support.rs"]
mod m5_7_support;
#[path = "../common/si4_builder.rs"]
mod si4_builder;

mod m5_1_tree_best;
mod m5_1_tree_damage;
mod m5_1_tree_sort;
mod m5_1_tree_state;
mod m5_1_tree_stats;
mod m5_3_stc_bytemap;
mod m5_3_stc_engine;
mod m5_3_stc_format;
mod m5_3_stc_io;
mod m5_3_stc_policy;
mod m5_3_stc_prime;
mod m5_3_stc_review;
mod m5_3_stc_robust;
mod m5_4a_contract_engine;
mod m5_4a_contract_stm;
mod m5_4a_engine;
mod m5_4a_fixes_stm;
mod m5_4a_stm_format;
mod m5_4a_stm_prop;
mod m5_7_classify;
mod m5_7_novelty;
mod m5_7_set_eco;
mod m5_7_stats;
