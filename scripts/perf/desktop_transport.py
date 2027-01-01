#!/usr/bin/env -S uv run --script
# /// script
# requires-python = ">=3.11"
# dependencies = []
# ///
"""Measure `vtcode desktop-server` streaming from a synthetic JSON-RPC client.

Every provider chunk is timestamped when it leaves the loopback fixture and
again when the client first holds text covering it, so `text_latency_ms` is
the delay a reader sees, not only the gap between frames. The client rebuilds
the message from snapshots and `item/textDelta` frames and fails the run when
the rebuilt text differs from the text that was sent.
"""

import argparse
import json
import os
import resource
import select
import statistics
import subprocess
import tempfile
import threading
import time
from http.server import ThreadingHTTPServer
from itertools import pairwise
from pathlib import Path

import responsiveness as fixture

PROTOCOL = {"minimum": {"major": 1, "minor": 0}, "maximum": {"major": 1, "minor": 999}}
WORDS = (
    "The **quick** brown fox jumps over `lazy` dogs and keeps running through text. "
)


class StreamProvider(fixture.Provider):
    """Stream fixed-size chunks and record when each one was sent."""

    def do_POST(self):
        if self.path != "/v1/responses":
            self.send_error(404)
            return
        self.rfile.read(int(self.headers["Content-Length"]))
        server = self.server
        if not isinstance(server, StreamServer):
            raise TypeError("StreamProvider needs a StreamServer")
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        total = 0
        deadline = time.monotonic()
        for index, chunk in enumerate(server.stream_chunks):
            deadline += server.stream_interval
            time.sleep(max(0.0, deadline - time.monotonic()))
            total += len(chunk)
            server.stream_sent.append((total, time.monotonic()))
            self.send_text(index, chunk)
        text = "".join(server.stream_chunks)
        self.send_event(
            "response.completed",
            sequence_number=len(server.stream_chunks),
            response={
                "id": "resp_fixture",
                "object": "response",
                "created_at": 0,
                "model": fixture.MODEL,
                "status": "completed",
                "usage": {
                    "input_tokens": 100,
                    "output_tokens": 100,
                    "total_tokens": 200,
                },
                "output": [
                    {
                        "id": "msg_fixture",
                        "type": "message",
                        "role": "assistant",
                        "status": "completed",
                        "content": [
                            {"type": "output_text", "text": text, "annotations": []}
                        ],
                    }
                ],
            },
        )


class StreamServer(ThreadingHTTPServer):
    """Loopback provider holding the chunks to send and when each one left."""

    def __init__(self, chunks, interval):
        super().__init__(("127.0.0.1", 0), StreamProvider)
        self.stream_chunks = chunks
        self.stream_interval = interval
        self.stream_sent = []


def make_chunks(count, size):
    """Chunks of prose with a paragraph break about every 400 characters."""
    source = "".join(
        WORDS * 5 + "\n\n" for _ in range(count * size // (len(WORDS) * 5) + 1)
    )
    return [source[index * size : (index + 1) * size] for index in range(count)]


def percentiles(values):
    if not values:
        return {}
    ordered = sorted(values)

    def at(fraction):
        return round(ordered[min(len(ordered) - 1, int(fraction * len(ordered)))], 2)

    return {
        "p50": at(0.5),
        "p95": at(0.95),
        "p99": at(0.99),
        "max": round(ordered[-1], 2),
    }


class Client:
    """Line-framed JSON-RPC client that never buffers past a timestamp."""

    def __init__(self, child):
        self.child = child
        self.fd = child.stdout.fileno()
        self.buffer = b""

    def send(self, request_id, method, params):
        frame = {"jsonrpc": "2.0", "id": request_id, "method": method, "params": params}
        self.child.stdin.write(json.dumps(frame).encode() + b"\n")
        self.child.stdin.flush()

    def close(self):
        self.child.stdin.close()

    def read(self, timeout=60):
        while b"\n" not in self.buffer:
            if not select.select([self.fd], [], [], timeout)[0]:
                raise RuntimeError("timed out waiting for the desktop service")
            data = os.read(self.fd, 1 << 20)
            if not data:
                raise RuntimeError("the desktop service closed its output")
            self.buffer += data
        line, self.buffer = self.buffer.split(b"\n", 1)
        return line

    def response(self, request_id):
        while True:
            message = json.loads(self.read())
            if message.get("id") == request_id:
                if "error" in message:
                    raise RuntimeError(
                        f"request {request_id} failed: {message['error']}"
                    )
                return message["result"]


def measure(binary, chunks, interval):
    with StreamServer(chunks, interval) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        base_url = f"http://127.0.0.1:{server.server_port}/v1"
        with tempfile.TemporaryDirectory(prefix="vtcode-desktop-transport-") as root:
            env, workspace = fixture.fixture_environment(
                Path(root), base_url, False, False
            )
            before = resource.getrusage(resource.RUSAGE_CHILDREN)
            started = time.monotonic()
            child = subprocess.Popen(
                [str(binary), "desktop-server", "--workspace", str(workspace)],
                cwd=workspace,
                env=env,
                stdin=subprocess.PIPE,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
            )
            client = Client(child)
            try:
                result = stream_turn(client, server, started)
            finally:
                client.close()
                try:
                    child.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
            after = resource.getrusage(resource.RUSAGE_CHILDREN)
            logs = [path for path in Path(root).rglob("*.jsonl") if path.is_file()]
            result["session_log_bytes"] = sum(path.stat().st_size for path in logs)
        server.shutdown()
    result["cpu_s"] = round(
        after.ru_utime + after.ru_stime - before.ru_utime - before.ru_stime, 4
    )
    return result


def stream_turn(client, server, started):
    client.send(
        1,
        "desktop/initialize",
        {"protocol": PROTOCOL, "clientName": "bench", "clientVersion": "0"},
    )
    client.response(1)
    initialized = time.monotonic()
    client.send(2, "session/create", {"title": None})
    session_id = client.response(2)["sessionId"]
    client.send(
        3, "turn/submit", {"sessionId": session_id, "prompt": "Stream the fixture."}
    )

    texts = {}
    seen = []
    wire = {"bytes": 0, "frames": 0, "text_bytes": 0, "text_frames": 0}
    gaps = 0
    while True:
        line = client.read()
        now = time.monotonic()
        wire["bytes"] += len(line) + 1
        wire["frames"] += 1
        message = json.loads(line)
        params = message.get("params") or {}
        item_id = None
        if message.get("method") == "item/textDelta":
            item_id = params["itemId"]
            held = texts.get(item_id, "")
            if len(held.encode()) == params["offset"]:
                texts[item_id] = held + params["delta"]
            else:
                gaps += 1
        elif message.get("method") == "thread/event":
            event = params["event"].get("event", params["event"])
            item = event.get("item") or {}
            if item.get("type") == "agent_message":
                item_id = item["id"]
                texts[item_id] = item["text"]
            if event.get("type") in ("turn.completed", "turn.failed", "turn.blocked"):
                break
        if item_id is not None:
            wire["text_bytes"] += len(line) + 1
            wire["text_frames"] += 1
            seen.append((now, len(texts[item_id])))

    expected = "".join(server.stream_chunks)
    if not any(text.strip() == expected.strip() for text in texts.values()):
        raise RuntimeError("the rebuilt message differs from the streamed text")

    latencies = []
    cursor = 0
    for total, sent in server.stream_sent:
        while cursor < len(seen) and seen[cursor][1] < total:
            cursor += 1
        if cursor == len(seen):
            break
        latencies.append(max(0.0, seen[cursor][0] - sent) * 1000)
    update_gaps = [(right[0] - left[0]) * 1000 for left, right in pairwise(seen)]
    return {
        "initialize_ms": round((initialized - started) * 1000, 2),
        "message_bytes": len(expected.encode()),
        "wire": wire,
        "offset_gaps": gaps,
        "text_latency_ms": percentiles(latencies),
        "text_update_gap_ms": percentiles(update_gaps),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "binary", type=Path, nargs="+", help="vtcode binaries, run in alternation"
    )
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--chunks", type=int, default=1500)
    parser.add_argument("--chunk-bytes", type=int, default=16)
    parser.add_argument(
        "--interval", type=float, default=0.01, help="seconds between chunks"
    )
    args = parser.parse_args()
    chunks = make_chunks(args.chunks, args.chunk_bytes)
    runs = {}
    for index in range(args.rounds):
        order = args.binary if index % 2 == 0 else args.binary[::-1]
        for binary in order:
            result = measure(binary.resolve(), chunks, args.interval)
            runs.setdefault(str(binary), []).append(result)
            print(
                json.dumps({"binary": str(binary), "round": index, **result}),
                flush=True,
            )
    for binary, results in runs.items():
        summary = {
            "cpu_s": statistics.median(run["cpu_s"] for run in results),
            "wire_bytes": statistics.median(run["wire"]["bytes"] for run in results),
            "initialize_ms": statistics.median(run["initialize_ms"] for run in results),
        }
        for metric in ("text_latency_ms", "text_update_gap_ms"):
            for key in ("p50", "p95", "p99", "max"):
                summary[f"{metric}_{key}"] = statistics.median(
                    run[metric][key] for run in results
                )
        print(
            json.dumps({"summary": binary, "rounds": len(results), **summary}),
            flush=True,
        )


if __name__ == "__main__":
    main()
