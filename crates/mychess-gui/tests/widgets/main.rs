//! The `widgets` integration tests of the interface, in one Cargo
//! target: Cargo links one executable per file in `tests/`, and the
//! 197 executables of this crate did not fit on disk (`docs/roteiro.md`).
//!
//! Every file of `tests/widgets/` is a module here, and the helpers they
//! share are loaded once, at the root, so each of them is compiled
//! once per target.

#[path = "../m2_4_common/mod.rs"]
mod common;
#[path = "../m8_3_gui_common/mod.rs"]
mod m8_3_gui_common;
#[path = "../render_common/mod.rs"]
mod render_common;

mod board_simulator;
mod coords_under_pieces;
mod i18n_files;
mod icons_render;
mod notation_simulator;
mod piece_sets_render;
mod premove_board_events;
mod premove_switch_gui;
mod shell_simulator;
