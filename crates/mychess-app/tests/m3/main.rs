//! The `m3` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had more of
//! them than the disk could hold (`docs/roteiro.md`).
//!
//! Every file of `tests/m3/` is a module here, and the helpers
//! they share are loaded once, at the root.

#[path = "../m3_4a_common/mod.rs"]
mod m3_4a_common;
#[path = "../m3_4c_common/mod.rs"]
mod m3_4c_common;
#[path = "../m3_4d_common/mod.rs"]
mod m3_4d_common;
#[path = "../m3_4e_common/mod.rs"]
mod m3_4e_common;
#[path = "../m3_8_common/mod.rs"]
mod m3_8_common;
#[path = "../m3_9_common/mod.rs"]
mod m3_9_common;
#[path = "../m6_1b_common/mod.rs"]
mod m6_1b_common;

mod m3_10b_header_search;
mod m3_4a_clipbase;
mod m3_4a_games;
mod m3_4a_list;
mod m3_4a_list_source;
mod m3_4a_migration;
mod m3_4a_open;
mod m3_4a_proptest;
mod m3_4a_quit;
mod m3_4a_slots;
mod m3_4c_columns;
mod m3_4c_copy;
mod m3_4c_filter_selection;
mod m3_4c_flag_d;
mod m3_4c_search;
mod m3_4c_shortcuts;
mod m3_4c_sort;
mod m3_4d_clipbase;
mod m3_4d_confirm;
mod m3_4d_job;
mod m3_4d_refusals;
mod m3_4d_si4;
mod m3_4e_grid;
mod m3_4e_jobs;
mod m3_4e_single;
mod m3_8_import_existing;
mod m3_8_import_fixes;
mod m3_8_import_new_base;
mod m3_9_export_fixes;
mod m3_9_export_job;
mod m3_9_export_scopes;
