use std::error::Error as _;
use std::fmt;
use std::io;
use std::io::Write;
use std::net::ToSocketAddrs as _;
use std::sync::Arc;

use brotli::DecompressorWriter;
use flate2::write::GzDecoder;
use flate2::write::ZlibDecoder;

use super::*;

const BROTLI_BUFFER_BYTES: usize = 4096;
const COMPRESSED_WIRE_OVERHEAD: usize = 1024;
const MAX_PREALLOC_BYTES: usize = 1024 * 1024;
const DECOMPRESS_SLICE_BYTES: usize = 8 * 1024;
const DECOMPRESS_YIELD_BYTES: usize = 32 * 1024;

#[derive(Debug)]
struct Resolver {
	jobs: Arc<tokio::sync::Semaphore>,
}

#[derive(Debug, thiserror::Error)]
#[error("HTTP resolver capacity exhausted")]
struct ResolverBusy;

impl reqwest::dns::Resolve for Resolver {
	fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
		let permit = Arc::clone(&self.jobs).try_acquire_owned();
		Box::pin(async move {
			let permit = permit.map_err(|_| ResolverBusy)?;
			let addresses = tokio::task::spawn_blocking(move || {
				// Cancelling a queued blocking task does not immediately remove
				// its allocation from Tokio's queue. Keep admission inside the
				// closure until the OS resolver actually finishes.
				let _permit = permit;
				(name.as_str(), 0).to_socket_addrs()
			})
			.await??;
			Ok(Box::new(addresses) as reqwest::dns::Addrs)
		})
	}
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ContentEncoding {
	Plain,
	Gzip,
	Deflate,
	Brotli,
}

#[derive(Debug)]
struct BodyLimitExceeded;

impl fmt::Display for BodyLimitExceeded {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.write_str("decompressed response body exceeded size limit")
	}
}

impl std::error::Error for BodyLimitExceeded {}

struct BoundedWriter {
	buf: Vec<u8>,
	limit: usize,
}

impl BoundedWriter {
	fn with_capacity(limit: usize, capacity: usize) -> Self {
		Self {
			buf: Vec::with_capacity(capacity.min(limit)),
			limit,
		}
	}

	fn into_bytes(self) -> Vec<u8> {
		self.buf
	}
}

fn body_initial_capacity(content_length: Option<u64>, max_body_bytes: usize) -> usize {
	let cap = max_body_bytes.min(MAX_PREALLOC_BYTES);
	match content_length {
		Some(size) => usize::try_from(size).map_or(cap, |size| size.min(cap)),
		None => 0,
	}
}

impl Write for BoundedWriter {
	fn write(&mut self, chunk: &[u8]) -> io::Result<usize> {
		if chunk.len() > self.limit.saturating_sub(self.buf.len()) {
			return Err(io::Error::other(BodyLimitExceeded));
		}
		self.buf.extend_from_slice(chunk);
		Ok(chunk.len())
	}

	fn flush(&mut self) -> io::Result<()> {
		Ok(())
	}
}

enum ResponseDecoder {
	Plain(Vec<u8>),
	Gzip(Box<GzDecoder<BoundedWriter>>),
	Deflate(Box<ZlibDecoder<BoundedWriter>>),
	Brotli(Box<DecompressorWriter<BoundedWriter>>),
}

impl ResponseDecoder {
	fn new(encoding: ContentEncoding, limit: usize, initial_capacity: usize) -> Self {
		let capacity = initial_capacity.min(limit);
		match encoding {
			ContentEncoding::Plain => Self::Plain(Vec::with_capacity(capacity)),
			ContentEncoding::Gzip => Self::Gzip(Box::new(GzDecoder::new(
				BoundedWriter::with_capacity(limit, capacity),
			))),
			ContentEncoding::Deflate => Self::Deflate(Box::new(ZlibDecoder::new(
				BoundedWriter::with_capacity(limit, capacity),
			))),
			ContentEncoding::Brotli => Self::Brotli(Box::new(DecompressorWriter::new(
				BoundedWriter::with_capacity(limit, capacity),
				BROTLI_BUFFER_BYTES,
			))),
		}
	}

	fn decoded_len(&self) -> usize {
		match self {
			Self::Plain(body) => body.len(),
			Self::Gzip(decoder) => decoder.get_ref().buf.len(),
			Self::Deflate(decoder) => decoder.get_ref().buf.len(),
			Self::Brotli(decoder) => decoder.get_ref().buf.len(),
		}
	}

	fn write_chunk(&mut self, chunk: &[u8], limit: usize) -> Result<(), Error> {
		match self {
			Self::Plain(body) => append_body(body, chunk, limit),
			Self::Gzip(decoder) => write_decoder(decoder.as_mut(), chunk),
			Self::Deflate(decoder) => write_decoder(decoder.as_mut(), chunk),
			Self::Brotli(decoder) => write_decoder(decoder.as_mut(), chunk),
		}
	}

	fn finish(self) -> Result<Vec<u8>, Error> {
		match self {
			Self::Plain(body) => Ok(body),
			Self::Gzip(decoder) => (*decoder)
				.finish()
				.map(BoundedWriter::into_bytes)
				.map_err(|error| decode_error(&error)),
			Self::Deflate(decoder) => (*decoder)
				.finish()
				.map(BoundedWriter::into_bytes)
				.map_err(|error| decode_error(&error)),
			Self::Brotli(mut decoder) => {
				decoder.close().map_err(|error| decode_error(&error))?;
				let writer = (*decoder)
					.into_inner()
					.map_err(|_| Error::Transport("truncated or corrupt brotli response".into()))?;
				Ok(writer.into_bytes())
			}
		}
	}
}

/// Reusable pooled native client. Construct and call within a Tokio runtime.
/// Dropping an execute future stops reading and releases its in-flight request.
#[derive(Debug, Clone)]
pub struct Client {
	transport: reqwest::Client,
	config: Config,
}
impl Client {
	/// Builds a scoped client with TLS certificate validation, no automatic
	/// redirects, no ambient proxy, and no cookie jar. Unless the caller
	/// supplies an explicit `Accept-Encoding` header, native requests advertise
	/// `Accept-Encoding: br, gzip, deflate` and decode `br`, `gzip`/`x-gzip`, and
	/// `deflate` responses incrementally within `max_body_bytes`.
	pub fn new(config: Config) -> Result<Self, Error> {
		config.validate()?;
		let transport = reqwest::Client::builder()
			.redirect(reqwest::redirect::Policy::none())
			.no_proxy()
			// This client decodes responses itself, within its limits. Another
			// crate in the app can turn on reqwest's own decoding, which would
			// then happen first and skip them.
			.no_gzip()
			.no_brotli()
			.no_deflate()
			.no_zstd()
			.timeout(config.timeout)
			.dns_resolver(Arc::new(Resolver {
				jobs: Arc::new(tokio::sync::Semaphore::new(4)),
			}))
			.build()
			.map_err(transport_error)?;
		Ok(Self { transport, config })
	}

	/// Executes one bounded request. HTTP 4xx/5xx statuses are returned
	/// normally.
	pub async fn execute(&self, request: Request) -> Result<Response, Error> {
		let url = self.config.request_url(&request)?;
		let request_method = request.method;
		let method = reqwest::Method::from_bytes(request_method.as_str().as_bytes())
			.map_err(|_| Error::Invalid("unsupported method".into()))?;
		let auto_decode = !request
			.headers
			.iter()
			.any(|header| header.name.eq_ignore_ascii_case("accept-encoding"));
		let mut builder = self.transport.request(method, url).body(request.body);

		if auto_decode {
			builder = builder.header(
				reqwest::header::ACCEPT_ENCODING,
				reqwest::header::HeaderValue::from_static("br, gzip, deflate"),
			);
		}

		for header in request.headers {
			let name = reqwest::header::HeaderName::from_bytes(header.name.as_bytes())
				.map_err(|_| Error::Invalid("invalid header name".into()))?;
			let value = reqwest::header::HeaderValue::from_bytes(&header.value)
				.map_err(|_| Error::Invalid("invalid header value".into()))?;
			builder = builder.header(name, value);
		}

		let mut response = builder.send().await.map_err(transport_error)?;
		let status = response.status().as_u16();
		let final_url = response.url().to_string();
		let mut headers = read_headers(&response, self.config.max_header_bytes)?;
		let should_decode =
			auto_decode && request_method != Method::Head && !matches!(status, 204 | 304);
		let encoding = if should_decode {
			parse_content_encoding(&headers)?
		} else {
			ContentEncoding::Plain
		};

		let body = read_body(&mut response, encoding, self.config.max_body_bytes).await?;

		if encoding != ContentEncoding::Plain {
			headers.retain(|header| {
				!header.name.eq_ignore_ascii_case("content-encoding")
					&& !header.name.eq_ignore_ascii_case("content-length")
			});
		}

		Ok(Response {
			status,
			url: final_url,
			headers,
			body,
		})
	}
}

fn read_headers(
	response: &reqwest::Response,
	max_header_bytes: usize,
) -> Result<Vec<Header>, Error> {
	let mut headers = Vec::with_capacity(response.headers().len().min(MAX_HEADERS));
	let mut header_bytes = 0_usize;

	for (name, value) in response.headers() {
		header_bytes = header_bytes
			.checked_add(name.as_str().len())
			.and_then(|size| size.checked_add(value.as_bytes().len()))
			.ok_or(Error::TooLarge)?;

		if header_bytes > max_header_bytes || headers.len() == MAX_HEADERS {
			return Err(Error::TooLarge);
		}

		headers.push(Header {
			name: name.to_string(),
			value: value.as_bytes().to_vec(),
		});
	}

	Ok(headers)
}

async fn read_body(
	response: &mut reqwest::Response,
	encoding: ContentEncoding,
	max_body_bytes: usize,
) -> Result<Vec<u8>, Error> {
	let wire_limit = match encoding {
		ContentEncoding::Plain => max_body_bytes,
		ContentEncoding::Gzip | ContentEncoding::Deflate | ContentEncoding::Brotli => {
			max_body_bytes.saturating_add(COMPRESSED_WIRE_OVERHEAD)
		}
	};

	let content_length = response.content_length();
	if content_length.is_some_and(|size| size > wire_limit as u64) {
		return Err(Error::TooLarge);
	}

	let initial_capacity = body_initial_capacity(content_length, max_body_bytes);
	let mut wire_bytes = 0_usize;
	let mut work_since_yield = 0_usize;
	let mut decoder: Option<ResponseDecoder> = None;

	while let Some(chunk) = response.chunk().await.map_err(transport_error)? {
		if chunk.is_empty() {
			continue;
		}
		if chunk.len() > wire_limit.saturating_sub(wire_bytes) {
			return Err(Error::TooLarge);
		}
		wire_bytes += chunk.len();
		let active = decoder.get_or_insert_with(|| {
			ResponseDecoder::new(encoding, max_body_bytes, initial_capacity)
		});
		if encoding == ContentEncoding::Plain {
			active.write_chunk(&chunk, max_body_bytes)?;
		} else {
			decode_compressed_chunk(active, &chunk, max_body_bytes, &mut work_since_yield).await?;
		}
	}

	match decoder {
		Some(decoder) => decoder.finish(),
		None => Ok(Vec::new()),
	}
}

async fn decode_compressed_chunk(
	decoder: &mut ResponseDecoder,
	chunk: &[u8],
	max_body_bytes: usize,
	work_since_yield: &mut usize,
) -> Result<(), Error> {
	for slice in chunk.chunks(DECOMPRESS_SLICE_BYTES) {
		let before = decoder.decoded_len();
		decoder.write_chunk(slice, max_body_bytes)?;
		let produced = decoder.decoded_len().saturating_sub(before);
		*work_since_yield = work_since_yield
			.saturating_add(produced)
			.saturating_add(slice.len());
		if *work_since_yield >= DECOMPRESS_YIELD_BYTES {
			*work_since_yield = 0;
			tokio::task::yield_now().await;
		} else {
			tokio::task::coop::consume_budget().await;
		}
	}

	Ok(())
}

fn parse_content_encoding(headers: &[Header]) -> Result<ContentEncoding, Error> {
	let mut resolved = ContentEncoding::Plain;

	for header in headers {
		if !header.name.eq_ignore_ascii_case("content-encoding") {
			continue;
		}
		let raw = std::str::from_utf8(&header.value)
			.map_err(|_| Error::Transport("invalid Content-Encoding header".into()))?;

		for token in raw.split(',') {
			let token = token.trim();
			if token.is_empty() || token.eq_ignore_ascii_case("identity") {
				continue;
			}
			let next = parse_encoding_token(token)?;
			if resolved != ContentEncoding::Plain {
				return Err(Error::Transport(
					"multiple Content-Encoding stages are unsupported".into(),
				));
			}
			resolved = next;
		}
	}

	Ok(resolved)
}

fn parse_encoding_token(token: &str) -> Result<ContentEncoding, Error> {
	if token.eq_ignore_ascii_case("gzip") || token.eq_ignore_ascii_case("x-gzip") {
		Ok(ContentEncoding::Gzip)
	} else if token.eq_ignore_ascii_case("deflate") {
		Ok(ContentEncoding::Deflate)
	} else if token.eq_ignore_ascii_case("br") {
		Ok(ContentEncoding::Brotli)
	} else {
		Err(Error::Transport(format!(
			"unsupported Content-Encoding: {token}"
		)))
	}
}

fn write_decoder(writer: &mut impl Write, chunk: &[u8]) -> Result<(), Error> {
	writer
		.write_all(chunk)
		.map_err(|error| decode_error(&error))
}

fn decode_error(error: &io::Error) -> Error {
	if let Some(inner) = error.get_ref()
		&& inner.is::<BodyLimitExceeded>()
	{
		Error::TooLarge
	} else {
		Error::Transport(format!("response decompression failed: {error}"))
	}
}

fn transport_error(error: reqwest::Error) -> Error {
	let mut source = error.source();

	while let Some(cause) = source {
		if cause.is::<ResolverBusy>() {
			return Error::Backpressure;
		}

		source = cause.source();
	}

	if error.is_timeout() {
		Error::Timeout
	} else {
		Error::Transport(error.without_url().to_string())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn encoding_header(value: &[u8]) -> Header {
		Header {
			name: "content-encoding".into(),
			value: value.to_vec(),
		}
	}

	#[test]
	fn content_encoding_parser_accepts_single_known_and_rejects_nested_or_unknown() {
		assert_eq!(parse_content_encoding(&[]).unwrap(), ContentEncoding::Plain);
		assert_eq!(
			parse_content_encoding(&[encoding_header(b" , identity , ")]).unwrap(),
			ContentEncoding::Plain
		);
		assert_eq!(
			parse_content_encoding(&[encoding_header(b"  GZip ")]).unwrap(),
			ContentEncoding::Gzip
		);
		assert_eq!(
			parse_content_encoding(&[encoding_header(b"identity, x-gzip")]).unwrap(),
			ContentEncoding::Gzip
		);
		assert_eq!(
			parse_content_encoding(&[encoding_header(b"Deflate")]).unwrap(),
			ContentEncoding::Deflate
		);
		assert_eq!(
			parse_content_encoding(&[encoding_header(b"BR")]).unwrap(),
			ContentEncoding::Brotli
		);

		for rejected in [
			vec![encoding_header(b"gzip, br")],
			vec![encoding_header(b"gzip"), encoding_header(b"deflate")],
			vec![encoding_header(b"zstd")],
			vec![encoding_header(b"\xff")],
		] {
			assert!(matches!(
				parse_content_encoding(&rejected),
				Err(Error::Transport(_))
			));
		}
	}

	#[test]
	fn bounded_writer_enforces_exact_limit_and_translates_sentinel() {
		let mut writer = BoundedWriter::with_capacity(4, 0);
		writer.write_all(b"ab").unwrap();
		writer.write_all(b"cd").unwrap();
		let overflow = writer.write(b"e").unwrap_err();
		assert!(matches!(decode_error(&overflow), Error::TooLarge));
		assert_eq!(writer.into_bytes(), b"abcd");

		let other = io::Error::new(io::ErrorKind::InvalidData, "corrupt");
		assert!(matches!(decode_error(&other), Error::Transport(_)));
	}

	#[test]
	fn body_initial_capacity_caps_spoofed_and_oversized_hints() {
		assert_eq!(body_initial_capacity(None, 4 * 1024 * 1024), 0);
		assert_eq!(body_initial_capacity(Some(0), 4 * 1024 * 1024), 0);
		assert_eq!(body_initial_capacity(Some(512), 4 * 1024 * 1024), 512);
		assert_eq!(
			body_initial_capacity(Some(4 * 1024 * 1024), 4 * 1024 * 1024),
			MAX_PREALLOC_BYTES
		);
		assert_eq!(body_initial_capacity(Some(10 * 1024 * 1024), 4096), 4096);
		assert_eq!(
			body_initial_capacity(Some(u64::MAX), 4 * 1024 * 1024),
			MAX_PREALLOC_BYTES
		);

		let writer = BoundedWriter::with_capacity(8, 1024);
		assert!(writer.buf.capacity() >= 8 && writer.buf.capacity() < 1024);

		let ResponseDecoder::Plain(plain) =
			ResponseDecoder::new(ContentEncoding::Plain, 4096, 1024)
		else {
			panic!("expected plain decoder");
		};
		assert!(plain.capacity() >= 1024);

		let ResponseDecoder::Gzip(gzip) = ResponseDecoder::new(ContentEncoding::Gzip, 4096, 1024)
		else {
			panic!("expected gzip decoder");
		};
		assert!(gzip.get_ref().buf.capacity() >= 1024);
	}

	#[tokio::test]
	async fn compressed_chunk_decoding_yields_cooperatively_and_enforces_byte_cap() {
		use std::sync::atomic::AtomicBool;
		use std::sync::atomic::Ordering;

		use flate2::Compression;
		use flate2::write::GzEncoder;

		let payload: Vec<u8> = (0_usize..96 * 1024)
			.map(|index| ((index * 31 + 17) & 0xff) as u8)
			.collect();
		let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
		encoder.write_all(&payload).unwrap();
		let compressed = encoder.finish().unwrap();

		let peer_ran = Arc::new(AtomicBool::new(false));
		let peer_flag = Arc::clone(&peer_ran);
		let peer = tokio::spawn(async move {
			peer_flag.store(true, Ordering::SeqCst);
		});

		let mut decoder = ResponseDecoder::new(ContentEncoding::Gzip, payload.len(), 0);
		let mut work_since_yield = 0;
		decode_compressed_chunk(
			&mut decoder,
			&compressed,
			payload.len(),
			&mut work_since_yield,
		)
		.await
		.unwrap();
		assert!(
			peer_ran.load(Ordering::SeqCst),
			"compressed decoding should yield to peer tasks after exceeding DECOMPRESS_YIELD_BYTES"
		);
		peer.await.unwrap();
		assert_eq!(decoder.finish().unwrap(), payload);

		let mut capped = ResponseDecoder::new(ContentEncoding::Gzip, 4096, 0);
		let mut capped_work = 0;
		let err = decode_compressed_chunk(&mut capped, &compressed, 4096, &mut capped_work)
			.await
			.unwrap_err();
		assert!(matches!(err, Error::TooLarge));
	}
}
