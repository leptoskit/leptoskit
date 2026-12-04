use leptoskit_reactive::prelude::*;
use leptoskit_rpc::server_fn::ServerFnError;
use leptoskit_rpc::server_fn::server;
use leptoskit_rpc::server_fn::codec::StreamingText;
use leptoskit_rpc::server_fn::codec::TextStream;
use leptoskit_rpc::api;

#[api]
#[server(output = StreamingText)]
pub async fn tail() -> Result<TextStream, ServerFnError> {
	unimplemented!()
}

fn main() {}
