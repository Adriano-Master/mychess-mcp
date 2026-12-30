//! The "MCP live server" window (spec M10-2 section 4.1, D5181).
//!
//! The switch turns the mode on and off, and the rest of the window is what
//! the user needs to point a client at it: the endpoint, the token (hidden,
//! copied with a button), a configuration snippet, the tools the window
//! exposes and the log of what the model did in this session.
//!
//! The token is never drawn: the view has no way to reach it, and the copy
//! buttons send a message with no payload, which the shell answers by reading
//! the server it holds (D5180).

use fluent_bundle::FluentArgs;
use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Element, Length, Padding};
use mychess_app::live::{LiveLogEntry, LiveMessage, LiveStatus};
use mychess_app::llm_tools::{CATALOG, Group};
use mychess_app::{AppState, Message as AppMessage};

use crate::i18n::I18n;
use crate::shell::{Message, UiMessage};
use crate::theme;
use crate::widgets::modal::{Card, modal};
use crate::windows::annotate_dialog::check;

/// Id of the box.
pub const LIVE_BOX_ID: &str = "live-box";

/// What the token field shows: the secret itself is never drawn (D5183).
const TOKEN_MASK: &str = "••••••••••••••••";

/// The application message "Close".
pub fn cancel_message() -> AppMessage {
    AppMessage::Live(LiveMessage::SetDialogOpen(false))
}

/// The configuration a client needs, with `token` where the secret goes. The
/// window shows it with a placeholder and copies it with the real token
/// (D5183).
#[must_use]
pub fn config_snippet(url: &str, token: &str) -> String {
    format!(
        "{{\n  \"mcpServers\": {{\n    \"mychess\": {{\n      \"type\": \"http\",\n      \"url\": \"{url}\",\n      \"headers\": {{\n        \"Authorization\": \"Bearer {token}\"\n      }}\n    }}\n  }}\n}}\n"
    )
}

/// The line of the log as the window shows it: the time, the tool, what it
/// acted on and the refusal, if any. Every piece is already clipped by the
/// controller.
fn log_line(entry: &LiveLogEntry, i18n: &I18n) -> String {
    let when = entry.at.get(11..19).unwrap_or(entry.at.as_str());
    let mut line = format!("{when}  {}", entry.tool);
    if !entry.target.is_empty() {
        line.push_str("  ");
        line.push_str(&entry.target);
    }
    if let Some(code) = entry.refused {
        let mut args = FluentArgs::new();
        args.set("code", code);
        line.push_str("  ");
        line.push_str(&i18n.tr_args("live-log-refused", &args));
    }
    line
}

/// The status line, which also carries the reason of a failed attempt.
fn status_line(status: &LiveStatus, i18n: &I18n) -> String {
    match status {
        LiveStatus::Off => i18n.tr("live-status-off"),
        LiveStatus::Starting => i18n.tr("live-status-starting"),
        LiveStatus::On { port, .. } => {
            let mut args = FluentArgs::new();
            args.set("port", i64::from(*port));
            i18n.tr_args("live-status-on", &args)
        }
        LiveStatus::Stopping => i18n.tr("live-status-stopping"),
        LiveStatus::Failed(reason) => {
            let mut args = FluentArgs::new();
            args.set("reason", reason.clone());
            i18n.tr_args("live-status-failed", &args)
        }
    }
}

/// How many tools each group exposes, as one line of text.
fn tools_line(i18n: &I18n) -> String {
    let mut args = FluentArgs::new();
    args.set("count", i64::try_from(CATALOG.len()).unwrap_or(i64::MAX));
    args.set(
        "groups",
        Group::ALL
            .iter()
            .map(|group| {
                let tools = CATALOG.iter().filter(|t| t.group == *group).count();
                format!("{} ({tools})", group.as_str())
            })
            .collect::<Vec<_>>()
            .join(", "),
    );
    i18n.tr_args("live-tools", &args)
}

/// A read-only field with a button that copies it.
fn copyable<'a>(
    value: String,
    label: String,
    copy: UiMessage,
    enabled: bool,
) -> Element<'a, Message> {
    row![
        container(text(value).size(12))
            .padding(Padding {
                top: 4.0,
                bottom: 4.0,
                left: 8.0,
                right: 8.0,
            })
            .width(Length::Fill)
            .style(theme::pane_body),
        button(text(label).size(13))
            .on_press_maybe(enabled.then_some(Message::Ui(copy)))
            .style(button::secondary),
    ]
    .spacing(6)
    .into()
}

/// The window.
#[must_use]
pub fn view<'a>(app: &AppState, i18n: &I18n) -> Element<'a, Message> {
    let status = app.live.status();
    let on = status.is_on();
    let switch = check(
        i18n.tr("live-enabled"),
        on || matches!(status, LiveStatus::Starting),
        !status.is_busy(),
        |want| {
            Message::App(AppMessage::Live(if want {
                LiveMessage::Enable
            } else {
                LiveMessage::Disable
            }))
        },
    );
    let url = status.url().unwrap_or_default().to_owned();
    let mut body = column![
        switch,
        text(status_line(status, i18n)).size(12),
        text(i18n.tr("live-warning")).size(12),
        text(i18n.tr("live-url")).size(13),
        copyable(
            if url.is_empty() {
                i18n.tr("live-url-none")
            } else {
                url
            },
            i18n.tr("live-copy"),
            UiMessage::LiveCopyUrl,
            on,
        ),
        text(i18n.tr("live-token")).size(13),
        copyable(
            TOKEN_MASK.to_owned(),
            i18n.tr("live-copy"),
            UiMessage::LiveCopyToken,
            on,
        ),
        text(i18n.tr("live-config")).size(13),
        copyable(
            config_snippet(
                status.url().unwrap_or("http://127.0.0.1:PORT/mcp"),
                &i18n.tr("live-token-placeholder"),
            ),
            i18n.tr("live-copy"),
            UiMessage::LiveCopyConfig,
            on,
        ),
        text(tools_line(i18n)).size(12),
    ]
    .spacing(8);

    let mut args = FluentArgs::new();
    args.set(
        "changes",
        i64::try_from(app.live.changes()).unwrap_or(i64::MAX),
    );
    body = body.push(text(i18n.tr_args("live-log", &args)).size(13));
    if app.live.log().len() == 0 {
        body = body.push(text(i18n.tr("live-log-empty")).size(12));
    } else {
        let mut lines = column![].spacing(2);
        for entry in app.live.log() {
            lines = lines.push(text(log_line(entry, i18n)).size(11));
        }
        body = body.push(
            container(scrollable(lines).height(Length::Fixed(140.0)))
                .padding(6)
                .style(theme::pane_body),
        );
    }

    modal(Card {
        id: LIVE_BOX_ID,
        title: i18n.tr("live-title"),
        body: scrollable(body.padding(Padding {
            right: 12.0,
            ..Padding::ZERO
        }))
        .into(),
        buttons: vec![
            button(text(i18n.tr("live-close")))
                .on_press(Message::App(cancel_message()))
                .into(),
        ],
        width: 520.0,
    })
}

#[cfg(test)]
mod tests {
    use iced::{Settings, Size};
    use iced_test::Simulator;
    use mychess_app::update;

    use super::*;
    use crate::i18n::Language;

    fn sim(app: &AppState) -> Simulator<'static, Message> {
        Simulator::with_size(
            Settings::default(),
            Size::new(760.0, 700.0),
            view(app, &I18n::new(Language::EnUs)),
        )
    }

    /// The messages as `Debug` text: the shell `Message` is not `PartialEq`.
    fn sent(sim: Simulator<'static, Message>) -> Vec<String> {
        sim.into_messages().map(|m| format!("{m:?}")).collect()
    }

    fn shown(message: &Message) -> String {
        format!("{message:?}")
    }

    /// An application whose live mode is serving.
    fn serving() -> AppState {
        let mut app = AppState::default();
        drop(update(
            &mut app,
            AppMessage::Live(LiveMessage::Started {
                url: "http://127.0.0.1:51234/mcp".to_owned(),
                port: 51234,
            }),
        ));
        app
    }

    #[test]
    fn the_switch_turns_the_mode_on_and_off() {
        let app = AppState::default();
        let mut s = sim(&app);
        s.click("Serve this window to an AI assistant")
            .expect("switch");
        assert_eq!(
            sent(s),
            [shown(&Message::App(AppMessage::Live(LiveMessage::Enable)))]
        );
        let app = serving();
        let mut s = sim(&app);
        s.click("Serve this window to an AI assistant")
            .expect("switch");
        assert_eq!(
            sent(s),
            [shown(&Message::App(AppMessage::Live(LiveMessage::Disable)))]
        );
    }

    #[test]
    fn the_window_shows_the_port_and_the_endpoint_while_it_serves() {
        let app = serving();
        let mut s = sim(&app);
        assert!(s.find("Serving on port 51234.").is_ok());
        assert!(s.find("http://127.0.0.1:51234/mcp").is_ok());
    }

    #[test]
    fn nothing_can_be_copied_while_the_mode_is_off() {
        let app = AppState::default();
        let mut s = sim(&app);
        assert!(s.find("Turn the mode on to get an address.").is_ok());
        s.click("Copy")
            .expect("the button is drawn, just not pressable");
        assert_eq!(sent(s), Vec::<String>::new());
    }

    #[test]
    fn the_copy_buttons_ask_the_shell_for_the_secret() {
        let app = serving();
        let mut s = sim(&app);
        s.click("Copy").expect("the first copy button");
        assert_eq!(sent(s), [shown(&Message::Ui(UiMessage::LiveCopyUrl))]);
    }

    #[test]
    fn the_close_button_only_closes_the_window() {
        let app = serving();
        let mut s = sim(&app);
        s.click("Close").expect("close");
        assert_eq!(sent(s), [shown(&Message::App(cancel_message()))]);
    }

    #[test]
    fn the_configuration_shows_a_placeholder_where_the_token_goes() {
        let snippet = config_snippet("http://127.0.0.1:1/mcp", "PASTE-THE-TOKEN-HERE");
        assert!(
            snippet.contains("\"url\": \"http://127.0.0.1:1/mcp\""),
            "{snippet}"
        );
        assert!(snippet.contains("Bearer PASTE-THE-TOKEN-HERE"), "{snippet}");
        let parsed: serde_json::Value = serde_json::from_str(&snippet).expect("valid JSON");
        assert_eq!(parsed["mcpServers"]["mychess"]["type"], "http");
    }

    #[test]
    fn the_session_log_starts_empty_and_shows_what_was_done() {
        let app = serving();
        let mut s = sim(&app);
        assert!(s.find("Nothing yet.").is_ok());
    }

    #[test]
    fn the_status_of_a_failed_start_carries_its_reason() {
        let mut app = AppState::default();
        drop(update(
            &mut app,
            AppMessage::Live(LiveMessage::StartFailed("port 1 is taken".to_owned())),
        ));
        let mut s = sim(&app);
        assert!(s.find("It could not start: port 1 is taken").is_ok());
    }
}
