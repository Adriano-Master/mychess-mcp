//! The `m3` integration tests of the interface, in one Cargo
//! target: Cargo links one executable per file in `tests/`, and the
//! 197 executables of this crate did not fit on disk (`docs/roteiro.md`).
//!
//! Every file of `tests/m3/` is a module here, and the helpers they
//! share are loaded once, at the root, so each of them is compiled
//! once per target.

#[path = "../m2_4_common/mod.rs"]
mod common;
#[path = "../m3_4b_common/mod.rs"]
mod m3_4b_common;
#[path = "../m3_4c_common/mod.rs"]
mod m3_4c_common;
#[path = "../m3_4d_common/mod.rs"]
mod m3_4d_common;
#[path = "../m3_4e_common/mod.rs"]
mod m3_4e_common;
#[path = "../m3_6_common/mod.rs"]
mod m3_6_common;
#[path = "../m5_2_gui_common/mod.rs"]
mod m5_2_gui_common;
#[path = "../m6_3c_common/mod.rs"]
mod m6_3c_common;
#[path = "../render_common/mod.rs"]
mod render_common;

mod m3_10c_gui_header_search;
mod m3_4b_game_list;
mod m3_4b_keys_layout;
mod m3_4b_list_contract;
mod m3_4b_review_layout;
mod m3_4b_status_menus_i18n;
mod m3_4c_columns_i18n;
mod m3_4c_keys;
mod m3_4c_selection;
mod m3_4c_toolbar;
mod m3_4d_i18n;
mod m3_4d_tab_drag;
mod m3_4d_tab_menu;
mod m3_4e_i18n;
mod m3_4e_keys;
mod m3_4e_render;
mod m3_6_editor;
mod m3_6_i18n;
mod m3_6_keys;
mod m3_6_menu;
mod m3_8_gui_import;
mod m3_9_gui_export;
mod m3_9_gui_fixes;
