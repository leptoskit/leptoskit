#!/usr/bin/env bash
# Benign HTTP fixture that actually consumes the declared listen contract.
#
# No compilation, containers, database or subprocess execution. Port zero is
# permitted only for local tests; release contracts require an explicit port.

set -euo pipefail

exec node -e '
	const http = require("node:http");
	const address = process.env.LEPTOS_SITE_ADDR || "";
	const idx = address.lastIndexOf(":");
	if (idx <= 0) {
		throw new Error("missing LEPTOS_SITE_ADDR");
	}
	const host = address.slice(0, idx);
	const port = Number(address.slice(idx + 1));
	if (host !== "127.0.0.1" || !Number.isInteger(port) || port < 0 || port > 65535) {
		throw new Error("fixture only accepts loopback");
	}
	const server = http.createServer((req, res) => {
		const code = (req.url === "/healthz" || req.url === "/readyz" || req.url === "/") ? 200 : 404;
		res.writeHead(code, { "Content-Length": "20", "Connection": "close" });
		res.end("benign fixture ready");
	});
	server.listen(port, host, () => {
		process.stdout.write(String(server.address().port) + "\n");
	});
'
