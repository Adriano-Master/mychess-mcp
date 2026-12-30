//! The stdio transport of the `mychess-mcp` binary.

use mychess_mcp_server::{Config, MyChessServer, ServeError};
use rmcp::ServiceExt;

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
