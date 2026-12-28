//! The `m6` integration tests of the interface, in one Cargo
//! target: Cargo links one executable per file in `tests/`, and the
//! 197 executables of this crate did not fit on disk (`docs/roteiro.md`).
//!
//! Every file of `tests/m6/` is a module here, and the helpers they
//! share are loaded once, at the root, so each of them is compiled
//! once per target.

#[path = "../m2_4_common/mod.rs"]
mod common;
#[path = "../m5_2_gui_common/mod.rs"]
mod m5_2_gui_common;
#[path = "../m6_3c_common/mod.rs"]
mod m6_3c_common;
#[path = "../m6_4d_common/mod.rs"]
mod m6_4d_common;
#[path = "../render_common/mod.rs"]
mod render_common;

mod m6_1c_gui_i18n;
mod m6_1c_gui_search;
mod m6_2d_gui_i18n;
mod m6_2d_gui_pattern;
mod m6_3b_fixes2_gui;
mod m6_3c_extra_keys;
mod m6_3c_extra_scale;
mod m6_3c_fixes;
mod m6_3c_gui_i18n;
mod m6_3c_gui_windows;
mod m6_3e_player_photo;
mod m6_4_fixes;
mod m6_4d_charts;
mod m6_4d_crosstable;
mod m6_4d_extra_lifecycle;
mod m6_4d_extra_render;
mod m6_4d_fixes;
mod m6_4d_i18n;
mod m6_4d_panels;
mod m6_4d_stats_menu;
mod m6_4d_tracker;
mod m6_4e_extra;
mod m6_4e_virtualization;
