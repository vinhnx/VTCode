#!/usr/bin/env python3
"""Release artifact contracts, using only the standard library."""

import os
import re
import shutil
import subprocess
import tarfile
import tempfile
import textwrap
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RELEASE = (ROOT / ".github/workflows/build-linux-windows.yml").read_text()


def job(text, name):
    match = re.search(
        rf"^  {re.escape(name)}:\n(.*?)(?=^  [\w-]+:|\Z)", text, re.M | re.S
    )
    if match is None:
        raise AssertionError(f"missing job: {name}")
    return match.group(1)


def step_script(block, name):
    step = re.search(
        rf"^      - name: {re.escape(name)}\n(.*?)(?=^      - |\Z)", block, re.M | re.S
    )
    if step is None:
        raise AssertionError(f"missing step: {name}")
    return textwrap.dedent(step.group(1).split("        run: |\n", 1)[1])


def global_allocator_cfg(source, allocator):
    """Return the `cfg(...)` of a global allocator static, if any."""
    match = re.search(
        rf"#\[cfg\((?P<cfg>[^\n]+)\)\]\s*#\[global_allocator\]\s*"
        rf"static GLOBAL: {re.escape(allocator)}",
        source,
    )
    return match.group("cfg") if match else None


def musl_safe_allocator_cfg(cfg):
    """Mimalloc must stay active on every target and feature combination."""
    return (
        cfg is not None
        and 'not(feature = "profiling")' in cfg
        and 'not(feature = "allocator-jemalloc")' in cfg
        and "target_env" not in cfg
        and "target_os" not in cfg
        # `not(unix)` is safe; a bare `unix` would drop mimalloc on Windows.
        and re.search(r"(?<!not\()\bunix\b", cfg) is None
    )


def jemalloc_build_condition(line):
    """Return the condition gating `allocator-jemalloc` in a build command."""
    match = re.search(
        r"\$\{\{(?P<condition>[^{}]*?)&& ' --features allocator-jemalloc' \|\| '' \}\}",
        line,
    )
    return match.group("condition").strip() if match else None


class CiLoadTests(unittest.TestCase):
    def test_musl_release_build_command_and_wiring(self):
        # musl's stock allocator contends badly across allocator-heavy threads
        # (up to 700x in synthetic benchmarks). The shipped musl artifact must
        # keep mimalloc, which VT Code selects unconditionally rather than only
        # under `target_env = "musl"`:
        # https://nickb.dev/blog/default-musl-allocator-considered-harmful-to-performance/
        # This test is cargo-free: the fast governance gate runs on cold caches.
        cross = job(RELEASE, "build-linux")
        self.assertIn("x86_64-unknown-linux-musl", cross)
        build_line = next(
            line for line in cross.splitlines() if "run: cross build" in line
        )
        # musl is the only cross target left, and it must stay on mimalloc:
        # appending the jemalloc feature here would change the shipped musl
        # allocator without touching the allocator cfg the rest of this test
        # pins.
        self.assertNotIn(
            "allocator-jemalloc",
            build_line,
            "musl must not enable jemalloc; it ships mimalloc",
        )
        gnu_line = next(
            line for line in cross.splitlines() if "run: cargo auditable build" in line
        )
        self.assertIn(
            "--features allocator-jemalloc",
            gnu_line,
            "the natively built aarch64-gnu target keeps jemalloc",
        )

        cfg = global_allocator_cfg(
            (ROOT / "src/allocator.rs").read_text(), "mimalloc::MiMalloc"
        )
        self.assertTrue(
            musl_safe_allocator_cfg(cfg),
            f"the binary must select mimalloc on every target: {cfg}",
        )

        dependencies = (
            (ROOT / "Cargo.toml")
            .read_text()
            .split("[dependencies]", 1)[1]
            .split("\n[", 1)[0]
        )
        self.assertIn("mimalloc = { workspace = true }", dependencies)
        workspace = (
            (ROOT / "Cargo.toml")
            .read_text()
            .split("[workspace.dependencies]", 1)[1]
            .split("\n[", 1)[0]
        )
        self.assertIn(
            'mimalloc = { version = "0.1", default-features = false }', workspace
        )

    def test_musl_guards_reject_drifting_allocator_and_build_condition(self):
        # Each negative input differs from the passing input by exactly one
        # variable, so a `False` can only come from the drift being named.
        base = 'all(not(feature = "allocator-jemalloc"), not(feature = "profiling"){extra})'
        self.assertTrue(musl_safe_allocator_cfg(base.format(extra="")))
        for extra in (', target_env = "musl"', ', target_os = "linux"', ", unix"):
            with self.subTest(extra=extra):
                self.assertFalse(musl_safe_allocator_cfg(base.format(extra=extra)))
        self.assertFalse(musl_safe_allocator_cfg(None))

        gnu_only = "run: cross build ${{ endsWith(matrix.target, 'linux-gnu') && ' --features allocator-jemalloc' || '' }}"
        extended = "run: cross build ${{ endsWith(matrix.target, 'linux-gnu') || endsWith(matrix.target, 'linux-musl') && ' --features allocator-jemalloc' || '' }}"
        self.assertEqual(
            jemalloc_build_condition(gnu_only).replace(" ", ""),
            "endsWith(matrix.target,'linux-gnu')",
        )
        self.assertNotEqual(
            jemalloc_build_condition(extended).replace(" ", ""),
            "endsWith(matrix.target,'linux-gnu')",
        )
        self.assertIsNone(jemalloc_build_condition("run: cross build --locked"))

    def test_allocator_benchmark_mirrors_binary_selection(self):
        binary = (ROOT / "src/allocator.rs").read_text()
        bench = (ROOT / "benches/allocator_throughput.rs").read_text()
        for allocator in ("tikv_jemallocator::Jemalloc", "mimalloc::MiMalloc"):
            with self.subTest(allocator=allocator):
                self.assertEqual(
                    global_allocator_cfg(bench, allocator),
                    global_allocator_cfg(binary, allocator),
                    "the benchmark must measure the allocator the binary ships",
                )

    def test_musl_dependency_graph_resolves_mimalloc_without_jemalloc(self):
        # Resolved-graph verification needs registry metadata, so it lives in
        # `check.sh contracts`, not in the cargo-free fast governance gate.
        tree = subprocess.run(
            [
                "cargo",
                "tree",
                "--locked",
                "--target",
                "x86_64-unknown-linux-musl",
                "-p",
                "vtcode",
                "--prefix",
                "none",
            ],
            cwd=ROOT,
            capture_output=True,
            text=True,
            timeout=60,
        )
        self.assertEqual(tree.returncode, 0, tree.stderr)
        self.assertIn("mimalloc v", tree.stdout)
        self.assertNotIn(
            "tikv-jemallocator v",
            tree.stdout,
            "the default musl release build must not pull in opt-in jemalloc",
        )

    def test_release_keeps_every_target_and_man_dependency(self):
        native = job(RELEASE, "build-linux-gnu")
        cross = job(RELEASE, "build-linux")
        windows = job(RELEASE, "build-windows")
        targets = re.findall(r"^          - ([\w-]+)\s*$", native + cross, re.M)
        self.assertCountEqual(
            targets,
            [
                "x86_64-unknown-linux-gnu",
                "x86_64-unknown-linux-musl",
                "aarch64-unknown-linux-gnu",
            ],
        )
        # deny.toml audits every shipped target: the release build matrix must
        # stay a subset of the cargo-deny [graph] targets (macOS targets come
        # from desktop-macos.yml and scripts/release.sh, not this matrix).
        graph_section = (
            (ROOT / "deny.toml").read_text().split("[graph]", 1)[1].split("\n[", 1)[0]
        )
        deny_targets = set(re.findall(r'"([\w-]+)"', graph_section))
        self.assertTrue(
            set(targets).issubset(deny_targets),
            f"deny.toml [graph] targets must cover the release build matrix; "
            f"missing: {sorted(set(targets) - deny_targets)}",
        )
        self.assertNotRegex(
            cross,
            r"^\s+needs:",
            "cross builds must start immediately, not idle on build-linux-gnu",
        )
        self.assertIn("name: man-pages", native)
        self.assertIn("Download man pages", cross)
        # Packaging depends on the shared artifact; the fetch must retry and
        # fail closed instead of silently producing an archive without man pages.
        man_step = step_script(cross, "Download man pages")
        # Poll the API for existence instead of scraping `gh` stderr: a missing
        # artifact and a real 404 both exit non-zero, so message matching cannot
        # tell "wait" from "give up".
        self.assertIn("/actions/runs/${GITHUB_RUN_ID}/artifacts", man_step)
        self.assertIn("grep -qx man-pages", man_step)
        self.assertNotIn("2>&1) &&", man_step, "do not classify errors from stderr")
        self.assertIn("/actions/runs/${GITHUB_RUN_ID}/jobs", man_step)
        self.assertIn("Build (x86_64-unknown-linux-gnu)", man_step)
        self.assertIn('.status == "completed" and .conclusion != "success"', man_step)
        # Bounded wait: 40 attempts, no sleep after the final one.
        self.assertIn("seq 1 40", man_step)
        self.assertIn("sleep 15", man_step)
        self.assertIn('if [[ "$i" -lt 40 ]]', man_step)
        # Never package an empty artifact, and never merge stale extractions.
        self.assertIn("rm -rf man", man_step)
        self.assertIn("man-pages artifact contained no pages", man_step)
        self.assertIn("exit 1", man_step)
        # GET .../actions/artifacts requires the `actions` scope.
        self.assertIn("actions: read", cross)
        self.assertIn("--target x86_64-pc-windows-msvc", windows)
        # Release builds embed dependency audit data (cargo-auditable) and stay
        # --locked, never --frozen: --frozen implies --offline, which breaks
        # prefix-hit cache restores lacking index metadata.
        self.assertIn("cargo auditable build --locked", native)
        self.assertIn("cargo auditable build --locked", windows)
        windows_build_line = windows.split("        run: cargo auditable build", 1)[
            1
        ].splitlines()[0]
        self.assertNotIn("--frozen", windows_build_line)
        self.assertNotIn("mlugg/setup-zig", RELEASE)
        self.assertNotIn("  gen-man:", RELEASE)

    def run_man_page_download(
        self,
        *,
        artifact_ready_at,
        producer_state,
        has_man_page=True,
        fail_endpoint="",
    ):
        script = step_script(job(RELEASE, "build-linux"), "Download man pages")
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            tools = root / "bin"
            tools.mkdir()
            gh = tools / "gh"
            gh.write_text(
                r"""#!/usr/bin/env bash
set -eu
if [[ "$1" == api ]]; then
  case "$3" in
    */artifacts)
      count_file="$GH_STUB_DIR/artifact-count"
      count=$(cat "$count_file" 2>/dev/null || printf 0)
      count=$((count + 1))
      printf "%s\n" "$count" > "$count_file"
      [[ "$GH_API_FAIL_ENDPOINT" != artifacts ]] || exit 7
      if [[ "$GH_ARTIFACT_READY_AT" -gt 0 && "$count" -ge "$GH_ARTIFACT_READY_AT" ]]; then
        printf "man-pages\n"
      fi
      ;;
    */jobs)
      [[ "$GH_API_FAIL_ENDPOINT" != jobs ]] || exit 8
      if [[ "$GH_PRODUCER_STATE" == completed$'\t'* ]]; then
        conclusion="${GH_PRODUCER_STATE#*$'\t'}"
        [[ "$conclusion" == success ]] || printf "%s\n" "$conclusion"
      fi
      ;;
    *) exit 90 ;;
  esac
elif [[ "$1" == run && "$2" == download ]]; then
  shift 2
  while [[ $# -gt 0 ]]; do
    if [[ "$1" == --dir ]]; then dir="$2"; shift 2; else shift; fi
  done
  mkdir -p "$dir/man1"
  if [[ "$GH_HAS_MAN_PAGE" == true ]]; then printf "test\n" > "$dir/man1/vtcode.1"; fi
else
  exit 91
fi
"""
            )
            gh.chmod(0o755)
            sleep = tools / "sleep"
            sleep.write_text(
                r"""#!/usr/bin/env bash
printf "%s\n" "$*" >> "$GH_STUB_DIR/sleep-count"
"""
            )
            sleep.chmod(0o755)
            stub_dir = root / "stub-state"
            stub_dir.mkdir()
            environment = os.environ.copy()
            environment.update(
                {
                    "PATH": f"{tools}{os.pathsep}{environment['PATH']}",
                    "GH_STUB_DIR": str(stub_dir),
                    "GH_ARTIFACT_READY_AT": str(artifact_ready_at),
                    "GH_PRODUCER_STATE": producer_state,
                    "GH_HAS_MAN_PAGE": "true" if has_man_page else "false",
                    "GH_API_FAIL_ENDPOINT": fail_endpoint,
                    "GITHUB_REPOSITORY": "example/project",
                    "GITHUB_RUN_ID": "12345",
                }
            )
            result = subprocess.run(
                ["bash", "-eu", "-c", script],
                cwd=root,
                check=False,
                env=environment,
                capture_output=True,
                text=True,
            )
            artifact_count = stub_dir / "artifact-count"
            sleep_count = stub_dir / "sleep-count"
            return {
                "process": result,
                "artifact_attempts": (
                    int(artifact_count.read_text()) if artifact_count.exists() else 0
                ),
                "sleep_calls": (
                    len(sleep_count.read_text().splitlines())
                    if sleep_count.exists()
                    else 0
                ),
                "page_exists": (root / "man/man1/vtcode.1").is_file(),
            }

    def test_cross_download_retries_and_fails_fast_when_gnu_producer_fails(self):
        result = self.run_man_page_download(
            artifact_ready_at=2,
            producer_state="in_progress\t",
        )
        self.assertEqual(result["process"].returncode, 0, result["process"].stderr)
        self.assertEqual(result["artifact_attempts"], 2)
        self.assertEqual(result["sleep_calls"], 1)
        self.assertTrue(result["page_exists"])

        result = self.run_man_page_download(
            artifact_ready_at=0,
            producer_state="completed\tfailure",
        )
        self.assertEqual(result["process"].returncode, 1)
        self.assertEqual(result["artifact_attempts"], 1)
        self.assertEqual(result["sleep_calls"], 0)
        self.assertFalse(result["page_exists"])
        self.assertIn("finished with conclusion 'failure'", result["process"].stderr)

    def test_cross_download_fails_closed_for_api_errors_and_empty_artifacts(self):
        result = self.run_man_page_download(
            artifact_ready_at=0,
            producer_state="in_progress\t",
            fail_endpoint="artifacts",
        )
        self.assertEqual(result["process"].returncode, 7)
        self.assertEqual(result["artifact_attempts"], 1)
        self.assertEqual(result["sleep_calls"], 0)

        result = self.run_man_page_download(
            artifact_ready_at=1,
            producer_state="in_progress\t",
            has_man_page=False,
        )
        self.assertEqual(result["process"].returncode, 1)
        self.assertEqual(result["artifact_attempts"], 1)
        self.assertEqual(result["sleep_calls"], 0)
        self.assertFalse(result["page_exists"])
        self.assertIn("man-pages artifact contained no pages", result["process"].stderr)

    def test_compiler_cache_is_explicit_and_excludes_cross_containers(self):
        defaults = re.findall(
            r"      compiler_cache_pilot:\n(.*?)(?=^      \w|^\S)", RELEASE, re.M | re.S
        )
        self.assertEqual(len(defaults), 2)
        self.assertTrue(all("default: false" in block for block in defaults))
        for name in ("build-linux-gnu", "build-windows"):
            block = job(RELEASE, name)
            self.assertIn("inputs.compiler_cache_pilot && 'sccache' || ''", block)
            self.assertIn("sccache --show-stats", block)
        self.assertNotIn("sccache", job(RELEASE, "build-linux"))

    def test_new_and_old_release_tags_generate_pages_and_propagate_failures(self):
        script = step_script(
            job(RELEASE, "build-linux-gnu"),
            "Generate man pages from the release binary",
        )
        for mode in ("new", "old", "help-error", "generate-error"):
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                binary = root / "target/x86_64-unknown-linux-gnu/release-fast/vtcode"
                binary.parent.mkdir(parents=True)
                binary.write_text(
                    "#!/bin/bash\nset -eu\n"
                    + {
                        "new": 'if [[ "$*" == "man --help" ]]; then echo --all-pages; exit; fi\nprintf "%s\\n" "$*" > calls\nmkdir -p man/man1\necho native > man/man1/vtcode.1\n',
                        "old": 'echo "  --allowed-tools <TOOLS>  Global tool allow-list"\necho "  --all  Show all sessions"\n',
                        "help-error": "exit 7\n",
                        "generate-error": 'if [[ "$*" == "man --help" ]]; then echo --all-pages; exit; fi\nexit 9\n',
                    }[mode]
                )
                binary.chmod(0o755)
                prelude = 'cargo() { printf "%s\\n" "$*" > calls; mkdir -p man/man1; echo legacy > man/man1/vtcode.1; }\n'
                result = subprocess.run(
                    ["bash", "-eu", "-c", prelude + script],
                    cwd=root,
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(
                    result.returncode,
                    {"new": 0, "old": 0, "help-error": 7, "generate-error": 9}[mode],
                    result.stderr,
                )
                if mode in ("new", "old"):
                    self.assertEqual(
                        (root / "man/man1/vtcode.1").read_text().strip(),
                        "native" if mode == "new" else "legacy",
                    )
                    self.assertEqual(
                        (root / "calls").read_text().strip(),
                        "man --all-pages --output man/man1"
                        if mode == "new"
                        else "run --locked -p xtask -- gen-man --out-dir man/man1",
                    )
                else:
                    self.assertFalse(
                        (root / "calls").exists(),
                        "generation errors must not use legacy fallback",
                    )

    def test_linux_archives_include_binary_and_shared_pages(self):
        for name, target in [
            ("build-linux-gnu", "x86_64-unknown-linux-gnu"),
            ("build-linux", "aarch64-unknown-linux-gnu"),
        ]:
            with self.subTest(target=target), tempfile.TemporaryDirectory() as temp:
                root = Path(temp)
                binary = root / f"target/{target}/release-fast/vtcode"
                binary.parent.mkdir(parents=True)
                binary.write_bytes(b"expected-release-binary")
                man = root / "man/man1/vtcode.1"
                man.parent.mkdir(parents=True)
                man.write_text("expected-release-man-page")
                script = (
                    step_script(job(RELEASE, name), "Package")
                    .replace("${{ matrix.target }}", target)
                    .replace("${{ inputs.tag }}", "1.2.3")
                )
                # Package consumes the tag through the job-level `TAG` env var
                # (template-injection hardening), not a template expansion.
                subprocess.run(
                    ["bash", "-eu", "-c", script],
                    cwd=root,
                    check=True,
                    capture_output=True,
                    env={**os.environ, "TAG": "1.2.3"},
                )
                archive = root / f"vtcode-1.2.3-{target}.tar.gz"
                with tarfile.open(archive) as contents:
                    binary = contents.extractfile("./vtcode")
                    assert binary is not None, "archive must ship the vtcode binary"
                    self.assertEqual(binary.read(), b"expected-release-binary")
                    man_page = contents.extractfile("./man/man1/vtcode.1")
                    assert man_page is not None, "archive must ship the man page"
                    self.assertEqual(man_page.read(), b"expected-release-man-page")
                self.assertTrue((root / f"vtcode-1.2.3-{target}.sha256").is_file())

    def test_release_waits_for_tag_without_hardcoded_repo(self):
        """Every build job polls the tag by name and derives the repo from the runner."""
        self.assertEqual(RELEASE.count("name: Wait for tag to exist"), 3)
        self.assertEqual(
            RELEASE.count("https://github.com/${GITHUB_REPOSITORY}.git"), 3
        )
        self.assertNotIn("vinhnx/VTCode.git", RELEASE)

    def test_release_goes_public_after_every_upload(self):
        # Update checks announce a public release, and Homebrew links to its files.
        script = (ROOT / "scripts/release.sh").read_text()
        create = script.split('gh release create "$released_version"', 1)[1].split("; then", 1)[0]
        self.assertIn("--draft \\", create)
        self.assertEqual(script.count("--draft=false"), 0, "only publish_release makes a release public")
        steps = [
            'gh release create "$released_version"',
            'upload_release_asset_with_retry "$released_version"',
            'append_desktop_release_notes "$released_version"',
            'publish_release "$released_version"',
            'update_homebrew "$released_version"',
        ]
        script = script[script.index("\nmain() {") :]
        positions = [script.index(step) for step in steps]
        self.assertEqual(positions, sorted(positions))
        homebrew = script[script.index("# 5. Publish Homebrew tap") : positions[-1]]
        self.assertIn("\"$release_draft\" == 'false'", homebrew, "a draft has no public files to link to")

    def test_a_staged_release_is_published_without_new_files(self):
        script = (ROOT / "scripts/release.sh").read_text()
        body = script.split("publish_staged_release() {", 1)[1].split("\n}\n", 1)[0]
        for step in ("cargo ", "upload_release_asset", "release upload", "get_current_version"):
            self.assertNotIn(step, body, "publish the files that were checked, for the version that was named")
        steps = ["validate_uploaded_release", "publish_release", "update_homebrew"]
        positions = [body.index(f'{step} "$version"') for step in steps]
        self.assertEqual(positions, sorted(positions))
        self.assertEqual(script.count("publish_homebrew_tap"), 1, "only update_homebrew may move Homebrew")

    def test_release_commands_reject_the_wrong_version(self):
        def run(*args):
            return subprocess.run(
                ["bash", str(ROOT / "scripts/release.sh"), *args], capture_output=True, text=True, cwd=ROOT
            )

        self.assertNotEqual(run("--publish").returncode, 0, "publishing needs a named version")
        self.assertNotEqual(run("9.9.9", "--draft", "--publish", "--dry-run").returncode, 0, "opposite options")
        named = run("9.9.9", "--publish", "--dry-run")
        self.assertEqual(named.returncode, 0, named.stderr)
        self.assertIn("9.9.9", named.stdout)

    def test_scripts_do_not_pass_jq_arguments_to_gh(self):
        # `gh --jq` takes one expression. `--jq --arg name value` fails, and the release script hid the error for months.
        for path in sorted((ROOT / "scripts").glob("*.sh")):
            self.assertNotRegex(path.read_text(), r"--jq\s+--arg", path.name)

    def test_release_builds_macos_while_ci_runs(self):
        """The CI dispatch returns at once; Step 4 waits for the run after the local builds."""
        with tempfile.TemporaryDirectory() as tmp:
            for name in ("gh", "git", "sleep"):
                stub = Path(tmp) / name
                stub.write_text(f'#!/bin/bash\nprintf "%s\\n" "{name} $*" >> "$CALLS"\n')
                stub.chmod(0o755)
            calls = Path(tmp) / "calls"
            script = (
                "print_info() { :; }; print_success() { :; }; print_warning() { :; }; "
                f'source "{ROOT}/scripts/release-build.sh"; trigger_ci_builds 9.8.7 false'
            )
            env = {**os.environ, "PATH": f"{tmp}:{os.environ['PATH']}", "CALLS": str(calls)}
            subprocess.run(["bash", "-euo", "pipefail", "-c", script], env=env, check=True, timeout=20)
            self.assertEqual(
                calls.read_text().splitlines(),
                [
                    "git push origin --tags --no-verify",
                    "gh workflow run build-linux-windows.yml --field tag=9.8.7",
                ],
            )


class ZizmorGateTests(unittest.TestCase):
    """Guards the CI/local parity of the workflow static-analysis gate."""

    def setUp(self):
        self.verify = (ROOT / ".github/workflows/verify-lockfile.yml").read_text()
        self.local_gate = (ROOT / "scripts/check_zizmor.sh").read_text()
        self.check_sh = (ROOT / "scripts/check.sh").read_text()

    def test_pin_is_present_and_well_formed(self):
        version = re.search(r"^\s+ZIZMOR_VERSION:\s*(.+)$", self.verify, re.M)
        checksum = re.search(r"^\s+ZIZMOR_SHA256:\s*(.+)$", self.verify, re.M)
        assert version is not None, "zizmor version must be pinned in CI"
        assert checksum is not None, "zizmor download must be checksum-pinned"
        self.assertRegex(version.group(1).strip(), r"^\d+\.\d+\.\d+$")
        self.assertRegex(checksum.group(1).strip(), r"^[0-9a-f]{64}$")

    def test_local_gate_reads_version_from_ci_without_hardcoding_it(self):
        self.assertIn("ZIZMOR_VERSION", self.local_gate)
        self.assertIn("verify-lockfile.yml", self.local_gate)
        # A literal version here would silently drift from the CI pin.
        self.assertNotRegex(self.local_gate, r"zizmor@\d+\.\d+\.\d+")
        self.assertIn("--offline --no-progress --persona=regular .", self.local_gate)
        self.assertIn('"workflow-audit")', self.check_sh)
        self.assertIn("\t127)", self.check_sh)

    def test_local_gate_skips_with_distinct_code_when_tool_missing(self):
        """Contributors without uv get a skip, not a failing full gate."""
        with tempfile.TemporaryDirectory() as temp:
            bin_dir = Path(temp) / "bin"
            bin_dir.mkdir()
            for tool in ("bash", "sed", "tr", "head", "dirname"):
                resolved = shutil.which(tool)
                if resolved:
                    (bin_dir / tool).symlink_to(resolved)
            result = subprocess.run(
                [str(bin_dir / "bash"), str(ROOT / "scripts/check_zizmor.sh")],
                cwd=ROOT,
                capture_output=True,
                text=True,
                env={"PATH": str(bin_dir), "HOME": temp},
            )
            self.assertEqual(result.returncode, 127, result.stderr)
            self.assertIn("unavailable", result.stderr)

    def test_zizmor_no_inputs_exit_code_is_not_treated_as_skip(self):
        """Zizmor's exit 3 (no inputs) must fail the gate, not skip it.

        The local gate uses 127 for "tool unavailable"; reusing zizmor's code 3
        would make an empty/moved workflow collection fail open.
        """
        with tempfile.TemporaryDirectory() as temp:
            bin_dir = Path(temp) / "bin"
            bin_dir.mkdir()
            for tool in ("bash", "sed", "tr", "head", "dirname"):
                resolved = shutil.which(tool)
                if resolved:
                    (bin_dir / tool).symlink_to(resolved)
            fake_uvx = bin_dir / "uvx"
            fake_uvx.write_text(
                "#!/bin/bash\n"
                'for arg in "$@"; do [ "$arg" = "--version" ] && exit 0; done\n'
                "exit 3\n",
                encoding="utf-8",
            )
            fake_uvx.chmod(0o755)
            result = subprocess.run(
                [str(bin_dir / "bash"), str(ROOT / "scripts/check_zizmor.sh")],
                cwd=ROOT,
                capture_output=True,
                text=True,
                env={"PATH": str(bin_dir), "HOME": temp},
            )
            self.assertEqual(result.returncode, 3, result.stderr)
            self.assertNotIn("unavailable", result.stderr)

    def test_release_run_blocks_bind_tag_through_env(self):
        """The template-injection fix must survive release-workflow edits."""
        self.assertEqual(RELEASE.count("TAG: ${{ inputs.tag }}"), 3)
        bodies = []
        lines = RELEASE.splitlines()
        i = 0
        while i < len(lines):
            match = re.match(r"^(\s*)run: \|\s*$", lines[i])
            if not match:
                i += 1
                continue
            indent = len(match.group(1))
            i += 1
            body = []
            while i < len(lines):
                line = lines[i]
                if line.strip() and len(line) - len(line.lstrip()) <= indent:
                    break
                body.append(line)
                i += 1
            bodies.append("\n".join(body))
        self.assertGreaterEqual(len(bodies), 6)
        for body in bodies:
            self.assertNotIn("${{ inputs.tag }}", body)


if __name__ == "__main__":
    unittest.main()
