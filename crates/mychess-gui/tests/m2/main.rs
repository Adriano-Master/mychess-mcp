//! The `m2` integration tests of the interface, in one Cargo
//! target: Cargo links one executable per file in `tests/`, and the
//! 197 executables of this crate did not fit on disk (`docs/roteiro.md`).
//!
//! Every file of `tests/m2/` is a module here, and the helpers they
//! share are loaded once, at the root, so each of them is compiled
//! once per target.

#[path = "../m2_4_common/mod.rs"]
mod common;
#[path = "../m2_6_gui_common/mod.rs"]
mod m2_6_gui_common;
#[path = "../render_common/mod.rs"]
mod render_common;

mod m2_3_board_widget;
mod m2_3_geometry;
mod m2_3_i18n_keymap;
mod m2_3_interaction;
mod m2_3_marks;
mod m2_3_material_animation;
mod m2_3_shell_board;
mod m2_4_comment_editor;
mod m2_4_forms;
mod m2_4_game_info;
mod m2_4_i18n;
mod m2_4_nav_status_keys;
mod m2_4_notation_panel;
mod m2_4_prompts;
mod m2_5_notation_table;
mod m2_5_player_strip;
mod m2_6_gui_close;
mod m2_6_gui_drag;
mod m2_6_gui_fuzz;
mod m2_6_gui_hidden;
mod m2_6_gui_keys;
mod m2_6_gui_panes;
mod m2_6_gui_persist;
mod m2_6_gui_tab_menu;
mod m2_6_gui_tabs;
