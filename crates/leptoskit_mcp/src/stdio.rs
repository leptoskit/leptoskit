//! Newline-delimited JSON-RPC `stdio` transport for local Claude Desktop,
//! Claude Code, Gemini CLI, and Cursor invocations.

use tokio::io::AsyncBufRead;
use tokio::io::AsyncBufReadExt;
use tokio::io::AsyncWrite;
use tokio::io::AsyncWriteExt;
use tokio::io::BufReader;

use crate::auth::Caller;
use crate::dispatch::DispatchOutcome;
use crate::dispatch::RequestMeta;
use crate::error::McpError;
use crate::error::Result;
use crate::server::Server;

impl Server {
	/// Serves newline-delimited MCP JSON-RPC on `stdin`/`stdout` until EOF,
	/// running as `caller`.
	///
	/// # Errors
	///
	/// Returns [`McpError::Internal`] if reading `stdin` or writing `stdout` fails.
	pub async fn serve_stdio(&self, caller: Caller) -> Result<()> {
		let stdin = BufReader::new(tokio::io::stdin());
		let stdout = tokio::io::stdout();
		self.serve_io(stdin, stdout, caller).await
	}

	/// Serves newline-delimited MCP JSON-RPC over arbitrary async `reader` and
	/// `writer` streams (used by [`Self::serve_stdio`] and tests).
	///
	/// # Errors
	///
	/// Returns [`McpError::Internal`] on I/O failure.
	pub async fn serve_io<R, W>(&self, mut reader: R, mut writer: W, caller: Caller) -> Result<()>
	where
		R: AsyncBufRead + Unpin,
		W: AsyncWrite + Unpin,
	{
		let meta = RequestMeta::default();
		let mut line = String::new();

		loop {
			line.clear();
			let bytes = reader
				.read_line(&mut line)
				.await
				.map_err(|error| McpError::internal(format!("stdio read error: {error}")))?;

			if bytes == 0 {
				break;
			}

			let trimmed = line.trim();

			if trimmed.is_empty() {
				continue;
			}

			let response = match self.dispatch_raw(trimmed, &caller, &meta).await {
				DispatchOutcome::Response(resp) | DispatchOutcome::BadRequest(resp) => Some(resp),
				DispatchOutcome::Accepted => None,
			};

			if let Some(resp) = response {
				let encoded = serde_json::to_string(&resp)
					.map_err(|error| McpError::internal(format!("stdio encode error: {error}")))?;
				writer
					.write_all(encoded.as_bytes())
					.await
					.map_err(|error| McpError::internal(format!("stdio write error: {error}")))?;
				writer
					.write_all(b"\n")
					.await
					.map_err(|error| McpError::internal(format!("stdio write error: {error}")))?;
				writer
					.flush()
					.await
					.map_err(|error| McpError::internal(format!("stdio flush error: {error}")))?;
			}
		}

		Ok(())
	}
}
