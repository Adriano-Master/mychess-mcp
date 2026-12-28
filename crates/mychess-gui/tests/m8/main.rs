//! The `m8` integration tests of the interface, in one Cargo
//! target: Cargo links one executable per file in `tests/`, and the
//! 197 executables of this crate did not fit on disk (`docs/roteiro.md`).
//!
//! Every file of `tests/m8/` is a module here, and the helpers they
//! share are loaded once, at the root, so each of them is compiled
//! once per target.

#[path = "../m2_4_common/mod.rs"]
mod common;
#[path = "../m8_13_gui_common/mod.rs"]
mod m8_13_gui_common;
#[path = "../m8_3_gui_common/mod.rs"]
mod m8_3_gui_common;

mod m8_11b_gui;
mod m8_12_gui_commands;
mod m8_13_gui_create;
mod m8_13_gui_dialog;
mod m8_13_gui_panel;
mod m8_1_gui_play;
mod m8_1d_gui_fixes;
mod m8_1d_gui_play;
mod m8_2_gui_i18n;
mod m8_2_gui_panel;
mod m8_2c_gui_i18n;
mod m8_2c_gui_panel;
mod m8_2d_gui_tablebase;
mod m8_3_gui_dialogs;
mod m8_3_gui_i18n;
mod m8_3_gui_panel;
mod m8_3_online_entry;
mod m8_3d_gui;
mod m8_4_gui_fixes;
mod m8_4_gui_tactics;
mod m8_4d_gui_fixes;
mod m8_4d_gui_keys;
mod m8_5_gui_fixes;
mod m8_5_gui_trainer;
mod m8_6_gui_calvar;
mod m8_6_gui_fixes;
mod m8_6_gui_i18n;
mod m8_6d_gui;
mod m8_7_gui_dialog;
mod m8_8_gui_panel;
mod m8_9c_gui_fics;
