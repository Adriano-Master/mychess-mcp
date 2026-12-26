//! `game_new` and `game_save_clipbase` of the assistant (spec M10-3 section
//! 12, D5021, D5022).
//!
//! Both finish inside `update`: replacing the game and appending to the
//! Clipbase (a database in memory) do no I/O, so they need no effect. The
//! result of the tool is known as soon as the call returns. The arguments and
//! the write rules are checked by `assistant::game_tools`; here the
//! application state is changed through the same paths as the menu "New" and
//! the FICS import.

use mychess_db::GameSource;
use mychess_llm::ToolCall;
use serde_json::json;

use super::AppState;
use super::bases_flow::ClipbaseCopyError;
use super::replace::game_from_position;
use crate::assistant::game_tools::{self, Host};
use crate::assistant::{ToolReport, error_report, report_of};
use crate::bases::{BaseError, SlotId};
use crate::flow::Replacement;
use crate::llm_tools::{ErrorCode, ToolError, ToolOutput, clip_summary};

impl AppState {
    fn assistant_host(&mut self) -> Host<'_> {
        let blocked = self.assistant_edit_block();
        let allow_edits = self.prefs.assistant.allow_game_edits;
        Host {
            session: &mut self.session,
            allow_edits,
            blocked,
        }
    }

    /// `game_new`: a new game in the editor, never over unsaved work.
    pub(super) fn assistant_game_new(&mut self, call: &ToolCall) -> ToolReport {
        match self.assistant_new(call) {
            Ok(output) => report_of(Ok(output)),
            Err(error) => error_report(&error),
        }
    }

    fn assistant_new(&mut self, call: &ToolCall) -> Result<ToolOutput, ToolError> {
        let position = {
            let host = self.assistant_host();
            game_tools::prepare_new(&call.arguments, &host)?
        };
        if self.flow.save.is_some() {
            return Err(ToolError::new(
                ErrorCode::NotAvailable,
                "the game cannot be replaced now: a save is in progress",
            ));
        }
        let fen = position.fen();
        let standard =
            game_from_position(position.clone()).same_content(&mychess_core::Game::new());
        self.apply_replacement(Replacement::FromPosition(position));
        Ok(ToolOutput {
            summary: clip_summary(if standard {
                "New game started from the standard position.".to_owned()
            } else {
                "New game started from the given position.".to_owned()
            }),
            structured: json!({ "fen": fen, "standard": standard }),
        })
    }

    /// `game_save_clipbase`: the open game goes to the end of the Clipbase.
    pub(super) fn assistant_game_save_clipbase(&mut self, call: &ToolCall) -> ToolReport {
        match self.assistant_save_clipbase(call) {
            Ok(output) => report_of(Ok(output)),
            Err(error) => error_report(&error),
        }
    }

    fn assistant_save_clipbase(&mut self, call: &ToolCall) -> Result<ToolOutput, ToolError> {
        {
            let host = self.assistant_host();
            game_tools::prepare_save(&call.arguments, &host)?;
        }
        // Clipbase current: the Save of the app (D5041); another base: the
        // menu "copy to the Clipbase" (D5040).
        let result = if self.bases.current().is_clipbase() {
            self.save_open_game_in_clipbase()
        } else {
            self.copy_game_to_clipbase()
        };
        let number = result.map_err(|error| match error {
            ClipbaseCopyError::Busy => ToolError::new(
                ErrorCode::NotAvailable,
                "the Clipbase is busy with a search or copy",
            )
            .with_hint("the Clipbase is busy with a search or copy; try again shortly"),
            ClipbaseCopyError::AlreadyInClipbase => ToolError::new(
                ErrorCode::NotAvailable,
                "the open game is already in the Clipbase",
            )
            .with_hint(
                "the open game is already in the Clipbase; ask the user to save it with the usual Save",
            ),
            ClipbaseCopyError::Failed(BaseError::ClipbaseLimit { limit }) => ToolError::new(
                ErrorCode::LimitExceeded,
                format!("the Clipbase is full ({limit} games)"),
            ),
            ClipbaseCopyError::Failed(_) => ToolError::new(
                ErrorCode::NotAvailable,
                "the game cannot be stored in the Clipbase",
            ),
        })?;
        let total = self
            .bases
            .slot(SlotId::CLIPBASE)
            .map_or(number, |slot| GameSource::len(&*slot.source.read()));
        Ok(ToolOutput {
            summary: clip_summary(format!(
                "Game saved in the Clipbase as game {number} (the Clipbase is temporary)."
            )),
            structured: json!({ "game_number": number, "clipbase_games": total }),
        })
    }
}

#[cfg(test)]
mod tests {
    use mychess_core::Square;

    use super::*;
    use crate::bases::ListJobKind;
    use crate::error::RequestId;
    use crate::flow::AppNotice;
    use crate::session::{GameMessage, PlayOptions};
    use crate::state::{PendingListJob, PendingSave, SaveCheck};

    fn call(name: &str) -> ToolCall {
        ToolCall::new("c0", name, json!({}))
    }

    fn play_e4(state: &mut AppState) {
        let from: Square = "e2".parse().expect("square");
        let to: Square = "e4".parse().expect("square");
        drop(state.session.update(GameMessage::PlaySquares {
            from,
            to,
            promotion: None,
            options: PlayOptions::default(),
        }));
        assert!(state.session.is_dirty());
    }

    /// Opens a PGN file base so the editor no longer belongs to the Clipbase.
    async fn in_file_base(dir: &tempfile::TempDir) -> AppState {
        let mut state = AppState::default();
        let path = dir.path().join("work.pgn");
        std::fs::write(&path, "[Event \"?\"]\n\n*\n").expect("pgn");
        let mut queue: std::collections::VecDeque<crate::Effect> =
            crate::update(&mut state, crate::bases::BasesMessage::Open(path).into()).into();
        while let Some(effect) = queue.pop_front() {
            let answer = crate::perform(effect).await;
            queue.extend(crate::update(&mut state, answer));
        }
        assert!(!state.bases.current().is_clipbase());
        state
    }

    fn clipbase_len(state: &AppState) -> u32 {
        let slot = state.bases.slot(SlotId::CLIPBASE).expect("clipbase");
        GameSource::len(&*slot.source.read())
    }

    fn job_on_clipbase(state: &AppState, kind: ListJobKind) -> PendingListJob {
        let source = state
            .bases
            .slot(SlotId::CLIPBASE)
            .expect("clipbase")
            .source
            .clone();
        PendingListJob {
            request: RequestId(99),
            slot: SlotId::CLIPBASE,
            source,
            kind,
            target: None,
            target_path: None,
            closing: false,
            control: crate::bases::OpenControl::new(),
        }
    }

    #[tokio::test]
    async fn save_clipbase_is_refused_while_a_job_holds_the_clipbase() {
        let dir = tempfile::tempdir().expect("dir");
        for kind in [ListJobKind::Find, ListJobKind::Copy] {
            let mut state = Box::pin(in_file_base(&dir)).await;
            play_e4(&mut state);
            state.flow.list_job = Some(job_on_clipbase(&state, kind));
            let error = state
                .assistant_save_clipbase(&call("game_save_clipbase"))
                .expect_err("busy");
            assert_eq!(error.code(), ErrorCode::NotAvailable);
            assert!(error.hint().is_some_and(|h| h.contains("busy")));
            assert_eq!(clipbase_len(&state), 0, "nothing was written");
            assert!(state.notice.is_none(), "the tool sets no notice");
            // The menu path keeps telling the user.
            state.flow.list_job = Some(job_on_clipbase(&state, kind));
            drop(crate::update(
                &mut state,
                crate::bases::BasesMessage::ClipbaseCopy.into(),
            ));
            assert_eq!(
                state.notice,
                Some(AppNotice::Bases(crate::bases::BasesNotice::ListBusy))
            );
            // Once the job ends the tool works again.
            state.flow.list_job = None;
            assert!(
                state
                    .assistant_save_clipbase(&call("game_save_clipbase"))
                    .is_ok()
            );
            assert_eq!(clipbase_len(&state), 1);
        }
    }

    #[tokio::test]
    async fn save_clipbase_refuses_a_game_that_already_belongs_to_the_clipbase() {
        let dir = tempfile::tempdir().expect("dir");
        let mut state = Box::pin(in_file_base(&dir)).await;
        play_e4(&mut state);
        state
            .assistant_save_clipbase(&call("game_save_clipbase"))
            .expect("first save");
        state.session.mark_saved();
        state.select_slot(SlotId::CLIPBASE);
        assert!(state.bases.current().is_clipbase());
        let error = state
            .assistant_save_clipbase(&call("game_save_clipbase"))
            .expect_err("already in the Clipbase");
        assert_eq!(error.code(), ErrorCode::NotAvailable);
        assert!(error.hint().is_some_and(|h| h.contains("usual Save")));
        assert_eq!(clipbase_len(&state), 1, "no duplicate");
    }

    #[tokio::test]
    async fn game_new_refuses_a_changed_game_of_a_base() {
        let dir = tempfile::tempdir().expect("dir");
        let mut state = Box::pin(in_file_base(&dir)).await;
        play_e4(&mut state);
        state
            .assistant_save_clipbase(&call("game_save_clipbase"))
            .expect("save");
        // The open game is game 1 of a base and is altered afterwards.
        let from: Square = "e7".parse().expect("square");
        let to: Square = "e5".parse().expect("square");
        drop(state.session.update(GameMessage::PlaySquares {
            from,
            to,
            promotion: None,
            options: PlayOptions::default(),
        }));
        let before = state.session.game().clone();
        let error = state
            .assistant_new(&call("game_new"))
            .expect_err("unsaved changes");
        assert_eq!(error.code(), ErrorCode::NotAvailable);
        assert!(state.session.game().same_content(&before));
    }

    #[test]
    fn game_new_refuses_while_a_save_is_in_progress() {
        let mut state = AppState::default();
        let request = state.new_request();
        state.flow.save = Some(PendingSave {
            request,
            revision: state.session.revision(),
            then: None,
            path: std::path::PathBuf::from("x.pgn"),
            check: SaveCheck::default(),
        });
        let error = state
            .assistant_new(&call("game_new"))
            .expect_err("save in progress");
        assert_eq!(error.code(), ErrorCode::NotAvailable);
        assert!(error.body().message.contains("save is in progress"));
    }
}
