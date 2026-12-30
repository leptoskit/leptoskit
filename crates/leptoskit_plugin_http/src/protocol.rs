//! Version-one binary HTTP request/response frames.
use leptoskit_bridge::Bytes;
use leptoskit_bridge::Error;
use leptoskit_bridge::codec::Decoder;
use leptoskit_bridge::codec::Encoder;

use crate::Header;
pub(crate) use crate::MAX_HEADERS;
use crate::Method;
use crate::Request;
use crate::Response;
pub(crate) const MAX_URL: usize = 4096;

fn headers_out(out: &mut Encoder, headers: &[Header]) -> Result<(), Error> {
	if headers.len() > MAX_HEADERS {
		return Err(Error::TooLarge);
	}

	out.u32(headers.len() as u32);

	for header in headers {
		out.bytes(header.name.as_bytes())?;
		out.bytes(&header.value)?;
	}

	Ok(())
}
fn headers_in(input: &mut Decoder<'_>) -> Result<Vec<Header>, Error> {
	let count = input.u32()? as usize;

	if count > MAX_HEADERS {
		return Err(Error::TooLarge);
	}

	let mut headers = Vec::with_capacity(count);

	for _ in 0..count {
		headers.push(Header {
			name: input.string()?.to_owned(),
			value: input.bytes()?.to_vec(),
		});
	}

	Ok(headers)
}
fn url(input: &mut Decoder<'_>) -> Result<String, Error> {
	let value = input.string()?;

	if value.len() > MAX_URL {
		return Err(Error::TooLarge);
	}

	Ok(value.to_owned())
}

fn encoded_frame_len(url: &str, headers: &[Header], body: &[u8]) -> Result<usize, Error> {
	if url.len() > MAX_URL || headers.len() > MAX_HEADERS || u32::try_from(body.len()).is_err() {
		return Err(Error::TooLarge);
	}

	// Fixed fields: method/status (4) + url len (4) + header count (4) + body len (4).
	let mut total = 16_usize
		.checked_add(url.len())
		.and_then(|size| size.checked_add(body.len()))
		.ok_or(Error::TooLarge)?;

	for header in headers {
		if u32::try_from(header.name.len()).is_err() || u32::try_from(header.value.len()).is_err() {
			return Err(Error::TooLarge);
		}
		total = total
			.checked_add(8)
			.and_then(|size| size.checked_add(header.name.len()))
			.and_then(|size| size.checked_add(header.value.len()))
			.ok_or(Error::TooLarge)?;
	}

	Ok(total)
}

/// Encodes a typed guest request. The host still validates all scopes and
/// limits.
pub fn encode_request(request: &Request) -> Result<Bytes, Error> {
	let capacity = encoded_frame_len(&request.url, &request.headers, &request.body)?;
	let mut out = Encoder::with_capacity(capacity);
	out.u32(match request.method {
		Method::Get => 0,
		Method::Head => 1,
		Method::Post => 2,
		Method::Put => 3,
		Method::Patch => 4,
		Method::Delete => 5,
		Method::Options => 6,
	});

	out.bytes(request.url.as_bytes())?;
	headers_out(&mut out, &request.headers)?;
	out.bytes(&request.body)?;
	Ok(out.finish())
}

/// Strictly decodes a request, rejecting malformed fields and trailing bytes.
pub fn decode_request(bytes: &[u8]) -> Result<Request, Error> {
	let mut input = Decoder::new(bytes);

	let method = match input.u32()? {
		0 => Method::Get,
		1 => Method::Head,
		2 => Method::Post,
		3 => Method::Put,
		4 => Method::Patch,
		5 => Method::Delete,
		6 => Method::Options,
		_ => return Err(Error::InvalidArgument),
	};

	let request = Request {
		method,
		url: url(&mut input)?,
		headers: headers_in(&mut input)?,
		body: input.bytes()?.to_vec(),
	};
	input.finish()?;
	Ok(request)
}

/// Encodes status, visible headers and binary body without a JSON envelope.
pub fn encode_response(response: &Response) -> Result<Bytes, Error> {
	let capacity = encoded_frame_len(&response.url, &response.headers, &response.body)?;
	let mut out = Encoder::with_capacity(capacity);
	out.u32(u32::from(response.status));
	out.bytes(response.url.as_bytes())?;
	headers_out(&mut out, &response.headers)?;
	out.bytes(&response.body)?;
	Ok(out.finish())
}

/// Decodes a completed HTTP response.
pub fn decode_response(bytes: &[u8]) -> Result<Response, Error> {
	let mut input = Decoder::new(bytes);
	let status = u16::try_from(input.u32()?).map_err(|_| Error::InvalidArgument)?;

	if !(100..=599).contains(&status) {
		return Err(Error::InvalidArgument);
	}

	let response = Response {
		status,
		url: url(&mut input)?,
		headers: headers_in(&mut input)?,
		body: input.bytes()?.to_vec(),
	};
	input.finish()?;
	Ok(response)
}

#[cfg(test)]
mod tests {
	use super::*;
	fn request(method: Method) -> Request {
		Request {
			method,
			url: "https://example.test/path".into(),
			headers: vec![Header {
				name: "accept".into(),
				value: b"*/*".to_vec(),
			}],
			body: vec![0, 255],
		}
	}
	#[test]
	fn every_method_roundtrips_and_trailing_bytes_are_rejected() {
		for method in [
			Method::Get,
			Method::Head,
			Method::Post,
			Method::Put,
			Method::Patch,
			Method::Delete,
			Method::Options,
		] {
			let encoded = encode_request(&request(method)).unwrap();
			let decoded = decode_request(&encoded).unwrap();
			assert_eq!(decoded.method, method);
			assert_eq!(decoded.url, "https://example.test/path");
			assert_eq!(decoded.headers, request(method).headers);
			assert_eq!(decoded.body, [0, 255]);
			let mut trailing = encoded.to_vec();
			trailing.push(0);
			assert!(decode_request(&trailing).is_err());
		}
		let mut unknown = encode_request(&request(Method::Get)).unwrap().to_vec();
		unknown[0] = 7;
		assert_eq!(
			decode_request(&unknown).unwrap_err(),
			Error::InvalidArgument
		);
	}
	#[test]
	fn urls_and_header_counts_are_bounded_in_both_directions() {
		let mut long = request(Method::Get);

		long.url = format!("https://example.test/{}", "a".repeat(MAX_URL));
		assert_eq!(encode_request(&long).unwrap_err(), Error::TooLarge);
		let mut crowded = request(Method::Get);
		crowded.headers = vec![crowded.headers[0].clone(); MAX_HEADERS + 1];
		assert_eq!(encode_request(&crowded).unwrap_err(), Error::TooLarge);
		let mut frame = Encoder::default();
		frame.u32(0);
		frame.bytes(long.url.as_bytes()).unwrap();

		assert_eq!(
			decode_request(&frame.finish()).unwrap_err(),
			Error::TooLarge
		);
		let mut frame = Encoder::default();
		frame.u32(0);
		frame.bytes(b"https://example.test").unwrap();
		frame.u32(MAX_HEADERS as u32 + 1);
		assert_eq!(
			decode_request(&frame.finish()).unwrap_err(),
			Error::TooLarge
		);
	}
	#[test]
	fn responses_roundtrip_and_reject_impossible_statuses() {
		let response = Response {
			status: 204,
			url: "https://example.test/final".into(),
			headers: vec![],
			body: vec![],
		};
		let encoded = encode_response(&response).unwrap();

		assert_eq!(decode_response(&encoded).unwrap(), response);

		for status in [99, 600, u32::from(u16::MAX) + 1] {
			let mut invalid = encoded.to_vec();
			invalid[..4].copy_from_slice(&status.to_le_bytes());
			assert_eq!(
				decode_response(&invalid).unwrap_err(),
				Error::InvalidArgument
			);
		}

		let long = Response {
			url: "a".repeat(MAX_URL + 1),
			..response
		};
		assert_eq!(encode_response(&long).unwrap_err(), Error::TooLarge);
	}

	#[test]
	fn encoded_frame_len_matches_actual_encoded_byte_length() {
		let empty_req = Request::get("https://example.test/");
		assert_eq!(
			encoded_frame_len(&empty_req.url, &empty_req.headers, &empty_req.body).unwrap(),
			encode_request(&empty_req).unwrap().len()
		);

		let large_req = Request {
			method: Method::Post,
			url: "https://example.test/upload".into(),
			headers: vec![
				Header {
					name: "content-type".into(),
					value: b"application/octet-stream".to_vec(),
				},
				Header {
					name: "x-trace-id".into(),
					value: b"abc123".to_vec(),
				},
			],
			body: vec![0xab; 256 * 1024],
		};
		let encoded_req = encode_request(&large_req).unwrap();
		assert_eq!(
			encoded_frame_len(&large_req.url, &large_req.headers, &large_req.body).unwrap(),
			encoded_req.len()
		);
		assert_eq!(decode_request(&encoded_req).unwrap().body.len(), 256 * 1024);

		let large_resp = Response {
			status: 200,
			url: large_req.url,
			headers: large_req.headers,
			body: large_req.body,
		};
		let encoded_resp = encode_response(&large_resp).unwrap();
		assert_eq!(
			encoded_frame_len(&large_resp.url, &large_resp.headers, &large_resp.body).unwrap(),
			encoded_resp.len()
		);
		assert_eq!(decode_response(&encoded_resp).unwrap(), large_resp);
	}
}
