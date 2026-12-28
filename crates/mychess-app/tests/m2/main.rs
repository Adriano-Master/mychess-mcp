//! The `m2` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had more of
//! them than the disk could hold (`docs/roteiro.md`).
//!
//! Every file of `tests/m2/` is a module here, and the helpers
//! they share are loaded once, at the root.

#[path = "../m2_1_common/mod.rs"]
mod m2_1_common;
#[path = "../m2_2_common/mod.rs"]
mod m2_2_common;
#[path = "../m2_4_common/mod.rs"]
mod m2_4_common;
#[path = "../m2_6_layout_common/mod.rs"]
mod m2_6_layout_common;

mod m2_1_annotate;
mod m2_1_chooser_autoplay;
mod m2_1_edit;
mod m2_1_entry;
mod m2_1_history;
mod m2_1_navigation;
mod m2_1_play;
mod m2_1_proptest;
mod m2_1_review_fixes;
mod m2_2_chooser;
mod m2_2_clipboard_import;
mod m2_2_files;
mod m2_2_flow;
mod m2_2_game_info;
mod m2_2_prefs;
mod m2_2_review;
mod m2_2_setup;
mod m2_2_shortcuts;
mod m2_4_cache;
mod m2_4_nag_field;
mod m2_4_nag_shortcuts;
mod m2_4_nav_state;
mod m2_4_notation;
mod m2_4_notation_oracle;
mod m2_4_prefs;
mod m2_4_strip;
mod m2_6_layout_format;
mod m2_6_layout_invariants;
mod m2_6_layout_migration;
mod m2_6_layout_ops;
mod m2_6_layout_prefs;
