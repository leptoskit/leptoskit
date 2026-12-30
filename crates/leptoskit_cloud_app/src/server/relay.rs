//! `relay`: the public addresses of the reviews people share with
//! `leptoskit review --share`.
//!
//! It is a process of its own, since every byte of every shared review goes
//! through it. It has no part in the control plane but the keys the control
//! plane publishes, which it checks tickets with.

use std::time::Duration;

use leptoskit_axum::GracefulShutdown;
use leptoskit_cloud::reviews::SHARED_AT_ONCE;
use leptoskit_cloud::server::Tickets;
use leptoskit_relay::server::Admit;
use leptoskit_relay::server::Options;
use leptoskit_relay::server::Relay;

use super::Error;
use super::config::RelayConfig;

/// How long the requests under way get when it stops. A review's page keeps
/// one open for as long as it is shown, and calls again.
const GRACE: Duration = Duration::from_secs(2);

/// Lets in whoever the control plane gave a ticket.
struct Ticketed(Tickets);

impl Admit for Ticketed {
	fn admit<'a>(
		&'a self,
		token: &'a str,
	) -> std::pin::Pin<Box<dyn Future<Output = Result<String, String>> + Send + 'a>> {
		Box::pin(self.0.account(token))
	}
}

pub(super) async fn serve(config: RelayConfig) -> Result<(), Error> {
	let tickets =
		Tickets::new(&config.origin, &config.relay, &config.keys).map_err(Error::Serve)?;
	let mut options = Options::new(config.base);
	options.computers = SHARED_AT_ONCE;
	let relay = Relay::new(options, Ticketed(tickets));
	let listener = tokio::net::TcpListener::bind(config.bind)
		.await
		.map_err(|error| Error::Serve(format!("couldn't listen on {}: {error}", config.bind)))?;
	let address = listener
		.local_addr()
		.map_err(|error| Error::Serve(error.to_string()))?;
	super::announce(address, false);
	// There is one relay, so nothing else takes over while it stops.
	let shutdown = GracefulShutdown::new()
		.drain_delay(Duration::ZERO)
		.grace_period(GRACE);

	match leptoskit_axum::serve_listener_with(listener, relay.router(), shutdown).await {
		// A tunnel stays open for as long as the review does, so there is
		// nothing to wait for.
		Ok(()) | Err(leptoskit_axum::ServeError::GracePeriodElapsed { .. }) => Ok(()),
		Err(error) => Err(Error::Serve(error.to_string())),
	}
}
