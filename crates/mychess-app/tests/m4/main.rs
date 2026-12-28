//! The `m4` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had more of
//! them than the disk could hold (`docs/roteiro.md`).
//!
//! Every file of `tests/m4/` is a module here, and the helpers
//! they share are loaded once, at the root.

#[path = "../m2_6_layout_common/mod.rs"]
mod m2_6_layout_common;
#[path = "../m4_3_common/mod.rs"]
mod m4_3_common;
#[path = "../m4_4_common/mod.rs"]
mod m4_4_common;
#[path = "../m4_5_common/mod.rs"]
mod m4_5_common;
#[path = "../m4_6_common/mod.rs"]
mod m4_6_common;
#[path = "../m4_7_common/mod.rs"]
mod m4_7_common;
#[path = "../m4_7_wire_common/mod.rs"]
mod m4_7_wire_common;
#[path = "../m4_8_common/mod.rs"]
mod m4_8_common;

mod m4_10_close_config;
mod m4_10_close_flow;
mod m4_10_fixes;
mod m4_10_fixes_continue;
mod m4_10a_core;
mod m4_10b_layout;
mod m4_10b_pure;
mod m4_10b_run;
mod m4_10c_review_write;
mod m4_11_walk;
mod m4_3_edge;
mod m4_3_import;
mod m4_3_list;
mod m4_3_options_flow;
mod m4_3_process;
mod m4_3_pure;
mod m4_3_runs;
mod m4_3_storage;
mod m4_4_controls;
mod m4_4_edit;
mod m4_4_merge;
mod m4_4_pure;
mod m4_5_arrows;
mod m4_5_bar;
mod m4_5_prefs;
mod m4_5_pure;
mod m4_6_decision;
mod m4_6_run;
mod m4_6b_batch;
mod m4_7_axes;
mod m4_7_series;
mod m4_7_view;
mod m4_7_wire_prefs;
mod m4_7_wire_state;
mod m4_8_automove;
mod m4_8_exclusion;
mod m4_8_pure;
mod m4_8_shootout;
mod m4_8_threat;
mod m4_9_line;
