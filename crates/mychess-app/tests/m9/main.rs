//! The `m9` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had more of
//! them than the disk could hold (`docs/roteiro.md`).
//!
//! Every file of `tests/m9/` is a module here, and the helpers
//! they share are loaded once, at the root.

mod m9_1_accent_prefs;
mod m9_5_manual_content;
mod m9_5_manual_state;
mod m9_8cd_layout_slots_file;
