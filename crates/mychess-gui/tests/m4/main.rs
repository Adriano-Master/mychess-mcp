//! The `m4` integration tests of the interface, in one Cargo
//! target: Cargo links one executable per file in `tests/`, and the
//! 197 executables of this crate did not fit on disk (`docs/roteiro.md`).
//!
//! Every file of `tests/m4/` is a module here, and the helpers they
//! share are loaded once, at the root, so each of them is compiled
//! once per target.

#[path = "../m2_4_common/mod.rs"]
mod common;
#[path = "../m3_4b_common/mod.rs"]
mod m3_4b_common;
#[path = "../m3_6_common/mod.rs"]
mod m3_6_common;
#[path = "../m4_3_gui_common/mod.rs"]
mod m4_3_gui_common;
#[path = "../m4_4_gui_common/mod.rs"]
mod m4_4_gui_common;
#[path = "../m4_68_gui_common/mod.rs"]
mod m4_68_gui_common;
#[path = "../m4_7_gui_common/mod.rs"]
mod m4_7_gui_common;
#[path = "../render_common/mod.rs"]
mod render_common;

mod m4_10_gui_close_a;
mod m4_10_gui_fixes;
mod m4_10_gui_report;
mod m4_11_gui_review;
mod m4_3_gui_dialog;
mod m4_3_gui_editor;
mod m4_3_gui_events_edge;
mod m4_3_gui_i18n;
mod m4_3_gui_keys_menu;
mod m4_3_gui_options;
mod m4_468_gui_layers;
mod m4_4_gui_buttons;
mod m4_4_gui_edge;
mod m4_4_gui_i18n;
mod m4_4_gui_keys;
mod m4_4_gui_lines;
mod m4_4_gui_log;
mod m4_4_gui_panel;
mod m4_5_gui_arrows;
mod m4_5_gui_bars;
mod m4_5_gui_i18n;
mod m4_5_gui_layout;
mod m4_5_gui_shell;
mod m4_6_gui_dialog;
mod m4_6_gui_i18n;
mod m4_6_gui_run;
mod m4_7_gui_i18n;
mod m4_7_gui_panel;
mod m4_8_gui_buttons;
