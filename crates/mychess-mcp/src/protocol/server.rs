//! The MCP server: tool router, instructions and the stdio transport.

use std::sync::Arc;
use std::time::Instant;

use mychess_app::llm_tools::engine::{
    self, EngineAnalysis, EngineAnalyzeParams, EngineListParams, EngineListing,
};
use mychess_app::llm_tools::position::{
    self, MovesValidateParams, MovesValidation, PositionDescribeParams, PositionDescription,
};
use mychess_app::llm_tools::{CATALOG, CallError, ErrorCode, Exposure, ToolContext, ToolError};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::{ToolCallContext, schema_for_output};
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, Implementation, ServerCapabilities,
    ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData, RoleServer, ServerHandler, ServiceExt, tool, tool_handler, tool_router};

use super::result::{error_result, outcome_label, respond};
use crate::config::Config;
use crate::runtime::guard::Guard;
use crate::text::INSTRUCTIONS;

/// State shared by every call.
struct Shared {
    guard: Guard,
    /// The engines, ceilings and pool of the engine tools.
    tools: ToolContext,
}

/// The MyChess MCP server.
#[derive(Clone)]
pub struct MyChessServer {
    shared: Arc<Shared>,
    tool_router: ToolRouter<Self>,
}

impl MyChessServer {
    /// Builds the server for `config`: only the tools `--toolsets` and
    /// `--read-only` allow are routed (D4736).
    #[must_use]
    pub fn new(config: &Config) -> Self {
        Self::with_exposure(config, &config.exposure)
    }

    /// Like [`MyChessServer::new`] with the engine tools running on `tools`
    /// instead of the context of `config` (tests give it a scripted engine).
    #[must_use]
    pub fn with_tool_context(config: &Config, tools: ToolContext) -> Self {
        let mut server = Self::with_exposure(config, &config.exposure);
        if let Some(shared) = Arc::get_mut(&mut server.shared) {
            shared.tools = tools;
        }
        server
    }

    fn with_exposure(config: &Config, exposure: &Exposure) -> Self {
        let mut tool_router = Self::tool_router();
        for tool in CATALOG.iter().filter(|tool| !exposure.allows(tool)) {
            tool_router.remove_route(tool.name);
        }
        Self {
            shared: Arc::new(Shared {
                guard: Guard::new(config.config_dir.clone()),
                tools: config.tool_context(),
            }),
            tool_router,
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
        respond(position::describe(&params), PositionDescription::summary)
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

    #[tool(
        name = "engine_analyze",
        description = engine::ANALYZE_DESCRIPTION,
        output_schema = schema_for_output::<EngineAnalysis>(),
        annotations(
            title = "Analyze with an engine",
            read_only_hint = true,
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
}

#[tool_handler(router = self.tool_router)]
// The macro also generates `list_tools`, which has no `.await`.
#[allow(clippy::unused_async_trait_impl)]
impl ServerHandler for MyChessServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                "mychess-mcp",
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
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

/// Serves `config` on the process's stdin and stdout until the client leaves.
///
/// # Errors
///
/// [`ServeError`] when the transport cannot start or breaks.
pub async fn serve_stdio(config: &Config) -> Result<(), ServeError> {
    let server = MyChessServer::new(config);
    let running = server
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| ServeError::Start(e.to_string()))?;
    running
        .waiting()
        .await
        .map_err(|e| ServeError::Run(e.to_string()))?;
    Ok(())
}
