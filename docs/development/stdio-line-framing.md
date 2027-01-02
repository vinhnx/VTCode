# Bounded subprocess line framing

`vtcode-commons::line_framing::read_bounded_line` is the shared byte reader for
subprocess streams: the JSON-RPC transport (`vtcode_commons::stdio_transport`,
used by ACP, Copilot, and the Codex app-server) and the headers of the Copilot
server client. It retains at most the supplied byte cap, reuses the caller's
buffer, and consumes the rest of an oversized physical line through LF or EOF
before returning. A truncated frame cannot leave its suffix at the start of the
next frame.

LF is dropped and not counted against the cap. CR is content: `abc\r\n` with a
three-byte cap is truncated. JSON decoding and diagnostic sanitization remain
caller responsibilities.

`None` means EOF without a physical line. `Some(false)` means a complete or
unterminated final line fit within the cap; `Some(true)` means retained content
was truncated. A zero cap still consumes a line, and an empty LF-only line is
returned. The cap operates on bytes and may retain a
partial UTF-8 character; this helper does not decode text.

Read errors propagate unchanged. The helper is not cancellation-safe: an error
or dropped read future can leave the stream between frame boundaries. Existing
transport reader tasks terminate on read errors; callers must not restart a
fresh read on that stream and assume alignment. Pending-call cleanup, JSON-RPC
IDs, write-queue backpressure, child teardown, and protocol errors stay in the
transport.

## Verification

```bash
cargo nextest run --locked -p vtcode-commons -p vtcode-llm --features vtcode-llm/copilot -E 'test(line_framing::tests) | test(stdio_transport::tests) | test(copilot::acp_client)'
```

The framing tests compare against an independent complete-input oracle across
byte caps and buffered chunk sizes. Focused cases cover CRLF, empty lines, zero
caps, oversized lines, EOF, non-ASCII bytes, buffer reuse, and partial-read
errors. The transport tests cover reply matching, timeout, EOF, notification
routing, and a full write queue.
