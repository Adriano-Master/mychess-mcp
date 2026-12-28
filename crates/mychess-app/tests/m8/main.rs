//! The `m8` integration tests, in one Cargo target: Cargo links
//! one executable per file in `tests/`, and this crate had more of
//! them than the disk could hold (`docs/roteiro.md`).
//!
//! Every file of `tests/m8/` is a module here, and the helpers
//! they share are loaded once, at the root.

#[path = "../m3_4a_common/mod.rs"]
mod m3_4a_common;
#[path = "../m4_3_common/mod.rs"]
mod m4_3_common;
#[path = "../m8_13_common/mod.rs"]
mod m8_13_common;
#[path = "../m8_1_common/mod.rs"]
mod m8_1_common;
#[path = "../m8_1c_common/mod.rs"]
mod m8_1c_common;
#[path = "../m8_1d_common/mod.rs"]
mod m8_1d_common;
#[path = "../m8_2_common/mod.rs"]
mod m8_2_common;
#[path = "../m8_3_common/mod.rs"]
mod m8_3_common;
#[path = "../m8_7_common/mod.rs"]
mod m8_7_common;

mod m8_11_sound_prefs;
mod m8_11b_decode;
mod m8_11b_packs;
mod m8_12_modes_never;
mod m8_12_online_modes;
mod m8_12_resign_rematch;
mod m8_13_arena_create;
mod m8_13_arena_flow;
mod m8_13_arena_game;
mod m8_1_book_opening;
mod m8_1_clock;
mod m8_1_controller;
mod m8_1_glue;
mod m8_1_glue_races;
mod m8_1_prefs;
mod m8_1_record;
mod m8_1_rules;
mod m8_1_wire;
mod m8_1c_draw;
mod m8_1c_glue;
mod m8_1c_store_clock;
mod m8_1c_takeback;
mod m8_1d_coach;
mod m8_1d_coach_core;
mod m8_1d_fixes;
mod m8_1d_ponder;
mod m8_1d_prefs;
mod m8_2_config_prefs;
mod m8_2_game;
mod m8_2_glue;
mod m8_2_pool;
mod m8_2_record_openings;
mod m8_2_runner;
mod m8_2_schedule;
mod m8_2_standings;
mod m8_2_store_export;
mod m8_2c_glue;
mod m8_2c_parallel;
mod m8_2c_pool;
mod m8_2c_rating_time;
mod m8_2d_tablebase;
mod m8_3_actions;
mod m8_3_clock;
mod m8_3_import;
mod m8_3_lock;
mod m8_3_moves;
mod m8_3_premove;
mod m8_3_reconnect;
mod m8_3_secrets;
mod m8_3_session;
mod m8_3d_phase_d;
mod m8_4_fixes_online;
mod m8_4_fixes_session;
mod m8_4_fixes_slots;
mod m8_4_scan_fixes;
mod m8_4_scan_si4;
mod m8_4_tactics;
mod m8_4d_app;
mod m8_4d_fixes;
mod m8_5_app;
mod m8_5_core;
mod m8_5_fixes;
mod m8_5_review;
mod m8_6_app;
mod m8_6_core;
mod m8_6_engine;
mod m8_6_fixes;
mod m8_6_store;
mod m8_6d_app;
mod m8_7_data_safety;
mod m8_7_fake_engine;
mod m8_7_glue;
mod m8_7_save;
mod m8_8_app;
mod m8_8_prefs;
mod m8_9b_fics_fixes;
mod m8_9b_fics_flow;
