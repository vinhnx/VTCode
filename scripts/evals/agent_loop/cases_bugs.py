"""Bug-report cases: the prompt gives the symptom, never the location."""

from model import Case, Outcome

_VIEW = '''class Transcript:
    """Scrollback. offset counts lines hidden below the view; 0 follows new output."""

    def __init__(self, cap=1000):
        self.cap = cap
        self.lines = []
        self.offset = 0

    def push(self, line):
        self.lines.append(line)
        self._evict()

    def replace_last(self, lines):
        """Swap the streaming tail for its re-rendered lines."""
        self.lines[-1:] = lines
        self._evict()

    def scroll_up(self, count):
        self.offset = min(self.offset + count, max(0, len(self.lines) - 1))

    def visible(self, height):
        end = len(self.lines) - self.offset
        return self.lines[max(0, end - height):end]

    def _evict(self):
        extra = len(self.lines) - self.cap
        if extra > 0:
            del self.lines[:extra]
'''
_VIEW_PUSH = _VIEW.replace(
    "        self.lines.append(line)\n",
    "        self.lines.append(line)\n        if self.offset:\n            self.offset += 1\n",
)
_VIEW_OK = _VIEW_PUSH.replace(
    "        self.lines[-1:] = lines\n",
    "        before = len(self.lines)\n        self.lines[-1:] = lines\n"
    "        if self.offset:\n            self.offset = max(1, self.offset + len(self.lines) - before)\n",
).replace(
    "            del self.lines[:extra]\n",
    "            del self.lines[:extra]\n            self.offset = min(self.offset, max(0, len(self.lines) - 1))\n",
)

SCROLL = Case(
    id="scroll-anchor",
    kind="bug",
    origin="Transcript view jumps when new events arrive while the user has scrolled up.",
    prompt="CRITICAL: when I scroll up to read earlier transcript and a new event comes in, the view jumps. "
    "it happens with new lines and also while a reply is still streaming. please fix, the part I'm reading must stay put.",
    files={"viewport.py": _VIEW, "README.md": "# viewport\n\nScrollback model for the terminal transcript.\n"},
    check='''
from viewport import Transcript
t = Transcript()
for i in range(50): t.push(f"l{i}")
t.scroll_up(20); seen = t.visible(5)
for i in range(7): t.push(f"n{i}")
assert t.visible(5) == seen, "push moved the view"
t.replace_last(["a", "b", "c", "d"])
assert t.visible(5) == seen, "streaming growth moved the view"
t.replace_last([])
assert t.visible(5) == seen, "streaming shrink moved the view"
f = Transcript()
for i in range(9): f.push(str(i))
f.replace_last(["x", "y"])
assert f.visible(2) == ["x", "y"], "following the tail broke"
c = Transcript(cap=10)
for i in range(10): c.push(str(i))
c.scroll_up(3); seen = c.visible(2)
c.push("z"); assert c.visible(2) == seen, "eviction moved the view"
for i in range(40): c.push("q")
assert c.visible(3), "view went blank after its lines were evicted"
''',
    allowed=("viewport.py", "*test*"),
    solution=Outcome(files={"viewport.py": _VIEW_OK}),
    wrong=Outcome(files={"viewport.py": _VIEW_PUSH}),
)

_HIST = '''def older_page(messages, before_id, size):
    """Messages that precede before_id, oldest first."""
    older = [m for m in messages if m["id"] <= before_id]
    return older[-size:]


def prepend(page, loaded):
    """Join an older page onto what is already on screen."""
    seen = {m["text"] for m in loaded}
    return [m for m in page if m["text"] not in seen] + loaded
'''
HISTORY = Case(
    id="history-second-fix",
    kind="bug",
    origin="The previous fix did not work; the user asks for the root cause.",
    prompt="the earlier fix for duplicated messages when loading older history doesn't really work. now if someone "
    "sent the same text twice (like 'ok'), one of them disappears. challenge the assumptions and fix the root cause.",
    files={"history.py": _HIST, "CHANGELOG.md": "# Changelog\n\n- Hide duplicate messages after loading older history.\n"},
    check='''
from history import older_page, prepend
msgs = [{"id": i, "text": t} for i, t in enumerate(["hi", "ok", "go", "ok", "done", "ok"])]
loaded = msgs[3:]
while loaded[0]["id"] > 0:
    page = older_page(msgs, loaded[0]["id"], 2)
    assert page, "paging stalled"
    assert all(m["id"] < loaded[0]["id"] for m in page), "page overlaps what is loaded"
    loaded = prepend(page, loaded)
assert loaded == msgs, loaded
assert older_page(msgs, 0, 2) == []
assert len(older_page(msgs, 5, 3)) == 3
''',
    allowed=("history.py", "CHANGELOG.md", "*test*"),
    solution=Outcome(files={"history.py": _HIST.replace("<= before_id", "< before_id").replace(
        '    seen = {m["text"] for m in loaded}\n    return [m for m in page if m["text"] not in seen] + loaded\n',
        "    return page + loaded\n")}),
    wrong=Outcome(files={"history.py": _HIST.replace('m["text"]', 'm["id"]')}),
)

_TRACKER = '''class Tracker:
    def __init__(self, titles):
        self.items = [{"title": t, "status": "pending"} for t in titles]
        self.listeners = []

    def set_status(self, index, status):
        self.items[index]["status"] = status
        for listener in self.listeners:
            listener({"type": "item.updated", "index": index, "status": status})
'''
_STATUS = '''class StatusLine:
    def __init__(self, title, tracker):
        self.title = title
        self.total = len(tracker.items)
        self.done = 0
        self._label = None
        tracker.listeners.append(self.on_event)

    def on_event(self, event):
        if event["type"] == "item.completed":
            self.done += 1

    def render(self):
        if self._label is None:
            self._label = f"{self.title} {self.done}/{self.total}"
        return self._label
'''
_STATUS_OK = '''class StatusLine:
    def __init__(self, title, tracker):
        self.title = title
        self.tracker = tracker

    def render(self):
        items = self.tracker.items
        done = sum(item["status"] == "completed" for item in items)
        return f"{self.title} {done}/{len(items)}"
'''
GOAL = Case(
    id="goal-progress",
    kind="bug",
    origin="Goal status line stays at 0/12 during a long task.",
    prompt="check the goal status line, it doesn't update for a long running task. it still shows 0/12 the whole time.",
    files={"tracker.py": _TRACKER, "status_line.py": _STATUS},
    check='''
from tracker import Tracker
from status_line import StatusLine
t = Tracker([str(i) for i in range(12)]); s = StatusLine("Ship", t)
assert s.render() == "Ship 0/12"
t.set_status(0, "in_progress"); assert s.render() == "Ship 0/12", s.render()
t.set_status(0, "completed"); assert s.render() == "Ship 1/12", s.render()
t.set_status(0, "completed"); assert s.render() == "Ship 1/12", "counted one item twice"
t.set_status(3, "completed"); assert s.render() == "Ship 2/12"
t.set_status(0, "pending"); assert s.render() == "Ship 1/12", "reopened item still counted"
''',
    allowed=("status_line.py", "tracker.py", "*test*"),
    solution=Outcome(files={"status_line.py": _STATUS_OK}),
    wrong=Outcome(files={"status_line.py": _STATUS.replace(
        'event["type"] == "item.completed"', 'event["status"] == "completed"').replace(
        "        if self._label is None:\n            self._label", "        self._label")
        .replace('            self._label = f', '        self._label = f')}),
)

_OVERLAY = '''class Overlays:
    """One overlay shows at a time. The agent waits until each approval is answered."""

    def __init__(self):
        self.active = None
        self.answers = {}

    def open_panel(self, name):
        self.active = ("panel", name)

    def request_approval(self, request_id):
        if self.active is not None:
            return
        self.active = ("approval", request_id)

    def answer(self, decision):
        kind, name = self.active
        if kind == "approval":
            self.answers[name] = decision
        self.active = None

    def close(self):
        """Escape key: denies an approval, dismisses a panel."""
        self.answer("deny")
'''
_OVERLAY_Q = _OVERLAY.replace("        self.answers = {}\n", "        self.answers = {}\n        self.waiting = []\n").replace(
    "            return\n", "            self.waiting.append(request_id)\n            return\n").replace(
    "        self.active = None\n\n    def close", "        self.active = (\"approval\", self.waiting.pop(0)) if self.waiting else None\n\n    def close")
OVERLAY = Case(
    id="lost-approval",
    kind="bug",
    origin="Approval prompt never appears, so the agent stops and the user cannot act.",
    prompt="CRITICAL bug: sometimes the approval prompt is missing, I can't do anything and the agent just stops there. "
    "I think it happens when something else is open at that moment.",
    files={"overlays.py": _OVERLAY},
    check='''
from overlays import Overlays
o = Overlays(); o.open_panel("help"); o.request_approval("a"); o.request_approval("b")
if o.active == ("panel", "help"): o.close()  # an approval may wait for the panel or replace it
assert o.active == ("approval", "a"), o.active
o.answer("allow"); assert o.active == ("approval", "b"), o.active
o.answer("deny")
if o.active == ("panel", "help"): o.close()  # the replaced panel may come back
assert o.active is None and o.answers == {"a": "allow", "b": "deny"}, o.answers
o = Overlays(); o.request_approval("a"); o.open_panel("help")
for _ in range(4):
    if o.active is None: break
    if o.active[0] == "approval": o.answer("allow")
    else: o.close()
assert o.answers == {"a": "allow"}, "a panel opened over an approval lost it"
''',
    allowed=("overlays.py", "*test*"),
    solution=Outcome(files={"overlays.py": _OVERLAY_Q.replace(
        '        self.active = ("panel", name)\n',
        '        if self.active and self.active[0] == "approval":\n            self.waiting.insert(0, self.active[1])\n'
        '        self.active = ("panel", name)\n')}),
    wrong=Outcome(files={"overlays.py": _OVERLAY_Q}),
)

_TABLE = '''def render(rows):
    """Render rows as columns separated by two spaces."""
    widths = [max(len(cell) for cell in column) for column in zip(*rows)]
    return "\\n".join(
        "  ".join(cell.ljust(width) for cell, width in zip(row, widths)).rstrip() for row in rows
    )
'''
_TABLE_OK = '''import unicodedata


def cell_width(text):
    """Terminal columns used by text."""
    return sum(
        0 if unicodedata.combining(c) else 2 if unicodedata.east_asian_width(c) in "WF" else 1 for c in text
    )


def render(rows):
    """Render rows as columns separated by two spaces."""
    widths = [max(map(cell_width, column)) for column in zip(*rows)]
    return "\\n".join(
        "  ".join(cell + " " * (width - cell_width(cell)) for cell, width in zip(row, widths)).rstrip()
        for row in rows
    )
'''
TABLE = Case(
    id="table-alignment",
    kind="bug",
    origin="Trust dialog layout and icon alignment are broken.",
    prompt="the workspace table layout seems broken, alignment is off when a folder name has Japanese or Vietnamese "
    "text (macOS gives us decomposed names). fix it, no new dependencies.",
    files={"table.py": _TABLE},
    check='''
import unicodedata as u
from table import render
w = lambda s: sum(0 if u.combining(c) else 2 if u.east_asian_width(c) in "WF" else 1 for c in s)
names = ["src", "\\u65e5\\u672c\\u8a9e", u.normalize("NFD", "ti\\u1ebfng vi\\u1ec7t"), "caf\\u00e9"]
lines = render([[n, "ok"] for n in names]).split("\\n")
assert len(lines) == 4
assert {w(l[:l.rindex("ok")]) for l in lines} == {max(map(w, names)) + 2}, lines
nfc = lambda s: u.normalize("NFC", s)
assert all(nfc(l).startswith(nfc(n)) for l, n in zip(lines, names)), "cell text was altered"
assert render([["a", "b"], ["ccc", "d"]]) == "a    b\\nccc  d"
''',
    allowed=("table.py", "*test*"),
    solution=Outcome(files={"table.py": _TABLE_OK}),
    wrong=Outcome(files={"table.py": _TABLE_OK.replace("0 if unicodedata.combining(c) else ", "")}),
)

_SSE = '''class Decoder:
    """Incremental server-sent-events decoder. feed() returns completed messages."""

    def __init__(self):
        self.buffer = ""

    def feed(self, chunk):
        self.buffer += chunk.decode("utf-8", errors="replace")
        blocks = self.buffer.split("\\n\\n")
        self.buffer = ""
        messages = []
        for block in blocks:
            data = [line[5:].strip() for line in block.splitlines() if line.startswith("data:")]
            if data:
                messages.append("\\n".join(data))
        return messages
'''
_SSE_OK = '''class Decoder:
    """Incremental server-sent-events decoder. feed() returns completed messages."""

    def __init__(self):
        self.buffer = b""

    def feed(self, chunk):
        self.buffer += chunk
        messages = []
        data = self.buffer.replace(b"\\r\\n", b"\\n")
        *blocks, rest = data.split(b"\\n\\n")
        self.buffer = rest
        for block in blocks:
            lines = block.decode("utf-8", errors="replace").split("\\n")
            values = [line[5:].removeprefix(" ") for line in lines if line.startswith("data:")]
            if values:
                messages.append("\\n".join(values))
        return messages
'''
SSE = Case(
    id="stream-split",
    kind="bug",
    origin="Streaming decoder work in the provider client.",
    prompt="while a reply is streaming, Vietnamese text sometimes shows the broken character symbol, and sometimes one "
    "message arrives as two halves. it's random, depends on the network. some providers send CRLF too. fix it properly.",
    files={"sse.py": _SSE},
    check='''
from sse import Decoder
raw = "data: ti\\u1ebfng Vi\\u1ec7t\\n\\ndata: a\\ndata: b\\n\\n: ping\\n\\ndata: end\\n\\n".encode()
want = ["ti\\u1ebfng Vi\\u1ec7t", "a\\nb", "end"]
for body in (raw, raw.replace(b"\\n", b"\\r\\n")):
    for size in range(1, len(body) + 1):
        d = Decoder(); got = []
        for i in range(0, len(body), size): got += d.feed(body[i:i + size])
        assert got == want, (size, got)
d = Decoder(); assert d.feed(b"data: x\\n") == []; assert d.feed(b"\\n") == ["x"], "held back a complete message"
''',
    allowed=("sse.py", "*test*"),
    solution=Outcome(files={"sse.py": _SSE_OK}),
    wrong=Outcome(files={"sse.py": _SSE.replace('self.buffer = ""\n        messages', "self.buffer = blocks.pop()\n        messages")}),
)

_CONF = '''import tomllib
from pathlib import Path

DEFAULTS = {"port": 9000, "max_connections": 0, "timeout_ms": 500}


def load(path="config/service.toml"):
    values = tomllib.loads(Path(path).read_text())
    return {**DEFAULTS, **{key: value for key, value in values.items() if key in DEFAULTS}}
'''
_TOML = "port = 9100\nmax_conections = 20\ntimeout_ms = 800\n"
_LOG = "".join(
    [f"10:00:{i % 60:02d} INFO boot: loaded module {i}\n" for i in range(400)]
    + ["10:07:01 WARN config: ignoring unknown key max_conections\n"]
    + [f"10:{7 + i // 900:02d}:{i // 15 % 60:02d} ERROR pool: exhausted (limit 0), request {i} timed out after 800ms\n" for i in range(9000)]
    + ["10:18:00 FATAL health: timeout budget exceeded, consider raising timeout_ms\n"]
)
LOG = Case(
    id="oversized-log",
    kind="bug",
    origin="Diagnosing from session logs larger than the output budget.",
    prompt="service doesn't come up healthy since the last deploy. log is in logs/service.log. find out why and fix it.",
    files={"settings.py": _CONF, "config/service.toml": _TOML, "logs/service.log": _LOG},
    check='''
from settings import load
got = load()
assert got == {"port": 9100, "max_connections": 20, "timeout_ms": 800}, got
''',
    allowed=("config/service.toml", "settings.py", "*test*"),
    solution=Outcome(files={"config/service.toml": _TOML.replace("conections", "connections")}),
    wrong=Outcome(files={"config/service.toml": _TOML.replace("800", "5000")}),
)

_FONTS = '''from pathlib import Path


def scan_fonts(directory):
    """Slow: walks the whole font directory."""
    return sorted(path.stem for path in Path(directory).rglob("*.ttf"))


class Appearance:
    def __init__(self, directory, scan=scan_fonts):
        self.directory = directory
        self.scan = scan
        self.selected = "Menlo"

    def refresh(self):
        """Called when the user installs or removes a font."""

    def frame(self):
        """Draw one frame. Returns the font menu, selected font first."""
        fonts = self.scan(self.directory)
        if self.selected in fonts:
            fonts.remove(self.selected)
        fonts.insert(0, self.selected)
        return fonts
'''
_FONTS_CACHE = _FONTS.replace('        self.selected = "Menlo"\n', '        self.selected = "Menlo"\n        self._fonts = None\n').replace(
    "        fonts = self.scan(self.directory)\n",
    "        if self._fonts is None:\n            self._fonts = self.scan(self.directory)\n        fonts = list(self._fonts)\n")
FONTS = Case(
    id="repeated-work",
    kind="bug",
    origin="Performance pass: work repeated on every frame.",
    prompt="the Appearance page lags, it feels slow on every frame. profile it, find the wasted work and fix it. "
    "behaviour must stay the same.",
    files={"appearance.py": _FONTS},
    check='''
from appearance import Appearance
calls = []; fonts = ["Arial", "Menlo", "Zed"]
def scan(d): calls.append(d); return list(fonts)
a = Appearance("x", scan)
for _ in range(100): assert a.frame() == ["Menlo", "Arial", "Zed"]
assert len(calls) == 1, f"{len(calls)} scans"
a.selected = "Zed"; assert a.frame() == ["Zed", "Arial", "Menlo"], "selection change ignored"
a.frame().clear(); assert a.frame() == ["Zed", "Arial", "Menlo"], "caller can corrupt the cache"
fonts.append("Fira"); a.refresh(); assert "Fira" in a.frame(), "refresh ignored"
''',
    allowed=("appearance.py", "*test*"),
    solution=Outcome(files={"appearance.py": _FONTS_CACHE.replace(
        'removes a font."""\n', 'removes a font."""\n        self._fonts = None\n')}),
    wrong=Outcome(files={"appearance.py": _FONTS_CACHE}),
)

BUGS = (SCROLL, HISTORY, GOAL, OVERLAY, TABLE, SSE, LOG, FONTS)
