//! The `m7` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had more of
//! them than the disk could hold (`docs/roteiro.md`).
//!
//! Every file of `tests/m7/` is a module here, and the helpers
//! they share are loaded once, at the root.

#[path = "../m3_8_common/mod.rs"]
mod m3_8_common;
#[path = "../m3_9_common/mod.rs"]
mod m3_9_common;
#[path = "../m7_1b_common/mod.rs"]
mod m7_1b_common;
#[path = "../m7_2b_common/mod.rs"]
mod m7_2b_common;
#[path = "../m7_3b_common/mod.rs"]
mod m7_3b_common;
#[path = "../m7_4b_common/mod.rs"]
mod m7_4b_common;
#[path = "../m7_5b_common/mod.rs"]
mod m7_5b_common;
#[path = "../m7_6b_common/mod.rs"]
mod m7_6b_common;

mod m7_1b_flags;
mod m7_1b_sort;
mod m7_1b_twins;
mod m7_1c_review_fixes;
mod m7_2b_files;
mod m7_2b_perf;
mod m7_2b_report;
mod m7_3b_files;
mod m7_3b_perf;
mod m7_3b_report;
mod m7_4b_board_image;
mod m7_4b_flow;
mod m7_4b_formats;
mod m7_4b_i18n;
mod m7_4b_image_flow;
mod m7_4b_perf;
mod m7_4b_prefs;
mod m7_4d_template_window;
mod m7_5b_files;
mod m7_5b_perf;
mod m7_5b_record;
mod m7_6b_batch;
mod m7_6b_single;
mod m7_6c_fixes;
