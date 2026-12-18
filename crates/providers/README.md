# forge-providers

Implements the unchanged `forge_core` contract: `generate`, `list_models`, and
`test_connection`, plus synchronous `validate_profile(&Provider, &Secrets)` for
pre-save validation. `validate_profile` builds no HTTP client, performs no DNS
lookups, and makes no network requests. Network operations require a Tokio runtime.
Only `generate` emits incremental
callbacks; the returned value is always the full, final text, never another delta.
Nonstreaming generation does not emit callbacks. Cancelling drops the active
request/body; emitted partial text is not a successful final result.

## Protocols

| Protocol | Default generation route | Completion condition |
|---|---|---|
| Chat | `chat/completions` | JSON `stop`; SSE `[DONE]`, with non-success finish reasons rejected |
| Responses | `responses` | `status=completed` / `response.completed` |
| Claude | `messages` | `end_turn` or `stop_sequence`; SSE additionally requires `message_stop` |
| Gemini | `models/{model}:generateContent` | `finishReason=STOP` |

Gemini streaming switches to `streamGenerateContent?alt=sse`. Text parts marked
as thoughts/reasoning are not emitted. All four protocols reject token limits,
blocked content, unsupported tool calls, malformed bodies, empty results, and
unexpected EOF without a terminal event. SSE is framed as bytes before UTF-8
decoding, supports BOM, comments, multiline data, CR/LF/CRLF, and split Unicode.
The Responses final snapshot is reconciled rather than emitted twice.

## URL and credential rules

- Empty base selects the protocol's official HTTPS API. Missing scheme defaults
  to HTTPS. HTTP is restricted to literal loopback IPs or `localhost` (pinned to
  `127.0.0.1`); private LAN addresses are not a testing exception.
- Empty API prefix adds `v1` (`v1beta` for Gemini). Existing version/proxy prefixes
  are preserved. A complete standard generation URL is also accepted.
- Custom relative paths append to the API prefix, deduplicating overlapping
  segments: `/proxy/v1` + `/v1/custom` becomes `/proxy/v1/custom`. Absolute custom
  URLs must have the same scheme, hostname, and effective port as the base.
- Custom query parameters are preserved. Base queries, fragments, URL user-info,
  traversal/backslash paths, and credential query fields are rejected. `{model}`
  is an escaped path-segment placeholder. Gemini model IDs cannot contain paths
  except for the optional `models/` prefix.
- No redirects, cookies, implicit system proxies, or credentials in query strings.
  TLS uses reqwest's rustls backend with certificate validation and TLS >= 1.2.
- `auto`: Bearer for Chat/Responses, `x-api-key` for Claude, `x-goog-api-key` for
  Gemini. Explicit `bearer` or a custom header name is supported. Nonempty keys
  override the same custom header. Extra headers are write-only and sensitive;
  routing/hop-by-hop/proxy headers and duplicate case-insensitive names are rejected.
- Errors contain fixed Chinese descriptions and optionally an HTTP status number,
  never reqwest diagnostics, raw provider bodies, URLs, keys, or header values.
- Pre-save validation also rejects the actual key in any raw/decoded URL field,
  validates all configured model IDs, and checks timeout (1–3600 seconds), output
  token limit (1–1048576), model count, URL lengths and port. An empty selected
  model is permitted for initial discovery; generation still requires a model.

Model discovery uses the API-prefix `/models`, independent of the custom
generation route. Results preserve server order, strip Gemini's `models/` prefix,
filter non-generation Gemini models, deduplicate, paginate, and then append unique
configured/selected models. Configured values never hide a failed remote request.
Connection testing sends a short nonstreaming request through the actual custom
generation route; an output token limit is acceptable for this tiny probe only.

The default timeout is 90 seconds, with valid values from 1 to 3600 seconds and
a 15-second connect timeout. JSON/output is bounded to 8 MiB, single SSE events to
1 MiB, and discovery to 20 pages / 10,000 remote models.

## Isolated verification

```powershell
cargo test --manifest-path crates/providers/.verification/Cargo.toml --lib --locked
cargo fmt --manifest-path crates/providers/.verification/Cargo.toml -- --check
cargo clippy --manifest-path crates/providers/.verification/Cargo.toml --lib --tests --locked -- -D warnings
```

The verification manifest compiles the **same** `src/lib.rs` against the actual
`../core` crate while keeping lockfile and build artifacts inside this directory.
It does not build or format other workspace packages. Its dependencies mirror the
package manifest with workspace values expanded. Tests use local loopback fixture
servers; no real API keys or external model services are needed.

If concurrent agents hold the global Cargo cache lock, first run
`python crates/providers/.verification/prepare_vendor.py`, then set `CARGO_HOME`
to `crates/providers/.verification/cargo-home` (absolute path). The helper verifies
cached crate archives against this package's lockfile and extracts only to the
ignored package-local vendor directory. Verification then supports `--offline`.
