//! The MCP server: tool router, answers and instructions. The transport is
//! the host's: stdio in the `mychess-mcp` binary, local HTTP in the live mode
//! of the window (ADR 0022).

use std::sync::Arc;
use std::time::Instant;

use mychess_app::llm_tools::chapter::{
    self, AnnotationsApplied, ChapterAddMovesParams, ChapterAnnotateParams, ChapterCreateParams,
    ChapterCreated, ChapterEditParams, ChapterEdited, MovesAdded,
};
use mychess_app::llm_tools::db::{
    self, BaseInfo, BaseListing, DbGetGameParams, DbInfoParams, DbListParams, DbResultsParams,
    DbSearchHeaderParams, DbSearchMovesParams, DbSearchPatternParams, DbSearchPositionParams,
    GameDetail, PlayerProfile, PlayerProfileParams, ResultsPage, SearchOutcome,
};
use mychess_app::llm_tools::endgame::{self, EndgameProbeParams, EndgameReport};
use mychess_app::llm_tools::engine::{
    self, EngineAnalysis, EngineAnalyzeParams, EngineListParams, EngineListing,
};
use mychess_app::llm_tools::export::{self, StudyExport, StudyExportParams};
use mychess_app::llm_tools::jobs::{
    self, JobCancelParams, JobCancelled, JobReport, JobStatusParams,
};
use mychess_app::llm_tools::opening::{
    self, NoveltyAnswer, OpeningExploreParams, OpeningIdentification, OpeningIdentifyParams,
    OpeningNoveltyParams, OpeningTree,
};
use mychess_app::llm_tools::position::{
    self, MovesValidateParams, MovesValidation, PositionDescribeParams, PositionDescription,
};
use mychess_app::llm_tools::review::{self, GameReviewParams, ReviewStarted};
use mychess_app::llm_tools::study::{
    self, StudyCreateParams, StudyCreated, StudyGetParams, StudyListParams, StudyListing, StudyView,
};
use mychess_app::llm_tools::window::{
    self, BoardShowParams, BoardShown, GameOpenParams, GameOpened, PaneShowParams, PaneShown,
    StudyOpenParams, StudyOpened, WindowState, WindowStateParams,
};
use mychess_app::llm_tools::{
    CATALOG, CallError, ErrorCode, Exposure, ToolContext, ToolError, WindowBridge, call_async,
};
use rmcp::handler::server::router::prompt::PromptRouter;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::{ToolCallContext, schema_for_output};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation,
    ListResourceTemplatesResult, ListResourcesResult, PaginatedRequestParams, PromptMessage,
    ReadResourceRequestParams, ReadResourceResponse, Role, ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{
    ErrorData, RoleServer, ServerHandler, prompt, prompt_handler, prompt_router, tool,
    tool_handler, tool_router,
};

use super::prompts::{
    AnnotateGameArgs, EndgameStudyArgs, LiveSessionArgs, ModelGamesArgs, OpeningStudyArgs,
    StrategyStudyArgs,
};
use super::resources;
use super::result::{error_result, outcome_label, respond, respond_output};
use crate::config::Config;
use crate::runtime::guard::Guard;
use crate::text::{INSTRUCTIONS, LIVE_INSTRUCTIONS};

/// Awaits a database scan and answers `cancelled` when the client cancels the
/// request (D4726). Losing the race drops the call, and dropping it trips the
/// token the scan itself checks (`llm_tools::db::scanning`): without that the
/// answer would be `cancelled` while the whole index kept being read.
async fn until_cancelled<T>(
    context: &RequestContext<RoleServer>,
    work: impl Future<Output = Result<T, ToolError>>,
) -> Result<T, CallError> {
    tokio::select! {
        result = work => result.map_err(CallError::from),
        () = context.ct.cancelled() => Err(CallError::from(ToolError::new(
            ErrorCode::Cancelled,
            "The request was cancelled; the search was stopped.",
        ))),
    }
}

/// State shared by every call.
struct Shared {
    guard: Guard,
    /// The engines, ceilings and pool of the engine tools, and the databases
    /// and result sets of the database tools.
    tools: ToolContext,
    /// Whether this host has a MyChess window: it changes the instructions,
    /// the prompts and the resources, never a tool (spec M10-2, D5190).
    live: bool,
}

/// The MyChess MCP server.
#[derive(Clone)]
pub struct MyChessServer {
    shared: Arc<Shared>,
    tool_router: ToolRouter<Self>,
    prompt_router: PromptRouter<Self>,
}

impl MyChessServer {
    /// Builds the server for `config`: only the tools `--toolsets` and
    /// `--read-only` allow are routed (D4736).
    #[must_use]
    pub fn new(config: &Config) -> Self {
        Self::with_exposure(config, &config.exposure, false)
    }

    /// Like [`MyChessServer::new`] with the engine tools running on `tools`
    /// instead of the context of `config` (tests give it a scripted engine).
    #[must_use]
    pub fn with_tool_context(config: &Config, tools: ToolContext) -> Self {
        let mut server = Self::with_exposure(config, &config.exposure, false);
        if let Some(shared) = Arc::get_mut(&mut server.shared) {
            shared.tools = tools;
        }
        server
    }

    /// The server of the live mode: the tools of `config` plus the `window`
    /// group, which reaches the MyChess window through `window` (spec M10-2,
    /// D5170). Only a host that has a window calls this.
    #[must_use]
    pub fn with_window(config: &Config, window: Arc<dyn WindowBridge>) -> Self {
        let exposure = config.exposure.clone().with_window();
        let mut server = Self::with_exposure(config, &exposure, true);
        if let Some(shared) = Arc::get_mut(&mut server.shared) {
            shared.tools = config.tool_context().with_window(window);
        }
        server
    }

    /// Hands a window call to the window, or answers `window_unavailable`
    /// when this host has none. The router already checked the parameters
    /// against the schema; the window parses them again, because the window
    /// is what decides what a call means.
    async fn window_call<T: serde::Serialize>(
        &self,
        tool: &str,
        params: &T,
    ) -> Result<CallToolResult, ErrorData> {
        let arguments = serde_json::to_value(params).map_err(|error| {
            ErrorData::internal_error(format!("cannot pass the arguments on: {error}"), None)
        })?;
        respond_output(call_async(&self.shared.tools, tool, &arguments).await)
    }

    fn with_exposure(config: &Config, exposure: &Exposure, live: bool) -> Self {
        let mut tool_router = Self::tool_router();
        for tool in CATALOG.iter().filter(|tool| !exposure.allows(tool)) {
            tool_router.remove_route(tool.name);
        }
        let mut prompt_router = Self::prompt_router();
        if !live {
            // A host without a window has no open window to work in.
            prompt_router.remove_route(super::prompts::LIVE_NAME);
        }
        Self {
            shared: Arc::new(Shared {
                guard: Guard::new(config.config_dir.clone()),
                tools: config.tool_context(),
                live,
            }),
            tool_router,
            prompt_router,
        }
    }

    /// The names of the tools this server answers, in `tools/list` order.
    #[must_use]
    pub fn tool_names(&self) -> Vec<String> {
        self.tool_router
            .list_all()
            .into_iter()
            .map(|tool| tool.name.into_owned())
            .collect()
    }
}

#[tool_router]
impl MyChessServer {
    #[tool(
        name = "position_describe",
        description = position::DESCRIBE_DESCRIPTION,
        output_schema = schema_for_output::<PositionDescription>(),
        annotations(
            title = "Describe a position",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn position_describe(
        &self,
        Parameters(params): Parameters<PositionDescribeParams>,
    ) -> Result<CallToolResult, ErrorData> {
        // The node of a study needs the host's studies folder (D4752).
        respond(
            position::describe_async(&self.shared.tools, &params).await,
            PositionDescription::summary,
        )
    }

    #[tool(
        name = "moves_validate",
        description = position::VALIDATE_DESCRIPTION,
        output_schema = schema_for_output::<MovesValidation>(),
        annotations(
            title = "Validate moves",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn moves_validate(
        &self,
        Parameters(params): Parameters<MovesValidateParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(position::validate(&params), MovesValidation::summary)
    }

    #[tool(
        name = "engine_list",
        description = engine::LIST_DESCRIPTION,
        output_schema = schema_for_output::<EngineListing>(),
        annotations(
            title = "List the engines",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn engine_list(
        &self,
        Parameters(_): Parameters<EngineListParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(Ok(engine::list(&self.shared.tools)), EngineListing::summary)
    }

    // `read_only_hint` is false because `insert` writes into a study: the
    // spec's table annotates the tool RO "without insert", and an MCP
    // annotation cannot say "only sometimes". A client that auto-approves
    // read-only tools must not write to a file of the user unasked; under
    // `--read-only` the tool stays listed and `insert` is refused (D4736).
    #[tool(
        name = "engine_analyze",
        description = engine::ANALYZE_DESCRIPTION,
        output_schema = schema_for_output::<EngineAnalysis>(),
        annotations(
            title = "Analyze with an engine",
            read_only_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn engine_analyze(
        &self,
        Parameters(params): Parameters<EngineAnalyzeParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        // A cancelled request drops the call, which stops the search (D4726).
        let outcome = tokio::select! {
            result = engine::analyze(&self.shared.tools, &params) => {
                result.map_err(CallError::from)
            }
            () = context.ct.cancelled() => Err(CallError::from(ToolError::new(
                ErrorCode::Cancelled,
                "The request was cancelled; the search was stopped.",
            ))),
        };
        respond(outcome, EngineAnalysis::summary)
    }

    #[tool(
        name = "study_create",
        description = study::CREATE_DESCRIPTION,
        output_schema = schema_for_output::<StudyCreated>(),
        annotations(
            title = "Create a study",
            read_only_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn study_create(
        &self,
        Parameters(params): Parameters<StudyCreateParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            study::create_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            StudyCreated::summary,
        )
    }

    #[tool(
        name = "study_list",
        description = study::LIST_DESCRIPTION,
        output_schema = schema_for_output::<StudyListing>(),
        annotations(
            title = "List the studies",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn study_list(
        &self,
        Parameters(params): Parameters<StudyListParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            study::list_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            StudyListing::summary,
        )
    }

    #[tool(
        name = "study_get",
        description = study::GET_DESCRIPTION,
        output_schema = schema_for_output::<StudyView>(),
        annotations(
            title = "Read a study",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn study_get(
        &self,
        Parameters(params): Parameters<StudyGetParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            study::get_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            StudyView::summary,
        )
    }

    #[tool(
        name = "chapter_create",
        description = chapter::CREATE_DESCRIPTION,
        output_schema = schema_for_output::<ChapterCreated>(),
        annotations(
            title = "Add a chapter",
            read_only_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn chapter_create(
        &self,
        Parameters(params): Parameters<ChapterCreateParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            chapter::create_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            ChapterCreated::summary,
        )
    }

    #[tool(
        name = "chapter_add_moves",
        description = chapter::ADD_MOVES_DESCRIPTION,
        output_schema = schema_for_output::<MovesAdded>(),
        annotations(
            title = "Put moves in a chapter",
            read_only_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn chapter_add_moves(
        &self,
        Parameters(params): Parameters<ChapterAddMovesParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            chapter::add_moves_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            MovesAdded::summary,
        )
    }

    #[tool(
        name = "chapter_annotate",
        description = chapter::ANNOTATE_DESCRIPTION,
        output_schema = schema_for_output::<AnnotationsApplied>(),
        annotations(
            title = "Annotate nodes of a chapter",
            read_only_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn chapter_annotate(
        &self,
        Parameters(params): Parameters<ChapterAnnotateParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            chapter::annotate_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            AnnotationsApplied::summary,
        )
    }

    #[tool(
        name = "chapter_edit",
        description = chapter::EDIT_DESCRIPTION,
        output_schema = schema_for_output::<ChapterEdited>(),
        annotations(
            title = "Edit a chapter",
            read_only_hint = false,
            idempotent_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn chapter_edit(
        &self,
        Parameters(params): Parameters<ChapterEditParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            chapter::edit_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            ChapterEdited::summary,
        )
    }

    #[tool(
        name = "study_export",
        description = export::DESCRIPTION,
        output_schema = schema_for_output::<StudyExport>(),
        annotations(
            title = "Export a study to a PGN file",
            read_only_hint = false,
            idempotent_hint = false,
            destructive_hint = true,
            open_world_hint = false
        )
    )]
    async fn study_export(
        &self,
        Parameters(params): Parameters<StudyExportParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            export::export_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            StudyExport::summary,
        )
    }

    #[tool(
        name = "opening_identify",
        description = opening::IDENTIFY_DESCRIPTION,
        output_schema = schema_for_output::<OpeningIdentification>(),
        annotations(
            title = "Identify the opening of a position",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn opening_identify(
        &self,
        Parameters(params): Parameters<OpeningIdentifyParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            opening::identify_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            OpeningIdentification::summary,
        )
    }

    #[tool(
        name = "opening_explore",
        description = opening::EXPLORE_DESCRIPTION,
        output_schema = schema_for_output::<OpeningTree>(),
        annotations(
            title = "Explore the opening tree of a database",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn opening_explore(
        &self,
        Parameters(params): Parameters<OpeningExploreParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            until_cancelled(
                &context,
                opening::explore_async(&self.shared.tools, &params),
            )
            .await,
            OpeningTree::summary,
        )
    }

    #[tool(
        name = "opening_novelty",
        description = opening::NOVELTY_DESCRIPTION,
        output_schema = schema_for_output::<NoveltyAnswer>(),
        annotations(
            title = "Find the novelty of a game in a database",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn opening_novelty(
        &self,
        Parameters(params): Parameters<OpeningNoveltyParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            until_cancelled(
                &context,
                opening::novelty_async(&self.shared.tools, &params),
            )
            .await,
            NoveltyAnswer::summary,
        )
    }

    #[tool(
        name = "endgame_probe",
        description = endgame::PROBE_DESCRIPTION,
        output_schema = schema_for_output::<EndgameReport>(),
        annotations(
            title = "Probe the endgame tablebases",
            read_only_hint = true,
            idempotent_hint = true,
            // Table 6.2 keeps it closed: an online lookup asks Lichess, but
            // only with `--allow-network`, and the answer of a tablebase is
            // a fact that does not change.
            open_world_hint = false
        )
    )]
    async fn endgame_probe(
        &self,
        Parameters(params): Parameters<EndgameProbeParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            endgame::probe(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            EndgameReport::summary,
        )
    }

    #[tool(
        name = "db_list",
        description = db::LIST_DESCRIPTION,
        output_schema = schema_for_output::<BaseListing>(),
        annotations(
            title = "List the databases",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn db_list(
        &self,
        Parameters(_): Parameters<DbListParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            db::list_async(&self.shared.tools)
                .await
                .map_err(CallError::from),
            BaseListing::summary,
        )
    }

    #[tool(
        name = "db_info",
        description = db::INFO_DESCRIPTION,
        output_schema = schema_for_output::<BaseInfo>(),
        annotations(
            title = "Describe a database",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn db_info(
        &self,
        Parameters(params): Parameters<DbInfoParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            db::info_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            BaseInfo::summary,
        )
    }

    #[tool(
        name = "db_search_position",
        description = db::SEARCH_POSITION_DESCRIPTION,
        output_schema = schema_for_output::<SearchOutcome>(),
        annotations(
            title = "Search games by position",
            read_only_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn db_search_position(
        &self,
        Parameters(params): Parameters<DbSearchPositionParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            until_cancelled(
                &context,
                db::search_position_async(&self.shared.tools, &params),
            )
            .await,
            SearchOutcome::summary,
        )
    }

    #[tool(
        name = "db_search_header",
        description = db::SEARCH_HEADER_DESCRIPTION,
        output_schema = schema_for_output::<SearchOutcome>(),
        annotations(
            title = "Search games by their headers",
            read_only_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn db_search_header(
        &self,
        Parameters(params): Parameters<DbSearchHeaderParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            until_cancelled(&context, db::search_async(&self.shared.tools, &params)).await,
            SearchOutcome::summary,
        )
    }

    #[tool(
        name = "db_search_moves",
        description = db::SEARCH_MOVES_DESCRIPTION,
        output_schema = schema_for_output::<SearchOutcome>(),
        annotations(
            title = "Search games by a sequence of moves",
            read_only_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn db_search_moves(
        &self,
        Parameters(params): Parameters<DbSearchMovesParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            until_cancelled(
                &context,
                db::search_moves_async(&self.shared.tools, &params),
            )
            .await,
            SearchOutcome::summary,
        )
    }

    #[tool(
        name = "db_search_pattern",
        description = db::SEARCH_PATTERN_DESCRIPTION,
        output_schema = schema_for_output::<SearchOutcome>(),
        annotations(
            title = "Search games by a ready-made pattern",
            read_only_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn db_search_pattern(
        &self,
        Parameters(params): Parameters<DbSearchPatternParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            until_cancelled(
                &context,
                db::search_pattern_async(&self.shared.tools, &params),
            )
            .await,
            SearchOutcome::summary,
        )
    }

    #[tool(
        name = "db_results",
        description = db::RESULTS_DESCRIPTION,
        output_schema = schema_for_output::<ResultsPage>(),
        annotations(
            title = "Page through a search",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn db_results(
        &self,
        Parameters(params): Parameters<DbResultsParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            db::results_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            ResultsPage::summary,
        )
    }

    #[tool(
        name = "db_get_game",
        description = db::GET_GAME_DESCRIPTION,
        output_schema = schema_for_output::<GameDetail>(),
        annotations(
            title = "Read one game",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn db_get_game(
        &self,
        Parameters(params): Parameters<DbGetGameParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            db::get_game_async(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            GameDetail::summary,
        )
    }

    #[tool(
        name = "player_profile",
        description = db::PROFILE_DESCRIPTION,
        output_schema = schema_for_output::<PlayerProfile>(),
        annotations(
            title = "Profile a player in a database",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn player_profile(
        &self,
        Parameters(params): Parameters<PlayerProfileParams>,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            until_cancelled(&context, db::profile_async(&self.shared.tools, &params)).await,
            PlayerProfile::summary,
        )
    }

    // `game_review` writes into a study when `write` is given, so it is not
    // read-only; the tool itself refuses a write on a `--read-only` server,
    // as `engine_analyze.insert` does (spec table 6.2).
    #[tool(
        name = "game_review",
        description = review::DESCRIPTION,
        output_schema = schema_for_output::<ReviewStarted>(),
        annotations(
            title = "Review a game with an engine",
            read_only_hint = false,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn game_review(
        &self,
        Parameters(params): Parameters<GameReviewParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            review::review(&self.shared.tools, &params)
                .await
                .map_err(CallError::from),
            ReviewStarted::summary,
        )
    }

    #[tool(
        name = "job_status",
        description = jobs::STATUS_DESCRIPTION,
        output_schema = schema_for_output::<JobReport>(),
        annotations(
            title = "Ask how a job is going",
            read_only_hint = true,
            idempotent_hint = false,
            open_world_hint = false
        )
    )]
    async fn job_status(
        &self,
        Parameters(params): Parameters<JobStatusParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            self.shared
                .tools
                .jobs()
                .status(&params)
                .await
                .map_err(CallError::from),
            JobReport::summary,
        )
    }

    #[tool(
        name = "job_cancel",
        description = jobs::CANCEL_DESCRIPTION,
        output_schema = schema_for_output::<JobCancelled>(),
        annotations(
            title = "Stop a job",
            read_only_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn job_cancel(
        &self,
        Parameters(params): Parameters<JobCancelParams>,
    ) -> Result<CallToolResult, ErrorData> {
        respond(
            self.shared
                .tools
                .jobs()
                .cancel(&params)
                .map_err(CallError::from),
            JobCancelled::summary,
        )
    }

    // The five tools of the live mode (spec M10-2 section 6.2). They change
    // what the user sees, not a file, so `read_only_hint` is false for every
    // one that moves the window; all of them are idempotent (asking twice
    // leaves the window in the same place).
    #[tool(
        name = "window_state",
        description = window::STATE_DESCRIPTION,
        output_schema = schema_for_output::<WindowState>(),
        annotations(
            title = "What the window shows",
            read_only_hint = true,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn window_state(
        &self,
        Parameters(params): Parameters<WindowStateParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.window_call(window::STATE_NAME, &params).await
    }

    #[tool(
        name = "board_show",
        description = window::BOARD_SHOW_DESCRIPTION,
        output_schema = schema_for_output::<BoardShown>(),
        annotations(
            title = "Show a position on the board",
            read_only_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn board_show(
        &self,
        Parameters(params): Parameters<BoardShowParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.window_call(window::BOARD_SHOW_NAME, &params).await
    }

    #[tool(
        name = "study_open",
        description = window::STUDY_OPEN_DESCRIPTION,
        output_schema = schema_for_output::<StudyOpened>(),
        annotations(
            title = "Open a study chapter in the window",
            read_only_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn study_open(
        &self,
        Parameters(params): Parameters<StudyOpenParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.window_call(window::STUDY_OPEN_NAME, &params).await
    }

    #[tool(
        name = "game_open",
        description = window::GAME_OPEN_DESCRIPTION,
        output_schema = schema_for_output::<GameOpened>(),
        annotations(
            title = "Open a game in the window",
            read_only_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn game_open(
        &self,
        Parameters(params): Parameters<GameOpenParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.window_call(window::GAME_OPEN_NAME, &params).await
    }

    #[tool(
        name = "pane_show",
        description = window::PANE_SHOW_DESCRIPTION,
        output_schema = schema_for_output::<PaneShown>(),
        annotations(
            title = "Show a pane of the window",
            read_only_hint = false,
            idempotent_hint = true,
            open_world_hint = false
        )
    )]
    async fn pane_show(
        &self,
        Parameters(params): Parameters<PaneShowParams>,
    ) -> Result<CallToolResult, ErrorData> {
        self.window_call(window::PANE_SHOW_NAME, &params).await
    }
}

/// The five flows of section 7 (D4737). The text is in
/// `src/text/prompts/`; the arguments the user filled in are appended to it.
#[prompt_router]
// The macro generates a public `<name>_prompt_attr` per prompt, without a
// doc comment of its own.
#[allow(missing_docs)]
impl MyChessServer {
    /// Build a study of an opening from the user's database and engine.
    #[prompt(name = "opening_study", title = "Study an opening")]
    async fn opening_study(
        &self,
        Parameters(args): Parameters<OpeningStudyArgs>,
    ) -> Result<Vec<PromptMessage>, ErrorData> {
        Ok(vec![PromptMessage::new_text(Role::User, args.message())])
    }

    /// Review a game with the engine and write the comments into a study.
    #[prompt(name = "annotate_game", title = "Annotate a game")]
    async fn annotate_game(
        &self,
        Parameters(args): Parameters<AnnotateGameArgs>,
    ) -> Result<Vec<PromptMessage>, ErrorData> {
        Ok(vec![PromptMessage::new_text(Role::User, args.message())])
    }

    /// Build a study of an endgame theme from the tablebases.
    #[prompt(name = "endgame_study", title = "Study an endgame")]
    async fn endgame_study(
        &self,
        Parameters(args): Parameters<EndgameStudyArgs>,
    ) -> Result<Vec<PromptMessage>, ErrorData> {
        Ok(vec![PromptMessage::new_text(Role::User, args.message())])
    }

    /// Build a study of a structure or theme from model games.
    #[prompt(name = "strategy_study", title = "Study a structure")]
    async fn strategy_study(
        &self,
        Parameters(args): Parameters<StrategyStudyArgs>,
    ) -> Result<Vec<PromptMessage>, ErrorData> {
        Ok(vec![PromptMessage::new_text(Role::User, args.message())])
    }

    /// Find the games of the user's database that answer a question.
    #[prompt(name = "model_games", title = "Find model games")]
    async fn model_games(
        &self,
        Parameters(args): Parameters<ModelGamesArgs>,
    ) -> Result<Vec<PromptMessage>, ErrorData> {
        Ok(vec![PromptMessage::new_text(Role::User, args.message())])
    }

    /// Work on the game that is open in the MyChess window (live mode only).
    #[prompt(name = "live_session", title = "Work in the open window")]
    async fn live_session(
        &self,
        Parameters(args): Parameters<LiveSessionArgs>,
    ) -> Result<Vec<PromptMessage>, ErrorData> {
        Ok(vec![PromptMessage::new_text(Role::User, args.message())])
    }
}

#[tool_handler(router = self.tool_router)]
#[prompt_handler(router = self.prompt_router)]
// The macros also generate `list_tools`, which has no `.await`.
#[allow(clippy::unused_async_trait_impl)]
impl ServerHandler for MyChessServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .enable_prompts()
                .build(),
        )
        .with_server_info(Implementation::new(
            "mychess-mcp",
            env!("CARGO_PKG_VERSION"),
        ))
        .with_instructions(if self.shared.live {
            LIVE_INSTRUCTIONS
        } else {
            INSTRUCTIONS
        })
    }

    /// The fixed resources: the annotation guide (spec section 8, D4738).
    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        Ok(resources::list(self.shared.live))
    }

    /// The resource templates: the PGN of a study, of a chapter and of a
    /// game of a database (spec section 8, D4738).
    async fn list_resource_templates(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourceTemplatesResult, ErrorData> {
        Ok(resources::templates())
    }

    /// Reads one resource. The online-game lock does not apply: nothing here
    /// analyses a position (D4731).
    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let started = Instant::now();
        let outcome = resources::read(&self.shared.tools, &request.uri, self.shared.live).await;
        tracing::info!(
            resource = ?request.uri,
            result = if outcome.is_ok() { "ok" } else { "error" },
            ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "resource read"
        );
        Ok(ReadResourceResponse::Complete(outcome?))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let started = Instant::now();
        let name = request.name.to_string();
        // The online-game lock is checked on every call, before anything runs (D4731).
        if let Err(error) = self.shared.guard.check(&name, request.arguments.as_ref()) {
            tracing::info!(tool = ?name, result = error.code().as_str(), ms = 0_u64, "tool call");
            return Ok(CallToolResponse::Complete(error_result(&error)));
        }
        let context = ToolCallContext::new(self, request, context);
        let outcome = self.tool_router.call(context).await;
        let label = match &outcome {
            Ok(CallToolResponse::Complete(result)) => outcome_label(result),
            Ok(_) => "incomplete".to_owned(),
            Err(_) => "protocol_error".to_owned(),
        };
        tracing::info!(
            tool = ?name,
            result = %label,
            ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            "tool call"
        );
        outcome
    }
}

/// Why the server could not run.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// The transport or the handshake failed at start-up.
    #[error("cannot start the MCP service: {0}")]
    Start(String),
    /// The connection ended with an error.
    #[error("the MCP service stopped with an error: {0}")]
    Run(String),
}
