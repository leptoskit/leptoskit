use leptoskit_reactive::prelude::*;
use leptoskit_rpc::server_fn::ServerFnError;
use leptoskit_rpc::server_fn::server;
use leptoskit_rpc::api;

#[api]
#[server(Ping, "/api")]
pub async fn ping() -> Result<(), ServerFnError> {
	Ok(())
}

fn main() {}
