//! The `m7` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had 111 of
//! them (`docs/roteiro.md`).
//!
//! Every file of `tests/m7/` is a module here, and the helpers of
//! `tests/common/` they share are loaded once, at the root.

#[path = "../common/m7_1a1_support.rs"]
mod m7_1a1_support;
#[path = "../common/m7_1a2_support.rs"]
mod m7_1a2_support;
#[path = "../common/m7_2a_support.rs"]
mod m7_2a_support;
#[path = "../common/m7_3a_support.rs"]
mod m7_3a_support;
#[path = "../common/m7_4a_support.rs"]
mod m7_4a_support;

mod m7_1a1_check;
mod m7_1a1_diff_share;
mod m7_1a1_duplicates;
mod m7_1a1_flags;
mod m7_1a1_stats;
mod m7_1a2_crash;
mod m7_1a2_names;
mod m7_1a2_strip;
mod m7_1a2_tags;
mod m7_1a3_cleaner;
mod m7_1a3_prop;
mod m7_1a3_repair;
mod m7_1a3_sort;
mod m7_2a_prop;
mod m7_2a_render;
mod m7_2a_report;
mod m7_3a_prop;
mod m7_3a_render;
mod m7_3a_report;
mod m7_3a_select;
mod m7_4a_document;
mod m7_4a_epd;
mod m7_4a_list;
mod m7_4a_viewer;
mod m7_4a_viewer_props;
