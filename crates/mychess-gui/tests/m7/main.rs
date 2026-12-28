//! The `m7` integration tests of the interface, in one Cargo
//! target: Cargo links one executable per file in `tests/`, and the
//! 197 executables of this crate did not fit on disk (`docs/roteiro.md`).
//!
//! Every file of `tests/m7/` is a module here, and the helpers they
//! share are loaded once, at the root, so each of them is compiled
//! once per target.

#[path = "../m2_4_common/mod.rs"]
mod common;
#[path = "../m5_2_gui_common/mod.rs"]
mod m5_2_gui_common;
#[path = "../m7_1c_common/mod.rs"]
mod m7_1c_common;
#[path = "../m7_2c_common/mod.rs"]
mod m7_2c_common;
#[path = "../m7_5c_common/mod.rs"]
mod m7_5c_common;

mod m7_1c_i18n;
mod m7_1c_review_fixes;
mod m7_1c_window;
mod m7_2c_files;
mod m7_2c_review;
mod m7_2c_window;
mod m7_3c_window;
mod m7_4c_export;
mod m7_4d_template_window;
mod m7_4d_viewer;
mod m7_5c_keys_menus_i18n;
mod m7_5c_panel;
mod m7_5c_review;
mod m7_6c_merge_dialog;
mod m7_6d_merge_entries;
