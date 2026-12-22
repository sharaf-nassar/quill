---
lat:
  require-code-mention: true
---
# Context HTTP API tests

These tests pin the local context API's network boundary, shared-store parity, execution policy, and pi telemetry compatibility.

## Loopback listener and mount gate

The context router is absent when its consumer setting is off and accepts connections only through a `127.0.0.1` listener when enabled.

## Authentication and size bounds

Every context request needs the shared secret, oversized bodies fail before handlers run, and serialized responses have a fixed ceiling.

## Fetch address boundary

Remote fetches reject non-global IPv4 and IPv6 destinations, including IPv4-mapped IPv6, before opening a connection. HTTP(S) URLs with credentials are rejected.

## Pinned fetch resolution

Each hostname request connects only to its validated address set while retaining the original hostname for HTTP and TLS identity.

Each redirect repeats validation and DNS pinning without using ambient proxies. The Rust context fetch uses one 30-second deadline for DNS, connection, redirects, and bounded body reads; deadline expiry returns HTTP 504 before indexing. The Pi extension allows 35 seconds for its complete request, including local persistence.

Text media types are matched case-insensitively without MIME parameters. JSON and `+json`, HTML/XHTML, and Markdown keep distinct chunk types; missing `Content-Type` defaults to plain text. Declared binary media or a non-identity `Content-Encoding` fails before indexing. The retained body is decoded as UTF-8, and HTML is retained as text markup.

References: [reqwest request timeout scope](https://docs.rs/reqwest/0.13.3/reqwest/struct.RequestBuilder.html#method.timeout) and [HTTP Content-Type](https://developer.mozilla.org/en-US/docs/Web/HTTP/Reference/Headers/Content-Type).

## Execute permission scope and cap

Execute returns 403 while context preservation is off, rejects working directories outside configured roots, and caps captured output when enabled.

## Shared-store Python parity

Rust and the existing Python tools return identical search, source, and stats references while reading and writing one WAL-mode SQLite store.

## Pi context savings ingestion

Context-savings batch validation admits provider `pi` without changing the event vocabulary or numeric bounds.

Authenticated Pi fetch, execute, search, and source calls record successful bounded responses when the server's context telemetry setting is on and both `X-Quill-Pi-Session` and `X-Quill-Pi-Host` are present and valid. Events include the bounded session and short hostname, operation, numeric refs, and byte counts. They never include commands, paths, URLs, labels, queries, or content. The HTTP response is independent of best-effort persistence; a stored event emits `context-savings-updated`.

Estimates use `ceil(bytes / 4)` and count the compact JSON response bytes as returned. New sources contribute indexed bytes; fetch cache hits, source reads, and routing calls add no preservation. Searches and unindexed executions count as routing, source reads count as retrieval, and inventory lookups do not claim savings against unread source content. Failed requests, missing sources, and responses rejected by the HTTP size limit do not emit.
