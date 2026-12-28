//! The `m9` integration tests of the interface, in one Cargo
//! target: Cargo links one executable per file in `tests/`, and the
//! 197 executables of this crate did not fit on disk (`docs/roteiro.md`).
//!
//! Every file of `tests/m9/` is a module here, and the helpers they
//! share are loaded once, at the root, so each of them is compiled
//! once per target.

#[path = "../m2_4_common/mod.rs"]
mod common;
#[path = "../m2_6_gui_common/mod.rs"]
mod m2_6_gui_common;
#[path = "../m5_2_gui_common/mod.rs"]
mod m5_2_gui_common;
#[path = "../m6_3c_common/mod.rs"]
mod m6_3c_common;
#[path = "../m9_5_common/mod.rs"]
mod m9_5_common;
#[path = "../render_common/mod.rs"]
mod render_common;

mod m9_1_accent;
mod m9_2a_menus;
mod m9_2c_ribbon;
mod m9_3_appearance;
mod m9_4_start_gui;
mod m9_5_render_keys;
mod m9_5_window;
mod m9_7_menu_organization;
mod m9_8b_layouts;
mod m9_8c_rename_clear_maximized;
mod m9_8d_tab_move_menu;
mod m9_9d_photos;
