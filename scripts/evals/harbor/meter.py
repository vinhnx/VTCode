"""Local model proxy for benchmark runs: holds the API key, fixes the effort, and enforces a spending cap.

Leaderboard Lite sends every harness through a similar meter, which also sets the reasoning effort. Keeping the key here
means a benchmark container only ever sees a token that this process accepts.
"""

from __future__ import annotations

import hmac
import json
import threading
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from datetime import UTC, datetime
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any

UPSTREAM = "https://api.deepseek.com/chat/completions"
# Off-peak USD per million tokens, read from api-docs.deepseek.com on 2026-12-30. Peak hours cost twice as much.
PRICE = {"input": 0.15, "cached": 0.003, "output": 0.6}
PEAK_HOURS_UTC = (range(1, 4), range(6, 10))


def is_peak(now: datetime) -> bool:
    """Peak pricing: working-day hours in UTC. Chinese public holidays are counted as peak, which overstates cost."""
    return now.weekday() < 5 and any(now.hour in hours for hours in PEAK_HOURS_UTC)


def cost_usd(usage: dict[str, Any], now: datetime) -> float:
    prompt = usage.get("prompt_tokens") or 0
    details = usage.get("prompt_tokens_details") or {}
    cached = min(usage.get("prompt_cache_hit_tokens") or details.get("cached_tokens") or 0, prompt)
    output = usage.get("completion_tokens") or 0
    total = (prompt - cached) * PRICE["input"] + cached * PRICE["cached"] + output * PRICE["output"]
    return total * (2 if is_peak(now) else 1) / 1_000_000


@dataclass
class Ledger:
    """Spending so far. A request is refused once `cap_usd` is reached.

    With a `path`, each call is written there at once, so a run that is interrupted still counts toward the cap.
    """

    cap_usd: float
    spent_usd: float = 0.0
    calls: list[dict[str, Any]] = field(default_factory=list)
    path: Path | None = None
    lock: threading.Lock = field(default_factory=threading.Lock)

    @classmethod
    def open(cls, path: Path, cap_usd: float) -> Ledger:
        """Continue the spending recorded in `path`."""
        spent = 0.0
        text = path.read_text() if path.exists() else ""
        for line in text.splitlines():
            try:
                spent += json.loads(line)["cost_usd"]
            except ValueError:
                continue  # A killed run can leave a partial last line.
        if text and not text.endswith("\n"):
            with path.open("a") as handle:
                handle.write("\n")
        return cls(cap_usd=cap_usd, spent_usd=spent, path=path)

    def exhausted(self) -> bool:
        with self.lock:
            return self.spent_usd >= self.cap_usd

    def record(self, usage: dict[str, Any], estimated: bool) -> None:
        now = datetime.now(UTC)
        cost = cost_usd(usage, now)
        with self.lock:
            self.spent_usd += cost
            call = {"at": now.isoformat(), "cost_usd": cost, "estimated": estimated, "usage": usage}
            self.calls.append(call)
            if self.path is not None:
                with self.path.open("a") as handle:
                    handle.write(json.dumps(call) + "\n")


def prepare_request(raw: bytes, model: str, effort: str) -> dict[str, Any]:
    body = json.loads(raw)
    body["model"] = model
    body["reasoning_effort"] = effort
    if body.get("stream"):
        body["stream_options"] = {"include_usage": True}
    return body


def usage_from_line(line: bytes) -> dict[str, Any] | None:
    """Usage from one server-sent event line, or from a whole JSON response."""
    text = line.strip().removeprefix(b"data:").strip()
    if b'"usage"' not in text:
        return None
    try:
        usage = json.loads(text).get("usage")
    except (ValueError, AttributeError):
        return None
    return usage if isinstance(usage, dict) else None


def serve(ledger: Ledger, api_key: str, token: str, model: str, effort: str) -> ThreadingHTTPServer:
    """Start the proxy on a free loopback port and return the running server."""

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, format: str, *args: object) -> None:
            return

        def refuse(self, status: int, message: str) -> None:
            payload = json.dumps({"error": {"message": message}}).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

        def do_POST(self) -> None:
            if not hmac.compare_digest(self.headers.get("Authorization", ""), f"Bearer {token}"):
                return self.refuse(401, "unknown token")
            if not self.path.endswith("/chat/completions"):
                return self.refuse(404, "only chat completions are served")
            if ledger.exhausted():
                return self.refuse(402, "benchmark spending cap reached")
            raw = self.rfile.read(int(self.headers.get("Content-Length", "0")))
            try:
                body = prepare_request(raw, model, effort)
            except (ValueError, TypeError):
                return self.refuse(400, "request body is not a JSON object")
            request = urllib.request.Request(
                UPSTREAM,
                data=json.dumps(body).encode(),
                headers={"Authorization": f"Bearer {api_key}", "Content-Type": "application/json"},
            )
            try:
                upstream = urllib.request.urlopen(request, timeout=600)
            except urllib.error.HTTPError as error:
                return self.refuse(error.code, error.read(2000).decode(errors="replace"))
            except OSError as error:
                return self.refuse(502, f"upstream unreachable: {error}")
            self.relay(upstream, len(raw))

        def relay(self, upstream: Any, request_bytes: int) -> None:
            usage = None
            received = 0
            try:
                with upstream:
                    self.send_response(upstream.status)
                    self.send_header("Content-Type", upstream.headers.get("Content-Type", "application/json"))
                    self.end_headers()
                    for line in upstream:
                        received += len(line)
                        usage = usage_from_line(line) or usage
                        self.wfile.write(line)
                        self.wfile.flush()
            except OSError:
                pass  # Either side hung up. What was generated is still billed below.
            finally:
                # Without a usage report, assume four bytes per token and no cache hits.
                estimate = {"prompt_tokens": request_bytes // 4, "completion_tokens": received // 4}
                ledger.record(usage or estimate, estimated=usage is None)

    server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server
