#![cfg(not(target_arch = "wasm32"))]

use std::io::Write;
use std::time::Duration;

use brotli::CompressorWriter;
use flate2::Compression;
use flate2::write::GzEncoder;
use flate2::write::ZlibEncoder;
use leptoskit_plugin_http::Client;
use leptoskit_plugin_http::Config;
use leptoskit_plugin_http::Error;
use leptoskit_plugin_http::Header;
use leptoskit_plugin_http::Method;
use leptoskit_plugin_http::Request;
use tokio::io::AsyncReadExt;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::net::TcpStream;

async fn listener() -> (TcpListener, String) {
	let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
	let origin = format!("http://{}", listener.local_addr().unwrap());
	(listener, origin)
}
async fn request_head(stream: &mut TcpStream) -> Vec<u8> {
	let mut request = Vec::new();

	while !request.ends_with(b"\r\n\r\n") {
		let byte = stream.read_u8().await.unwrap();
		request.push(byte);
		assert!(request.len() < 16 * 1024);
	}

	request
}

async fn assert_transport_closed(stream: &mut TcpStream) {
	let mut buffer = [0; 1];
	let result = tokio::time::timeout(Duration::from_secs(2), stream.read(&mut buffer))
		.await
		.expect("cancelled request retained its socket");
	// Cancellation with unread response bytes may reset TCP instead of sending
	// FIN.
	match result {
		Ok(0) => {}
		Err(error)
			if matches!(
				error.kind(),
				std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
			) => {}
		result => panic!("expected a closed transport, received {result:?}"),
	}
}

#[tokio::test]
async fn binary_bodies_headers_and_unsuccessful_status_are_preserved() {
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		let header = request_head(&mut stream).await;
		assert!(header.starts_with(b"POST /echo HTTP/1.1\r\n"));
		assert!(
			String::from_utf8_lossy(&header)
				.to_ascii_lowercase()
				.contains("x-input: binary\r\n")
		);
		let mut input = [0; 4];
		stream.read_exact(&mut input).await.unwrap();
		assert_eq!(input, [0, 255, 128, 42]);
		stream.write_all(b"HTTP/1.1 422 Unprocessable Content\r\nContent-Length: 4\r\nX-Reply: value\r\nConnection: close\r\n\r\n\x00\xff\x80\x2a").await.unwrap();
	});
	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();
	let mut request = Request::get(format!("{origin}/echo"));
	request.method = Method::Post;
	request.headers.push(Header {
		name: "X-Input".into(),
		value: b"binary".to_vec(),
	});
	request.body = vec![0, 255, 128, 42];
	let response = client.execute(request).await.unwrap();

	assert_eq!(response.status, 422);
	assert_eq!(response.body, [0, 255, 128, 42]);
	assert!(
		response
			.headers
			.iter()
			.any(|header| header.name == "x-reply" && header.value == b"value")
	);
	server.await.unwrap();
}

#[tokio::test]
async fn chunked_body_cannot_bypass_the_size_limit() {
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		stream.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n3\r\nabc\r\n3\r\ndef\r\n0\r\n\r\n").await.unwrap();
	});
	let mut config = Config::new([&origin]).unwrap();
	config.max_body_bytes = 4;
	let result = Client::new(config)
		.unwrap()
		.execute(Request::get(&origin))
		.await;
	assert!(matches!(result, Err(Error::TooLarge)));
	server.await.unwrap();
}

#[tokio::test]
async fn requests_carry_no_more_headers_than_the_bridge() {
	let (_listener, origin) = listener().await;
	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();
	let mut request = Request::get(&origin);
	request.headers = (0..=leptoskit_plugin_http::MAX_HEADERS)
		.map(|index| Header {
			name: format!("x-h{index}"),
			value: b"v".to_vec(),
		})
		.collect();
	// The byte limit allows them all, so only the count refuses them, before
	// anything is sent.
	assert!(matches!(
		client.execute(request).await,
		Err(Error::TooLarge)
	));
}

#[tokio::test]
async fn redirects_are_returned_without_contacting_the_target() {
	let (listener, origin) = listener().await;
	let (forbidden, destination) = self::listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		stream
			.write_all(
				format!(
					"HTTP/1.1 302 Found\r\nLocation: {destination}/private\r\nContent-Length: \
					 0\r\nConnection: close\r\n\r\n"
				)
				.as_bytes(),
			)
			.await
			.unwrap();
	});
	let response = Client::new(Config::new([&origin]).unwrap())
		.unwrap()
		.execute(Request::get(origin))
		.await
		.unwrap();
	assert_eq!(response.status, 302);
	assert!(
		tokio::time::timeout(Duration::from_millis(50), forbidden.accept())
			.await
			.is_err()
	);
	server.await.unwrap();
}

#[tokio::test]
async fn total_timeout_covers_a_stalled_response_body() {
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		stream
			.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nx")
			.await
			.unwrap();
		assert_transport_closed(&mut stream).await;
	});
	let mut config = Config::new([&origin]).unwrap();
	config.timeout = Duration::from_millis(100);
	let result = Client::new(config)
		.unwrap()
		.execute(Request::get(origin))
		.await;
	assert!(matches!(result, Err(Error::Timeout)));
	server.await.unwrap();
}

#[tokio::test]
async fn dropping_in_flight_request_closes_the_response_stream() {
	let (listener, origin) = listener().await;
	let (ready, received) = tokio::sync::oneshot::channel();
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		stream
			.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\nx")
			.await
			.unwrap();
		ready.send(()).unwrap();
		assert_transport_closed(&mut stream).await;
	});
	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();
	let pending = tokio::spawn(async move { client.execute(Request::get(origin)).await });
	received.await.unwrap();
	pending.abort();
	assert!(pending.await.unwrap_err().is_cancelled());

	server.await.unwrap();
}

fn gzip_bytes(input: &[u8]) -> Vec<u8> {
	let mut encoder = GzEncoder::new(Vec::new(), Compression::best());
	encoder.write_all(input).unwrap();
	encoder.finish().unwrap()
}

fn deflate_bytes(input: &[u8]) -> Vec<u8> {
	let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
	encoder.write_all(input).unwrap();
	encoder.finish().unwrap()
}

fn brotli_bytes(input: &[u8]) -> Vec<u8> {
	let mut output = Vec::new();
	{
		let mut writer = CompressorWriter::new(&mut output, 4096, 6, 22);
		writer.write_all(input).unwrap();
		writer.flush().unwrap();
	}
	output
}

fn header_value(head: &[u8], name: &str) -> Option<String> {
	let text = String::from_utf8_lossy(head);
	for line in text.split("\r\n").skip(1) {
		let Some((header_name, value)) = line.split_once(':') else {
			continue;
		};
		if header_name.eq_ignore_ascii_case(name) {
			return Some(value.trim().to_ascii_lowercase());
		}
	}
	None
}

async fn write_http_response(stream: &mut TcpStream, head: &str, body: &[u8]) {
	let mut wire = Vec::with_capacity(head.len() + body.len());
	wire.extend_from_slice(head.as_bytes());
	wire.extend_from_slice(body);
	stream.write_all(&wire).await.unwrap();
}

#[tokio::test]
async fn gzip_response_is_requested_and_decoded_with_headers_stripped() {
	let payload = b"hello compressed world ".repeat(64);
	let compressed = gzip_bytes(&payload);
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		let head = request_head(&mut stream).await;
		let accept = header_value(&head, "accept-encoding").expect("default Accept-Encoding");
		assert!(accept.contains("br"));
		assert!(accept.contains("gzip"));
		assert!(accept.contains("deflate"));
		let len = compressed.len();
		let response_head = format!(
			"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {len}\r\nX-Reply: \
			 ok\r\nConnection: close\r\n\r\n"
		);
		write_http_response(&mut stream, &response_head, &compressed).await;
	});

	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();
	let response = client
		.execute(Request::get(format!("{origin}/gzip")))
		.await
		.unwrap();
	assert_eq!(response.status, 200);
	assert_eq!(response.body, payload);
	assert!(
		response
			.headers
			.iter()
			.any(|header| header.name == "x-reply" && header.value == b"ok")
	);
	assert!(
		!response
			.headers
			.iter()
			.any(|header| header.name.eq_ignore_ascii_case("content-encoding"))
	);
	assert!(
		!response
			.headers
			.iter()
			.any(|header| header.name.eq_ignore_ascii_case("content-length"))
	);
	server.await.unwrap();
}

#[tokio::test]
async fn brotli_response_is_decoded_and_headers_are_stripped() {
	let payload = b"hello brotli world ".repeat(64);
	let compressed = brotli_bytes(&payload);
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		let len = compressed.len();
		let response_head = format!(
			"HTTP/1.1 200 OK\r\nContent-Encoding: br\r\nContent-Length: {len}\r\nX-Reply: \
			 brotli\r\nConnection: close\r\n\r\n"
		);
		write_http_response(&mut stream, &response_head, &compressed).await;
	});

	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();
	let response = client
		.execute(Request::get(format!("{origin}/br")))
		.await
		.unwrap();
	assert_eq!(response.status, 200);
	assert_eq!(response.body, payload);
	assert!(
		response
			.headers
			.iter()
			.any(|header| header.name == "x-reply" && header.value == b"brotli")
	);
	assert!(
		!response
			.headers
			.iter()
			.any(|header| header.name.eq_ignore_ascii_case("content-encoding"))
	);
	assert!(
		!response
			.headers
			.iter()
			.any(|header| header.name.eq_ignore_ascii_case("content-length"))
	);
	server.await.unwrap();
}

#[tokio::test]
async fn deflate_response_is_decoded_and_headers_are_stripped() {
	let payload = b"hello deflate world ".repeat(64);
	let compressed = deflate_bytes(&payload);
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		let len = compressed.len();
		let response_head = format!(
			"HTTP/1.1 200 OK\r\nContent-Encoding: deflate\r\nContent-Length: \
			 {len}\r\nConnection: close\r\n\r\n"
		);
		write_http_response(&mut stream, &response_head, &compressed).await;
	});

	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();
	let response = client
		.execute(Request::get(format!("{origin}/deflate")))
		.await
		.unwrap();
	assert_eq!(response.status, 200);
	assert_eq!(response.body, payload);
	assert!(
		!response
			.headers
			.iter()
			.any(|header| header.name.eq_ignore_ascii_case("content-encoding"))
	);
	assert!(
		!response
			.headers
			.iter()
			.any(|header| header.name.eq_ignore_ascii_case("content-length"))
	);
	server.await.unwrap();
}

#[tokio::test]
async fn gzip_zip_bomb_is_rejected_with_too_large() {
	let compressed = gzip_bytes(&vec![0_u8; 256 * 1024]);
	assert!(
		compressed.len() < 4096,
		"bomb must fit under max_body_bytes on the wire"
	);
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		let len = compressed.len();
		let response_head = format!(
			"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {len}\r\nConnection: \
			 close\r\n\r\n"
		);
		write_http_response(&mut stream, &response_head, &compressed).await;
	});

	let mut config = Config::new([&origin]).unwrap();
	config.max_body_bytes = 4096;
	let result = Client::new(config)
		.unwrap()
		.execute(Request::get(origin))
		.await;
	assert!(matches!(result, Err(Error::TooLarge)));
	server.await.unwrap();
}

#[tokio::test]
async fn brotli_zip_bomb_is_rejected_with_too_large() {
	let compressed = brotli_bytes(&vec![0_u8; 256 * 1024]);
	assert!(
		compressed.len() < 4096,
		"bomb must fit under max_body_bytes on the wire"
	);
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		let len = compressed.len();
		let response_head = format!(
			"HTTP/1.1 200 OK\r\nContent-Encoding: br\r\nContent-Length: {len}\r\nConnection: \
			 close\r\n\r\n"
		);
		write_http_response(&mut stream, &response_head, &compressed).await;
	});

	let mut config = Config::new([&origin]).unwrap();
	config.max_body_bytes = 4096;
	let result = Client::new(config)
		.unwrap()
		.execute(Request::get(origin))
		.await;
	assert!(matches!(result, Err(Error::TooLarge)));
	server.await.unwrap();
}

#[tokio::test]
async fn zero_output_compressed_stream_is_bounded_by_wire_limit() {
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		// Valid gzip header with FCOMMENT set, followed by 2048 comment bytes
		// that emit zero decompressed output while exceeding max_body_bytes + 1024.
		let mut chunk = vec![0x1f, 0x8b, 0x08, 0x10, 0, 0, 0, 0, 0, 0xff];
		chunk.resize(chunk.len() + 2048, b'a');
		let chunk_len = chunk.len();
		let wire = format!(
			"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nTransfer-Encoding: \
			 chunked\r\nConnection: close\r\n\r\n{chunk_len:x}\r\n"
		);
		let mut response = wire.into_bytes();
		response.extend_from_slice(&chunk);
		response.extend_from_slice(b"\r\n0\r\n\r\n");
		let _ = stream.write_all(&response).await;
	});

	let mut config = Config::new([&origin]).unwrap();
	config.max_body_bytes = 64;
	let result = Client::new(config)
		.unwrap()
		.execute(Request::get(origin))
		.await;
	assert!(matches!(result, Err(Error::TooLarge)));
	server.await.unwrap();
}

#[tokio::test]
async fn truncated_gzip_body_is_rejected_with_transport_error() {
	let compressed = gzip_bytes(&b"truncated gzip payload ".repeat(32));
	let truncated = compressed[..compressed.len() - 6].to_vec();
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		let len = truncated.len();
		let response_head = format!(
			"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {len}\r\nConnection: \
			 close\r\n\r\n"
		);
		write_http_response(&mut stream, &response_head, &truncated).await;
	});

	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();
	let result = client.execute(Request::get(origin)).await;
	assert!(matches!(result, Err(Error::Transport(_))));
	server.await.unwrap();
}

#[tokio::test]
async fn truncated_brotli_body_is_rejected_with_transport_error() {
	let payload: Vec<u8> = (0_u8..=255).cycle().take(512).collect();
	let compressed = brotli_bytes(&payload);
	let truncated = compressed[..compressed.len() / 2].to_vec();
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		request_head(&mut stream).await;
		let len = truncated.len();
		let response_head = format!(
			"HTTP/1.1 200 OK\r\nContent-Encoding: br\r\nContent-Length: {len}\r\nConnection: \
			 close\r\n\r\n"
		);
		write_http_response(&mut stream, &response_head, &truncated).await;
	});

	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();
	let result = client.execute(Request::get(origin)).await;
	assert!(matches!(result, Err(Error::Transport(_))));
	server.await.unwrap();
}

#[tokio::test]
async fn head_304_and_empty_gzip_responses_succeed_cleanly() {
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		for response in [
			"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 512\r\nConnection: \
			 close\r\n\r\n",
			"HTTP/1.1 304 Not Modified\r\nContent-Encoding: gzip\r\nContent-Length: \
			 512\r\nConnection: close\r\n\r\n",
			"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: 0\r\nConnection: \
			 close\r\n\r\n",
		] {
			let (mut stream, _) = listener.accept().await.unwrap();
			request_head(&mut stream).await;
			stream.write_all(response.as_bytes()).await.unwrap();
		}
	});

	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();

	let mut head_request = Request::get(&origin);
	head_request.method = Method::Head;
	let head_response = client.execute(head_request).await.unwrap();
	assert_eq!(head_response.status, 200);
	assert!(head_response.body.is_empty());
	assert!(
		head_response
			.headers
			.iter()
			.any(|header| header.name == "content-encoding" && header.value == b"gzip")
	);

	let not_modified = client.execute(Request::get(&origin)).await.unwrap();
	assert_eq!(not_modified.status, 304);
	assert!(not_modified.body.is_empty());
	assert!(
		not_modified
			.headers
			.iter()
			.any(|header| header.name == "content-encoding" && header.value == b"gzip")
	);

	let empty_ok = client.execute(Request::get(&origin)).await.unwrap();
	assert_eq!(empty_ok.status, 200);
	assert!(empty_ok.body.is_empty());

	server.await.unwrap();
}

#[tokio::test]
async fn explicit_accept_encoding_is_forwarded_and_skips_auto_decoding() {
	let raw_gzip = gzip_bytes(b"stay raw bytes");
	let server_gzip = raw_gzip.clone();
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		let (mut stream, _) = listener.accept().await.unwrap();
		let head = request_head(&mut stream).await;
		assert_eq!(
			header_value(&head, "accept-encoding").as_deref(),
			Some("identity")
		);
		stream
			.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nplain")
			.await
			.unwrap();

		let (mut stream, _) = listener.accept().await.unwrap();
		let head = request_head(&mut stream).await;
		assert_eq!(
			header_value(&head, "accept-encoding").as_deref(),
			Some("gzip")
		);
		let len = server_gzip.len();
		let response_head = format!(
			"HTTP/1.1 200 OK\r\nContent-Encoding: gzip\r\nContent-Length: {len}\r\nConnection: \
			 close\r\n\r\n"
		);
		write_http_response(&mut stream, &response_head, &server_gzip).await;
	});

	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();

	let mut identity_request = Request::get(&origin);
	identity_request.headers.push(Header {
		name: "Accept-Encoding".into(),
		value: b"identity".to_vec(),
	});
	let identity_reply = client.execute(identity_request).await.unwrap();
	assert_eq!(identity_reply.body, b"plain");

	let mut gzip_request = Request::get(&origin);
	gzip_request.headers.push(Header {
		name: "accept-encoding".into(),
		value: b"gzip".to_vec(),
	});
	let gzip_reply = client.execute(gzip_request).await.unwrap();
	assert_eq!(gzip_reply.body, raw_gzip);
	assert!(
		gzip_reply
			.headers
			.iter()
			.any(|header| header.name == "content-encoding" && header.value == b"gzip")
	);

	server.await.unwrap();
}

#[tokio::test]
async fn nested_and_unknown_content_encodings_are_rejected() {
	let (listener, origin) = listener().await;
	let server = tokio::spawn(async move {
		for encoding in ["gzip, br", "zstd"] {
			let (mut stream, _) = listener.accept().await.unwrap();
			request_head(&mut stream).await;
			let response = format!(
				"HTTP/1.1 200 OK\r\nContent-Encoding: {encoding}\r\nContent-Length: \
				 3\r\nConnection: close\r\n\r\nabc"
			);
			stream.write_all(response.as_bytes()).await.unwrap();
		}
	});

	let client = Client::new(Config::new([&origin]).unwrap()).unwrap();
	for _ in 0..2 {
		let result = client.execute(Request::get(&origin)).await;
		assert!(matches!(result, Err(Error::Transport(_))));
	}
	server.await.unwrap();
}
