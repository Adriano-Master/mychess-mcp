//! The `[live]` preferences of the live MCP mode (spec M10-2 slice b,
//! section 4.1, D5108 and D5160).
//!
//! The one rule that matters most here is the default: a MyChess that nobody
//! configured opens no port at all.

use mychess_app::live::{LivePrefs, MAX_ALLOWED_ORIGINS};

#[test]
fn a_fresh_install_keeps_the_live_mode_off() {
    let loaded = mychess_app::load_preferences("");
    assert_eq!(loaded.issues, [], "{:?}", loaded.issues);
    let live = &loaded.prefs.live;
    assert!(!live.enabled, "no port without an explicit act (D5108)");
    assert_eq!(live.port, 0);
    assert_eq!(live.allowed_origins, [] as [String; 0]);
    assert_eq!(*live, LivePrefs::default());
}

#[test]
fn the_table_is_read_tolerantly() {
    let loaded = mychess_app::load_preferences(
        "[live]\nenabled = true\nport = 70000\nallowed_origins = [\"  http://studio.example \", 7]\n",
    );
    let live = &loaded.prefs.live;
    assert!(live.enabled);
    assert_eq!(live.port, u16::MAX, "a port over the range is clamped");
    assert_eq!(live.allowed_origins, vec!["http://studio.example"]);
    assert!(
        !loaded.issues.is_empty(),
        "the clamped port and the origin that is not text are remarked on"
    );
}

#[test]
fn a_value_of_the_wrong_kind_costs_only_itself() {
    let loaded = mychess_app::load_preferences(
        "[live]\nenabled = \"yes\"\nport = \"51234\"\nallowed_origins = \"http://a.example\"\n",
    );
    let live = &loaded.prefs.live;
    assert_eq!(*live, LivePrefs::default(), "every field fell back");
    assert_eq!(loaded.issues.len(), 3, "{:?}", loaded.issues);
}

#[test]
fn the_preferences_round_trip() {
    let mut prefs = mychess_app::load_preferences("").prefs;
    prefs.live = LivePrefs {
        enabled: true,
        port: 51_234,
        allowed_origins: vec!["http://studio.example".to_owned()],
    };
    let text = mychess_app::render_preferences(&prefs);
    assert!(text.contains("[live]"), "{text}");
    assert!(text.contains("port = 51234"), "{text}");
    let again = mychess_app::load_preferences(&text);
    assert_eq!(again.prefs.live, prefs.live);
    assert_eq!(again.issues, [], "{:?}", again.issues);
}

#[test]
fn no_token_is_ever_written_to_the_preferences() {
    let mut prefs = mychess_app::load_preferences("").prefs;
    prefs.live.enabled = true;
    let text = mychess_app::render_preferences(&prefs);
    // Only the `[live]` table: `[online]` has a `token_store` of its own,
    // which says where the Lichess token is kept, not what it is.
    let live = text
        .split("[live]")
        .nth(1)
        .expect("the table is written")
        .split("\n[")
        .next()
        .expect("the table ends");
    assert!(
        !live.contains("token"),
        "the token of a session belongs in memory only (D5109): {live}"
    );
}

#[test]
fn the_list_of_origins_has_a_ceiling() {
    let origins: Vec<String> = (0..MAX_ALLOWED_ORIGINS + 3)
        .map(|n| format!("\"http://{n}.example\""))
        .collect();
    let text = format!("[live]\nallowed_origins = [{}]\n", origins.join(", "));
    let loaded = mychess_app::load_preferences(&text);
    assert_eq!(loaded.prefs.live.allowed_origins.len(), MAX_ALLOWED_ORIGINS);
}
