//! The `m5` integration tests of the interface, in one Cargo
//! target: Cargo links one executable per file in `tests/`, and the
//! 197 executables of this crate did not fit on disk (`docs/roteiro.md`).
//!
//! Every file of `tests/m5/` is a module here, and the helpers they
//! share are loaded once, at the root, so each of them is compiled
//! once per target.

#[path = "../m2_4_common/mod.rs"]
mod common;
#[path = "../m5_2_gui_common/mod.rs"]
mod m5_2_gui_common;
#[path = "../m5_4c_gui_common/mod.rs"]
mod m5_4c_gui_common;
#[path = "../m5_7b_gui_common/mod.rs"]
mod m5_7b_gui_common;
#[path = "../render_common/mod.rs"]
mod render_common;

mod m5_2_gui_click;
mod m5_2_gui_colors;
mod m5_2_gui_i18n;
mod m5_2_gui_narrow;
mod m5_2_gui_panel;
mod m5_2_gui_regress;
mod m5_2_gui_states;
mod m5_2_gui_table;
mod m5_2_gui_toolbar;
mod m5_2_menu_guard;
mod m5_2bc_gui_best;
mod m5_2bc_gui_train_lock;
mod m5_3b_gui_cache;
mod m5_3b_gui_contract_texts;
mod m5_4c_gui_context;
mod m5_4c_gui_dialogs;
mod m5_4c_gui_fixes;
mod m5_4c_gui_menu;
mod m5_4c_gui_table;
mod m5_6b_gui_fixes;
mod m5_6b_gui_pending;
mod m5_6c_gui_book_panel;
mod m5_6c_gui_fixes;
mod m5_6d_gui_export;
mod m5_6d_gui_fixes;
mod m5_7b_gui_browser;
mod m5_7b_gui_dialogs;
mod m5_7b_gui_i18n;
