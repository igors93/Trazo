//! Model Context Protocol (MCP) support: lets an AI assistant such as
//! ChatGPT or Claude read and edit the plan open in Trazo through tools.
//!
//! The protocol layer here knows nothing about the interface. The tools
//! themselves run inside the app (`crate::app::mcp_tools`), on the open
//! project, so every change shows live and can be undone.

pub use trazo_mcp::tools::ToolOutput;

pub mod bridge;
pub mod clients;
pub mod events;
pub mod protocol;
pub mod server;
pub mod tunnel;

/// The local port of the MCP server, unless `TRAZO_MCP_PORT` says otherwise.
pub const DEFAULT_PORT: u16 = 7799;

pub fn port() -> u16 {
    std::env::var("TRAZO_MCP_PORT")
        .ok()
        .and_then(|value| value.trim().parse::<u16>().ok())
        .filter(|port| *port != 0)
        .unwrap_or(DEFAULT_PORT)
}

/// The address clients connect to on this computer.
pub fn local_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_url_points_at_the_mcp_endpoint() {
        assert_eq!(local_url(7799), "http://127.0.0.1:7799/mcp");
    }
}
