//! The `m10` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had more of
//! them than the disk could hold (`docs/roteiro.md`).
//!
//! Every file of `tests/m10/` is a module here, and the helpers
//! they share are loaded once, at the root.

#[path = "../m8_3_common/mod.rs"]
mod m8_3_common;

mod m10_1b_assistant_study;
mod m10_1b_chapter_tools;
mod m10_1b_export;
mod m10_1b_study_tools;
mod m10_1c_assistant_endgame;
mod m10_1c_endgame_opening;
mod m10_1c_engine_insert;
mod m10_1c_node_ref;
mod m10_1d_assistant_db;
mod m10_1d_db_tools;
mod m10_1e_game_review;
mod m10_2b_live_prefs;
mod m10_2c_window_tools;
mod m10_2d_live_dialog;
mod m10_2e_live_session;
mod m10_3a_llm_tools;
mod m10_3c_assistant;
mod m10_3c_assistant_contract;
mod m10_3e_assistant_engine;
mod m10_3e_assistant_engine_contract;
mod m10_3e_engine_contract;
mod m10_3e_engine_tools;
mod m10_3f_game_tools;
mod m10_3f_game_tools_contract;
mod m10_3g_gaps;
mod m10_3g_ollama;
