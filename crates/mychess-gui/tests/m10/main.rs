//! The `m10` integration tests of the interface, in one Cargo
//! target: Cargo links one executable per file in `tests/`, and the
//! 197 executables of this crate did not fit on disk (`docs/roteiro.md`).
//!
//! Every file of `tests/m10/` is a module here, and the helpers they
//! share are loaded once, at the root, so each of them is compiled
//! once per target.

mod m10_3d_gui_assistant;
mod m10_3d_gui_assistant_contract;
