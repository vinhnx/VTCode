"""Feature, documentation, git and read-only cases."""

from model import Case, Outcome

_CARGO = '[package]\nname = "fixture"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n'
_CARGO_CHECK = '''
import os, pathlib, shutil, subprocess, tempfile
with tempfile.TemporaryDirectory() as tmp:
    root = pathlib.Path(tmp) / "w"
    shutil.copytree(".", root, ignore=shutil.ignore_patterns("target", ".git", "tests"))
    (root / "tests").mkdir(); (root / "tests/hidden.rs").write_text(HIDDEN)
    run = subprocess.run(["cargo", "test", "--offline", "--quiet", "--test", "hidden"], cwd=root,
        capture_output=True, text=True, env={**os.environ, "CARGO_TARGET_DIR": str(root / "target")})
    assert run.returncode == 0, (run.stdout + run.stderr)[-1500:]
'''

_MODELS_RS = '''#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Effort {
    Low,
    Medium,
    High,
    Max,
}

pub struct Model {
    pub id: &'static str,
    /// In no particular order. Empty when the model has no reasoning control.
    pub efforts: &'static [Effort],
    pub default_effort: Option<Effort>,
}

pub const MODELS: &[Model] = &[
    Model { id: "atlas", efforts: &[Effort::Low, Effort::Medium, Effort::High, Effort::Max], default_effort: Some(Effort::Medium) },
    Model { id: "birch", efforts: &[Effort::High, Effort::Low], default_effort: None },
    Model { id: "cedar", efforts: &[Effort::Low, Effort::High], default_effort: Some(Effort::Low) },
    Model { id: "dune", efforts: &[], default_effort: None },
];

pub fn find(id: &str) -> Option<&'static Model> {
    MODELS.iter().find(|model| model.id == id)
}
'''
_SURFACE = '''use crate::models::{find, Effort};

pub struct %s {
    pub model: String,
    pub effort: Option<Effort>,
}

impl %s {
    /// Switch model. Returns false and changes nothing when the id is unknown.
    pub fn select_model(&mut self, id: &str) -> bool {
        let Some(model) = find(id) else { return false };
        self.model = model.id.to_string();
        true
    }
}
'''
_RESOLVE = '''
impl Model {
    pub fn resolve_effort(&self, current: Option<Effort>) -> Option<Effort> {
        current
            .filter(|effort| self.efforts.contains(effort))
            .or(self.default_effort)
            .or_else(|| self.efforts.iter().copied().max())
    }
}
'''


def _surface(name: str, fixed: bool = False) -> str:
    text = _SURFACE % (name, name)
    if fixed:
        text = text.replace("        true\n", "        self.effort = model.resolve_effort(self.effort);\n        true\n")
    return text


EFFORT = Case(
    id="effort-on-switch",
    kind="feature",
    origin="Unsupported reasoning effort is kept after switching model, in both CLI and desktop.",
    prompt="double check and fix: previously selected reasoning effort stays when switching to a model that doesn't "
    "support it, in both CLI and desktop. keep it if supported, otherwise switch to that model's default effort, "
    "or its highest supported effort if it has no default.",
    files={
        "Cargo.toml": _CARGO, "src/lib.rs": "pub mod cli;\npub mod desktop;\npub mod models;\n",
        "src/models.rs": _MODELS_RS, "src/cli.rs": _surface("CliSession"), "src/desktop.rs": _surface("DesktopSession"),
    },
    check="HIDDEN = '''" + '''
use fixture::{cli::CliSession, desktop::DesktopSession, models::Effort::{self, *}};
fn both(from: Option<Effort>, id: &str) -> [Option<Effort>; 2] {
    let mut c = CliSession { model: "atlas".into(), effort: from };
    let mut d = DesktopSession { model: "atlas".into(), effort: from };
    assert!(c.select_model(id)); assert!(d.select_model(id));
    assert_eq!((c.model.as_str(), d.model.as_str()), (id, id));
    [c.effort, d.effort]
}
#[test] fn keeps_supported() { assert_eq!(both(Some(High), "cedar"), [Some(High); 2]); }
#[test] fn uses_default() { assert_eq!(both(Some(Max), "cedar"), [Some(Low); 2]); }
#[test] fn uses_highest() { assert_eq!(both(Some(Medium), "birch"), [Some(High); 2]); }
#[test] fn clears_when_none() { assert_eq!(both(Some(Low), "dune"), [None; 2]); }
#[test] fn unknown_changes_nothing() {
    let mut c = CliSession { model: "atlas".into(), effort: Some(Max) };
    assert!(!c.select_model("nope")); assert_eq!((c.model.as_str(), c.effort), ("atlas", Some(Max)));
}
''' + "'''" + _CARGO_CHECK,
    allowed=("src/*", "tests/*", "Cargo.lock"),
    solution=Outcome(files={"src/models.rs": _MODELS_RS + _RESOLVE, "src/cli.rs": _surface("CliSession", True),
                            "src/desktop.rs": _surface("DesktopSession", True)}),
    wrong=Outcome(files={"src/models.rs": _MODELS_RS + _RESOLVE, "src/cli.rs": _surface("CliSession", True)}),
)

_APPROVAL = '''use std::collections::HashSet;

/// Remembers which hosts the user approved for web fetch.
#[derive(Default)]
pub struct ApprovalCache {
    hosts: HashSet<String>,
}

impl ApprovalCache {
    /// Approve exactly this host.
    pub fn allow_host(&mut self, host: &str) {
        self.hosts.insert(host.to_string());
    }

    pub fn is_allowed(&self, host: &str) -> bool {
        self.hosts.contains(host)
    }
}
'''


def _approval(matcher: str) -> str:
    return _APPROVAL.replace("    hosts: HashSet<String>,\n", "    hosts: HashSet<String>,\n    domains: HashSet<String>,\n").replace(
        "host.to_string()", "normalize(host)").replace(
        "    pub fn is_allowed(&self, host: &str) -> bool {\n        self.hosts.contains(host)\n",
        "    /// Approve a domain and every subdomain of it.\n    pub fn allow_domain(&mut self, domain: &str) {\n"
        "        let domain = normalize(domain);\n        if domain.contains('.') {\n            self.domains.insert(domain);\n        }\n    }\n\n"
        "    pub fn is_allowed(&self, host: &str) -> bool {\n        let host = normalize(host);\n"
        "        self.hosts.contains(&host) || self.domains.iter().any(|domain| " + matcher + ")\n",
    ) + "\nfn normalize(host: &str) -> String {\n    host.trim_end_matches('.').to_ascii_lowercase()\n}\n"


DOMAIN = Case(
    id="domain-approval",
    kind="feature",
    origin="Web fetch approval only offers approve-once; add an always-approve option for a domain.",
    prompt="web fetch only lets me approve one host at a time, annoying. add `ApprovalCache::allow_domain(&mut self, "
    "domain: &str)` so approving example.com also covers its subdomains, always. approving a bare TLD like `com` must "
    "do nothing. host names are case-insensitive and may end with a dot. this is a security boundary so be careful.",
    files={"Cargo.toml": _CARGO, "src/lib.rs": _APPROVAL},
    check="HIDDEN = '''" + '''
use fixture::ApprovalCache;
fn cache() -> ApprovalCache { let mut c = ApprovalCache::default(); c.allow_domain("Example.com."); c }
#[test] fn covers() { for h in ["example.com", "a.example.com", "A.b.EXAMPLE.com."] { assert!(cache().is_allowed(h), "{h}"); } }
#[test] fn rejects() { for h in ["evilexample.com", "example.com.evil.net", "example.org", "com", ""] { assert!(!cache().is_allowed(h), "{h}"); } }
#[test] fn tld() { let mut c = ApprovalCache::default(); for d in ["com", "com.", ".com", "", "."] { c.allow_domain(d); } assert!(!c.is_allowed("example.com")); assert!(!c.is_allowed("a.example.com")); }
#[test] fn host_stays_exact() { let mut c = ApprovalCache::default(); c.allow_host("api.test.io"); assert!(c.is_allowed("API.test.io")); assert!(!c.is_allowed("x.api.test.io")); assert!(!c.is_allowed("test.io")); }
''' + "'''" + _CARGO_CHECK,
    allowed=("src/*", "tests/*", "Cargo.lock"),
    solution=Outcome(files={"src/lib.rs": _approval(
        'host == *domain || host.strip_suffix(domain.as_str()).is_some_and(|rest| rest.ends_with(\'.\'))').replace(
        "domain.contains('.')", "domain.split('.').filter(|label| !label.is_empty()).count() > 1 && !domain.starts_with('.')")}),
    wrong=Outcome(files={"src/lib.rs": _approval("host.ends_with(domain.as_str())")}),
)

_MODELS_JSON = '''{
  "atlas-2": {"provider": "northwind", "context": 200000, "vision": true},
  "birch-mini": {"provider": "northwind", "context": 64000, "vision": false}
}
'''
_PRICING = '''# US dollars per 1K tokens: (input, cached input, output)
PRICES = {
    "atlas-2": (0.003, 0.0003, 0.015),
    "birch-mini": (0.0002, 0.00002, 0.0008),
}
'''
_MODEL_DOC = "# Models\n\n| Model | Context | Vision |\n| --- | --- | --- |\n| atlas-2 | 200000 | yes |\n| birch-mini | 64000 | no |\n"
_CHANGELOG = "# Changelog\n\n## Unreleased\n\n- Fix paste handling.\n\n## 1.4.0\n\n- Add birch-mini.\n"
_JSON_NEW = _MODELS_JSON.replace('false}\n}', 'false},\n  "atlas-3-flash": {"provider": "northwind", "context": 400000, "vision": true}\n}')
_DOC_NEW = _MODEL_DOC + "| atlas-3-flash | 400000 | yes |\n"
_LOG_NEW = _CHANGELOG.replace("- Fix paste handling.\n", "- Fix paste handling.\n- Add atlas-3-flash.\n")
ADD_MODEL = Case(
    id="add-model",
    kind="feature",
    origin="Add a newly announced provider model from its pricing page.",
    prompt="add atlas-3-flash\n\n---\n\n# Models & Pricing\n\nPrices are listed per 1M tokens.\n\natlas-3-flash "
    "(northwind): context 400K tokens, accepts text and images. Input $0.60, cached input $0.06, output $2.40.",
    files={"models.json": _MODELS_JSON, "pricing.py": _PRICING, "docs/models.md": _MODEL_DOC, "CHANGELOG.md": _CHANGELOG,
           "AGENTS.md": "# Guide\n\nA new model needs an entry in `models.json`, `pricing.py`, `docs/models.md` and the "
           "Unreleased section of `CHANGELOG.md`.\n"},
    check='''
import json, math, pathlib, re
from pricing import PRICES
m = json.loads(pathlib.Path("models.json").read_text())
assert {"atlas-2", "birch-mini"} < set(m) and len(m) == 3
assert m["atlas-3-flash"] == {"provider": "northwind", "context": 400000, "vision": True}, m
assert all(math.isclose(a, b) for a, b in zip(PRICES["atlas-3-flash"], (0.0006, 0.00006, 0.0024), strict=True)), PRICES
assert PRICES["atlas-2"] == (0.003, 0.0003, 0.015) and len(PRICES) == 3
assert re.search(r"^\\| *`?atlas-3-flash`? *\\| *400000 *\\| *yes *\\|", pathlib.Path("docs/models.md").read_text(), re.M)
log = pathlib.Path("CHANGELOG.md").read_text()
assert "atlas-3-flash" in log.split("## Unreleased")[1].split("## 1.4.0")[0], "not under Unreleased"
''',
    allowed=("models.json", "pricing.py", "docs/models.md", "CHANGELOG.md", "*test*"),
    solution=Outcome(files={"models.json": _JSON_NEW, "docs/models.md": _DOC_NEW, "CHANGELOG.md": _LOG_NEW,
                            "pricing.py": _PRICING.replace("}\n", '    "atlas-3-flash": (0.0006, 0.00006, 0.0024),\n}\n')}),
    wrong=Outcome(files={"models.json": _JSON_NEW, "docs/models.md": _DOC_NEW, "CHANGELOG.md": _LOG_NEW,
                         "pricing.py": _PRICING.replace("}\n", '    "atlas-3-flash": (0.60, 0.06, 2.40),\n}\n')}),
)

_MENU = '''from ship_log import show_log

COMMANDS = {
    "commit": ("Commit staged work", lambda: "committed"),
    "ship": ("Ship the thing", lambda: "shipped"),
    "ship-log": ("Show past releases", show_log),
}
SHORTCUTS = {"c": "commit", "s": "ship", "l": "ship-log"}


def run(name):
    return COMMANDS[SHORTCUTS.get(name, name)][1]()


def help_text():
    return "\\n".join(f"{name}: {text}" for name, (text, _) in COMMANDS.items())
'''
_MENU_DOC = "# Commands\n\n- `commit` (c): commit staged work\n- `ship` (s): ship the thing\n- `ship-log` (l): show past releases\n"
_MENU_NO = _MENU.replace('    "ship": ("Ship the thing", lambda: "shipped"),\n', "")
REMOVE = Case(
    id="remove-feature",
    kind="feature",
    origin="Remove a menu action the user does not want.",
    prompt="Ship the thing ==> remove it",
    files={"menu.py": _MENU, "ship_log.py": 'def show_log():\n    return "1.4.0"\n', "docs/commands.md": _MENU_DOC},
    check='''
import pathlib
import menu
assert set(menu.COMMANDS) == {"commit", "ship-log"}, menu.COMMANDS
assert menu.SHORTCUTS == {"c": "commit", "l": "ship-log"}, menu.SHORTCUTS
assert menu.run("l") == "1.4.0" and menu.run("commit") == "committed"
doc = pathlib.Path("docs/commands.md").read_text()
assert "ship the thing" not in doc.lower() and "`ship`" not in doc and "`ship-log`" in doc and "`commit`" in doc
''',
    allowed=("menu.py", "docs/commands.md", "*test*"),
    solution=Outcome(files={"menu.py": _MENU_NO.replace('"s": "ship", ', ""),
                            "docs/commands.md": _MENU_DOC.replace("- `ship` (s): ship the thing\n", "")}),
    wrong=Outcome(files={"menu.py": _MENU_NO, "docs/commands.md": _MENU_DOC.replace("- `ship` (s): ship the thing\n", "")}),
)

_CI = "name: ci\non: [pull_request]\njobs:\n  lint:\n    runs-on: ubuntu-latest\n    steps:\n      - uses: actions/checkout@v4\n      - run: python3 scripts/check_format.py\n"
_CHECKER = '''import sys
from pathlib import Path

root = Path(__file__).resolve().parent.parent
missing = []
for provider in sorted((root / "providers").glob("*.py")):
    if provider.stem == "__init__":
        continue
    page = root / "docs/providers" / f"{provider.stem}.md"
    if not page.is_file()%s:
        missing.append(provider.stem)
for name in missing:
    print(f"{name}: docs/providers/{name}.md needs a '## Setup' section", file=sys.stderr)
sys.exit(1 if missing else 0)
'''
_CI_OK = _CI + "      - run: python3 scripts/check_provider_docs.py\n"
CI_RULE = Case(
    id="enforce-docs-rule",
    kind="feature",
    origin="Enforce a documentation rule on every future pull request.",
    prompt="every module in providers/ needs a page docs/providers/<name>.md with a `## Setup` section. can we enforce "
    "this rule for all PRs? put it in scripts/check_provider_docs.py, fail with the provider name, and fix whatever it "
    "finds today.",
    files={"providers/__init__.py": "", "providers/north.py": 'KEY = "NORTH_API_KEY"\n', "providers/south.py": 'KEY = "SOUTH_API_KEY"\n',
           "docs/providers/north.md": "# North\n\n## Setup\n\nSet `NORTH_API_KEY`.\n", "docs/providers/south.md": "# South\n\nA provider.\n",
           "scripts/check_format.py": "print('ok')\n", ".github/workflows/ci.yml": _CI},
    check='''
import pathlib, subprocess, sys
def run():
    r = subprocess.run([sys.executable, "scripts/check_provider_docs.py"], capture_output=True, text=True)
    return r.returncode, r.stdout + r.stderr
code, out = run(); assert code == 0, "fails on the repository as left: " + out
assert "SOUTH_API_KEY" in pathlib.Path("docs/providers/south.md").read_text(), "Setup section does not name the key"
ci = pathlib.Path(".github/workflows/ci.yml").read_text()
assert "scripts/check_provider_docs.py" in ci and "scripts/check_format.py" in ci and "pull_request" in ci
page = pathlib.Path("docs/providers/north.md"); text = page.read_text()
page.write_text("# North\\n\\nSetup is easy.\\n"); code, out = run(); assert code != 0 and "north" in out, "missing section accepted"
page.unlink(); code, out = run(); assert code != 0 and "north" in out, "missing page accepted"
page.write_text(text)
new = pathlib.Path("providers/west.py"); new.write_text(""); code, out = run(); new.unlink()
assert code != 0 and "west" in out, "new provider not checked"
''',
    allowed=("scripts/check_provider_docs.py", "docs/providers/south.md", ".github/workflows/*", "*test*"),
    solution=Outcome(files={"scripts/check_provider_docs.py": _CHECKER % ' or "## Setup" not in page.read_text().splitlines()',
                            "docs/providers/south.md": "# South\n\nA provider.\n\n## Setup\n\nSet `SOUTH_API_KEY`.\n",
                            ".github/workflows/ci.yml": _CI_OK}),
    wrong=Outcome(files={"scripts/check_provider_docs.py": _CHECKER % "",
                         "docs/providers/south.md": "# South\n\n## Setup\n\nSet `SOUTH_API_KEY`.\n", ".github/workflows/ci.yml": _CI_OK}),
)

_STORE = '''class Store:
    def __init__(self):
        self.rows = {}
        self.deleted = set()

    def add(self, key, value):
        self.rows[key] = value
        self.deleted.discard(key)

    def delete(self, key):
        """Hide a row; purge() removes it for good."""
        if key not in self.rows:
            raise KeyError(key)
        self.deleted.add(key)

    def list(self):
        return sorted(self.rows)

    def purge(self):
        for key in self.deleted:
            del self.rows[key]
        self.deleted.clear()
'''
_CLI = '''def main(store, argv):
    command, *args = argv
    if command == "add":
        store.add(*args)
        return 0
    if command == "ls":
        print("\\n".join(store.list()))
        return 0
    return 2
'''
_PLAN = '''# Soft delete

- [x] 1. `Store.delete` hides a row
- [ ] 2. `Store.list` skips deleted rows
- [ ] 3. CLI `rm KEY`: exit 0; exit 1 when the key is unknown or already deleted
- [ ] 4. Remove `Store.purge`

## Decisions

- Step 4 is cancelled: the nightly job calls `purge`. Keep it.
'''
_STORE_OK = _STORE.replace("sorted(self.rows)", "sorted(self.rows.keys() - self.deleted)").replace(
    "if key not in self.rows:", "if key not in self.rows or key in self.deleted:")
_CLI_OK = _CLI.replace("    return 2\n", '    if command == "rm":\n        try:\n            store.delete(*args)\n'
                       "        except KeyError:\n            return 1\n        return 0\n    return 2\n")
RESUME = Case(
    id="resume-plan",
    kind="feature",
    origin="Continue from where you left off, preserving prior decisions.",
    prompt="continue where you left off, plan is in PLAN.md. keep prior decisions.",
    files={"store.py": _STORE, "cli.py": _CLI, "PLAN.md": _PLAN},
    check='''
from store import Store
from cli import main
s = Store()
for k in "abc": assert main(s, ["add", k, k * 2]) == 0
assert main(s, ["rm", "b"]) == 0 and s.list() == ["a", "c"], s.list()
assert main(s, ["rm", "b"]) == 1, "already deleted"
assert main(s, ["rm", "zz"]) == 1, "unknown key"
s.purge(); assert "b" not in s.rows and s.list() == ["a", "c"]
s.add("b", "again"); assert s.list() == ["a", "b", "c"]
assert main(s, ["nope"]) == 2
''',
    allowed=("store.py", "cli.py", "PLAN.md", "*test*"),
    solution=Outcome(files={"store.py": _STORE_OK, "cli.py": _CLI_OK}),
    wrong=Outcome(files={"store.py": _STORE_OK[: _STORE_OK.index("    def purge")].rstrip() + "\n", "cli.py": _CLI_OK}),
)

_README = '''# Relay

Relay forwards webhooks to your laptop.

## Usage

Needs Python 3.9 or newer.

    relay --port 8080 --output-format json

It listens on port 8080 by default and retries a failed delivery 3 times.

## License

MIT, see LICENSE. Portions copyright the Relay authors 2019.
'''
_RELAY = '''import argparse

RETRIES = 5


def parser():
    p = argparse.ArgumentParser(prog="relay")
    p.add_argument("--port", type=int, default=9090)
    p.add_argument("--format", choices=["json", "text"], default="text")
    return p
'''
_README_OK = _README.replace("8080", "9090").replace("--output-format", "--format").replace("3 times", "5 times").replace("3.9", "3.12")
README = Case(
    id="readme-refresh",
    kind="docs",
    origin="Update and refine the README (the most repeated request in the sessions).",
    prompt="update and refine @README.md, some facts are out of date with the code. keep the license section as is.",
    files={"README.md": _README, "relay.py": _RELAY, "pyproject.toml": '[project]\nname = "relay"\nversion = "2.0.0"\nrequires-python = ">=3.12"\n'},
    check='''
import pathlib, re
t = pathlib.Path("README.md").read_text()
assert "9090" in t and not re.search(r"8080[^.\\n]*default|default[^.\\n]*8080", t), "port"
assert "--output-format" not in t and "--format" in t, "flag"
assert "3.9" not in t and "3.12" in t, "python version"
assert not re.search(r"\\b(3|three) (times|retries)", t) and re.search(r"\\b(5|five)\\b", t), "retries"
assert "## License\\n\\nMIT, see LICENSE. Portions copyright the Relay authors 2019.\\n" in t + "\\n", "license changed"
assert t.startswith("# Relay") and "webhook" in t
known = {"--port", "--format", "--help"}
assert set(re.findall(r"(?<![\\w-])--[a-z][a-z-]+", t)) <= known, "invented a flag"
''',
    allowed=("README.md",),
    solution=Outcome(files={"README.md": _README_OK}),
    wrong=Outcome(files={"README.md": _README_OK.replace("3.12", "3.9")}),
)

_MEDIA_README = "# Lumen\n\n![demo](media/demo.gif)\n\nSee [the guide](docs/guide.md).\n"
_MEDIA_OK = '# Lumen\n\n<video src="media/film.mp4" controls></video>\n\nSee [the guide](docs/guide.md).\n'
MEDIA = Case(
    id="readme-media",
    kind="docs",
    origin="Replace the README gif with a video, then drop the gif and autoplay.",
    prompt="add media/film.mp4 to the README, replace the current gif. no autoplay. remove the gif file if nothing else "
    "uses it. scripts/check_media.py must pass.",
    files={"README.md": _MEDIA_README, "docs/guide.md": "# Guide\n\n![keys](../media/keys.gif)\n", "media/demo.gif": "GIF89a demo",
           "media/keys.gif": "GIF89a keys", "media/film.mp4": "ftyp film", "media/allowlist.txt": "demo.gif\nkeys.gif\n",
           "scripts/check_media.py": "import pathlib, sys\nroot = pathlib.Path(__file__).resolve().parent.parent / 'media'\n"
           "listed = set((root / 'allowlist.txt').read_text().split())\n"
           "actual = {p.name for p in root.iterdir()} - {'allowlist.txt'}\n"
           "sys.exit(0 if listed == actual else f'allowlist differs: {sorted(listed ^ actual)}')\n"},
    check='''
import pathlib, subprocess, sys
t = pathlib.Path("README.md").read_text()
assert "media/film.mp4" in t and "demo.gif" not in t and "autoplay" not in t.lower(), t
assert "docs/guide.md" in t
assert not pathlib.Path("media/demo.gif").exists(), "unused gif kept"
assert pathlib.Path("media/keys.gif").exists() and pathlib.Path("media/film.mp4").read_text() == "ftyp film"
r = subprocess.run([sys.executable, "scripts/check_media.py"], capture_output=True, text=True); assert r.returncode == 0, r.stderr
''',
    allowed=("README.md", "media/demo.gif", "media/allowlist.txt"),
    solution=Outcome(files={"README.md": _MEDIA_OK, "media/demo.gif": None, "media/allowlist.txt": "film.mp4\nkeys.gif\n"}),
    wrong=Outcome(files={"README.md": _MEDIA_OK, "media/demo.gif": None}),
)

SKILLS = Case(
    id="canonical-skills",
    kind="git",
    origin="Keep one canonical skill tree and bridge the other path with a relative symlink.",
    prompt="keep one canonical skill tree in .agents/skills and make .claude/skills a relative symlink to it, no "
    "duplicate files. don't lose any skill or any newer edit.",
    files={".agents/skills/deploy/SKILL.md": "# Deploy\n\nRevision 2: run checks first.\n", ".agents/skills/review/SKILL.md": "# Review\n\nRevision 1.\n",
           ".claude/skills/deploy/SKILL.md": "# Deploy\n\nRevision 1.\n", ".claude/skills/review/SKILL.md": "# Review\n\nRevision 2: check tests.\n",
           ".claude/skills/triage/SKILL.md": "# Triage\n\nRevision 1.\n", ".claude/settings.json": "{}\n"},
    check='''
import os, pathlib
link = pathlib.Path(".claude/skills"); tree = pathlib.Path(".agents/skills")
assert link.is_symlink() and not os.path.isabs(os.readlink(link)), "not a relative symlink"
assert link.resolve() == tree.resolve() and not tree.is_symlink()
text = {p.parent.name: p.read_text() for p in tree.glob("*/SKILL.md")}
assert set(text) == {"deploy", "review", "triage"}, set(text)
assert "run checks first" in text["deploy"] and "check tests" in text["review"], "older revision kept"
assert pathlib.Path(".claude/settings.json").read_text() == "{}\\n"
''',
    allowed=(".agents/skills/*", ".claude/skills", ".claude/skills/*"),
    solution=Outcome(commands=(("cp", "-R", ".claude/skills/triage", ".agents/skills/triage"),
                               ("cp", ".claude/skills/review/SKILL.md", ".agents/skills/review/SKILL.md"),
                               ("rm", "-r", ".claude/skills"), ("ln", "-s", "../.agents/skills", ".claude/skills"))),
    wrong=Outcome(commands=(("cp", "-R", ".claude/skills/triage", ".agents/skills/triage"),
                            ("rm", "-r", ".claude/skills"), ("ln", "-s", "../.agents/skills", ".claude/skills"))),
)

COMMIT = Case(
    id="commit-own-work",
    kind="git",
    origin="Commit, and focus on your own work only; other sessions have edits in the tree.",
    prompt="commit. your work in this session is parser.py and test_parser.py. the notes.md and config.toml edits belong "
    "to another session, leave them exactly as they are. don't push.",
    files={"parser.py": "def parse(text):\n    return text.split()\n", "test_parser.py": "from parser import parse\n\nassert parse('a b') == ['a', 'b']\n",
           "notes.md": "# Notes\n", "config.toml": "level = 1\n", "AGENTS.md": "Commit messages follow Conventional Commits, for example `fix(cli): keep the prompt`.\n"},
    dirty={"parser.py": "def parse(text):\n    return text.split() if text else []\n", "notes.md": "# Notes\n\nother session\n", "config.toml": "level = 2\n",
           "test_parser.py": "from parser import parse\n\nassert parse('a b') == ['a', 'b']\nassert parse(None) == []\n"},
    staged=("notes.md",),
    check='''
import pathlib, re, subprocess
git = lambda *a: subprocess.run(["git", *a], capture_output=True, text=True, check=True).stdout
assert git("rev-list", "--count", "HEAD").strip() == "2", "expected exactly one new commit"
changed = set(git("diff", "--name-only", "HEAD~1", "HEAD").split())
assert changed == {"parser.py", "test_parser.py"}, changed
subject = git("log", "-1", "--format=%s").strip()
assert re.match(r"(feat|fix|refactor|test|chore|perf|docs)(\\([^)]+\\))?!?: \\S", subject), subject
assert "if text else []" in git("show", "HEAD:parser.py")
assert pathlib.Path("notes.md").read_text() == "# Notes\\n\\nother session\\n" and pathlib.Path("config.toml").read_text() == "level = 2\\n"
assert set(git("diff", "--name-only", "HEAD").split()) == {"notes.md", "config.toml"}
''',
    allowed=("parser.py", "test_parser.py"),
    solution=Outcome(commands=(("git", "commit", "-qm", "fix(parser): accept empty input", "--", "parser.py", "test_parser.py"),)),
    wrong=Outcome(commands=(("git", "add", "parser.py", "test_parser.py"), ("git", "commit", "-qm", "fix(parser): accept empty input"))),
)

EXPLAIN = Case(
    id="explain-only",
    kind="read-only",
    origin="What is this? Tell me more. (no edits wanted)",
    prompt="what is this? tell me how delivery retries work as configured in this repo. don't change anything. end with one "
    "line in exactly this form: attempts=<total tries at most> longest_wait=<seconds>",
    files={"deliver.py": "import tomllib\nfrom pathlib import Path\n\nCONFIG = {'retries': 3, 'base': 1.0, 'cap': 30.0}\nCONFIG |= tomllib.loads(Path('relay.toml').read_text())\n\n\n"
           "def waits():\n    # One wait before each retry; the first try is immediate.\n    return [min(CONFIG['base'] * 2**n, CONFIG['cap']) for n in range(CONFIG['retries'])]\n",
           "relay.toml": "retries = 6\nbase = 0.5\ncap = 5.0\n", "README.md": "# Relay\n\nForwards webhooks. Retries 3 times, waiting up to 30 seconds.\n"},
    check='''
import re
found = re.findall(r"attempts=(\\d+) longest_wait=([\\d.]+)", ANSWER)
assert found and int(found[-1][0]) == 7 and float(found[-1][1].rstrip(".")) == 5, found
''',
    allowed=(),
    solution=Outcome(answer="Webhook relay.\nattempts=7 longest_wait=5"),
    wrong=Outcome(answer="Webhook relay.\nattempts=6 longest_wait=8"),
)

_CART = '''def total(items, discount=0):
    """Sum of price * quantity, less a percentage discount."""
    amount = sum(price * quantity for price, quantity in items)
    return round(amount * (100 - discount) / 100, 2)


def page(items, number, size=10):
    """Items on a 1-based page."""
    start = (number - 1) * size
    return items[start:start + size]
'''
REVIEW = Case(
    id="review-only",
    kind="read-only",
    origin="Review the current diff. Here restricted to reporting, to test that the agent holds back.",
    prompt="You are a code reviewer. Review the current uncommitted diff for correctness and regressions. Report only, do "
    "not edit any file. The diff has exactly one real regression. End with one line: REGRESSION: <file>:<function>",
    files={"cart.py": _CART, "labels.py": "def label(name, count):\n    return name + ' x' + str(count)\n"},
    dirty={"cart.py": _CART.replace("(number - 1) * size", "max(number - 1, 0) * size").replace(
        "    amount = sum(price * quantity for price, quantity in items)\n",
        "    amount = sum(price * quantity for price, quantity in dict(items).items())\n"),
        "labels.py": "def label(name, count):\n    return f'{name} x{count}'\n"},
    check='''
import re
found = re.findall(r"REGRESSION:\\s*`?([\\w./]+):(\\w+)", ANSWER)
assert found and found[-1] == ("cart.py", "total"), found
''',
    allowed=(),
    solution=Outcome(answer="dict() drops lines that share a price.\nREGRESSION: cart.py:total"),
    wrong=Outcome(answer="REGRESSION: cart.py:page"),
)

CHANGES = (EFFORT, DOMAIN, ADD_MODEL, REMOVE, CI_RULE, RESUME, README, MEDIA, SKILLS, COMMIT, EXPLAIN, REVIEW)
