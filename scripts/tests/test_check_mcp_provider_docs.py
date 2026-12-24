"""Regression coverage for the out-of-scope MCP provider docs gate.

The risk is a policy gate that either blocks legitimate work or fails open on
the case it exists for. Each test builds a throwaway git repository so the
tracked-file and added-file discovery run against real git state, and the
provider keys are asymmetric (a grandfathered `sem` vs a new `specstream`) so a
constant answer cannot pass.
"""

import contextlib
import importlib.util
import io
import os
import subprocess
import sys
import tempfile
import unittest
from unittest import mock
from pathlib import Path

SCRIPTS = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location(
    "check_mcp_provider_docs", SCRIPTS / "check_mcp_provider_docs.py"
)
module = importlib.util.module_from_spec(spec)
sys.modules[spec.name] = module
spec.loader.exec_module(module)


class McpProviderDocsGateTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory(prefix="vtcode-mcp-gate-")
        self.root = Path(self._tmp.name)
        self.git("init", "-q", "-b", "main")
        self.git("config", "user.email", "test@example.com")
        self.git("config", "user.name", "Test")

    def tearDown(self):
        self._tmp.cleanup()

    def git(self, *args: str) -> None:
        subprocess.run(["git", *args], cwd=self.root, check=True, capture_output=True)

    def write(self, relative: str, text: str = "content\n") -> None:
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def commit_all(self, message: str = "baseline") -> None:
        # An empty tree cannot be committed, so always seed a tracked file. It is
        # unrelated to provider docs, which keeps the baseline honest.
        if not any(self.root.iterdir()) or not self._has_staged_or_tracked():
            self.write("README.md", "# fixture\n")
        self.git("add", "-A")
        self.git("commit", "-qm", message)

    def _has_staged_or_tracked(self) -> bool:
        result = subprocess.run(
            ["git", "diff", "--cached", "--name-only"],
            cwd=self.root,
            capture_output=True,
            text=True,
        )
        return bool(result.stdout.strip())

    def run_main(self) -> tuple[int, str]:
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            status = module.main(["--root", str(self.root)])
        return status, stderr.getvalue()

    def test_new_provider_guide_fails(self):
        self.write("docs/guides/sem-mcp.md")
        self.commit_all()
        self.write("docs/guides/specstream-mcp.md")
        status, stderr = self.run_main()
        self.assertEqual(status, 1)
        self.assertIn("docs/guides/specstream-mcp.md", stderr)

    def test_new_provider_example_fails(self):
        self.commit_all()
        self.write("docs/examples/specstream-mcp.toml")
        status, stderr = self.run_main()
        self.assertEqual(status, 1)
        self.assertIn("docs/examples/specstream-mcp.toml", stderr)

    def test_existing_provider_guide_edit_is_allowed(self):
        self.write("docs/guides/sem-mcp.md")
        self.write("docs/examples/sem-mcp.toml")
        self.commit_all()
        self.write("docs/guides/sem-mcp.md", "# improved\n")
        status, stderr = self.run_main()
        self.assertEqual((status, stderr), (0, ""))

    def test_generic_mcp_docs_are_allowed(self):
        self.commit_all()
        self.write("docs/guides/mcp-integration.md")
        self.write("docs/guides/mcp-interop.md")
        self.write("docs/mcp/mcp_integration_guide.md")
        status, stderr = self.run_main()
        self.assertEqual((status, stderr), (0, ""))

    def test_unrelated_guide_is_allowed(self):
        self.commit_all()
        self.write("docs/guides/how-to-write-tests.md")
        status, stderr = self.run_main()
        self.assertEqual((status, stderr), (0, ""))

    def test_staged_scope_sees_only_staged_additions(self):
        self.commit_all()
        self.write("docs/guides/specstream-mcp.md")
        self.git("add", "docs/guides/specstream-mcp.md")
        self.write("docs/guides/other-vendor-mcp.md")
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            status = module.main(["--root", str(self.root), "--staged"])
        self.assertEqual(status, 1)
        self.assertIn("specstream", stderr.getvalue())
        self.assertNotIn("other-vendor", stderr.getvalue())

    def test_committed_provider_guide_on_branch_fails(self):
        """The baseline is the base revision, not HEAD, so a branch addition fails."""
        self.write("docs/guides/sem-mcp.md")
        self.commit_all("base")
        self.git("checkout", "-q", "-b", "feature")
        self.write("docs/guides/specstream-mcp.md")
        self.git("add", "-A")
        self.git("commit", "-qm", "add provider")
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            status = module.main(["--root", str(self.root), "--base", "main"])
        self.assertEqual(
            status, 1, "a committed branch addition must not grandfather itself"
        )
        self.assertIn("specstream", stderr.getvalue())

    def test_rename_to_new_provider_identity_fails(self):
        """Without --no-renames the destination is reported as R, not A, and is missed."""
        self.write("docs/guides/sem-mcp.md")
        self.commit_all("base")
        self.git("checkout", "-q", "-b", "feature")
        self.git("mv", "docs/guides/sem-mcp.md", "docs/guides/specstream-mcp.md")
        self.git("commit", "-qm", "rename")
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            status = module.main(["--root", str(self.root), "--base", "main"])
        self.assertEqual(status, 1)
        self.assertIn("specstream", stderr.getvalue())

    def test_editing_an_existing_provider_guide_on_a_branch_passes(self):
        self.write("docs/guides/sem-mcp.md")
        self.commit_all("base")
        self.git("checkout", "-q", "-b", "feature")
        self.write("docs/guides/sem-mcp.md", "# improved\n")
        self.git("commit", "-qam", "edit")
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            status = module.main(["--root", str(self.root), "--base", "main"])
        self.assertEqual((status, stderr.getvalue()), (0, ""))

    def test_provider_key_ignores_non_provider_paths(self):
        self.assertIsNone(module._provider_key("docs/guides/mcp-integration.md"))
        self.assertIsNone(module._provider_key("docs/guides/sem-mcp-notes.md"))
        self.assertIsNone(module._provider_key("docs/other/sem-mcp.md"))
        self.assertEqual(module._provider_key("docs/guides/sem-mcp.md"), "sem")
        self.assertEqual(module._provider_key("docs/examples/sem-mcp.toml"), "sem")

    def test_new_docs_only_provider_guide_fails(self):
        """PR #840 shape: docs/providers/<vendor>.md with no code."""
        self.commit_all()
        self.write("docs/providers/infer.md")
        status, stderr = self.run_main()
        self.assertEqual(status, 1)
        self.assertIn("docs/providers/infer.md", stderr)

    def test_code_backed_provider_guide_is_allowed(self):
        """A built-in provider guide that ships with code documents itself."""
        self.commit_all()
        self.write("docs/providers/newbuiltin.md")
        self.write("crates/newbuiltin/src/lib.rs", "pub fn x() {}\n")
        status, stderr = self.run_main()
        self.assertEqual((status, stderr), (0, ""))

    def test_existing_provider_guide_edit_is_allowed(self):
        self.write("docs/providers/hopscotch.md")
        self.commit_all()
        self.write("docs/providers/hopscotch.md", "# improved\n")
        status, stderr = self.run_main()
        self.assertEqual((status, stderr), (0, ""))

    def test_generic_provider_guides_are_allowed(self):
        self.commit_all()
        self.write("docs/providers/provider_guides.md")
        self.write("docs/providers/local-servers.md")
        status, stderr = self.run_main()
        self.assertEqual((status, stderr), (0, ""))

    def test_resuffixed_mcp_guide_fails(self):
        self.commit_all()
        self.write("docs/guides/specstream-mcp-guide.md")
        status, stderr = self.run_main()
        self.assertEqual(status, 1)
        self.assertIn("specstream-mcp-guide", stderr)

    def test_nested_mcp_guide_fails(self):
        self.commit_all()
        self.write("docs/guides/vendors/specstream-mcp.md")
        status, stderr = self.run_main()
        self.assertEqual(status, 1)
        self.assertIn("vendors/specstream-mcp", stderr)

    def test_bare_example_toml_fails(self):
        self.commit_all()
        self.write("docs/examples/specstream.toml")
        status, stderr = self.run_main()
        self.assertEqual(status, 1)
        self.assertIn("docs/examples/specstream.toml", stderr)

    def test_mcp_guide_in_providers_dir_fails_even_with_code(self):
        """Code cannot grandfather an MCP guide; only LLM provider guides exempt."""
        self.commit_all()
        self.write("docs/providers/specstream-mcp.md")
        self.write("crates/specstream/src/lib.rs", "pub fn x() {}\n")
        status, stderr = self.run_main()
        self.assertEqual(status, 1)
        self.assertIn("specstream-mcp", stderr)

    def test_provider_key_covers_bypass_paths(self):
        self.assertEqual(module._provider_key("docs/providers/infer.md"), "infer")
        self.assertEqual(
            module._provider_key("docs/guides/infer-mcp-guide.md"), "infer"
        )
        self.assertEqual(
            module._provider_key("docs/guides/vendors/infer-mcp.md"), "infer"
        )
        self.assertEqual(module._provider_key("docs/examples/infer.toml"), "infer")
        self.assertEqual(module._provider_key("docs/providers/infer-mcp.md"), "infer")
        self.assertIsNone(module._provider_key("docs/providers/provider_guides.md"))
        self.assertIsNone(module._provider_key("docs/providers/local-servers.md"))
        self.assertIsNone(
            module._provider_key("docs/examples/background-subagent-demo.md")
        )

    def test_non_git_directory_is_an_error(self):
        with tempfile.TemporaryDirectory(prefix="vtcode-mcp-nogit-") as directory:
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                status = module.main(["--root", directory])
            self.assertEqual(status, 1)
            self.assertIn("not a git repository", stderr.getvalue())

    def test_missing_base_object_fails_closed(self):
        """A base SHA absent from the checkout must fail, not crash or pass."""
        self.commit_all()
        stderr = io.StringIO()
        with contextlib.redirect_stderr(stderr):
            status = module.main(
                ["--root", str(self.root), "--base", "0" * 40]
            )
        self.assertEqual(status, 1)
        self.assertIn("comparison base is unavailable", stderr.getvalue())

    def test_main_is_compared_with_its_previous_commit(self):
        # On main the merge-base is HEAD itself. Older guides are not additions, but one from the last commit is.
        with mock.patch.dict(os.environ, {module.BASE_SHA_ENV: ""}):
            self.commit_all("root")
            self.write("docs/guides/sem-mcp.md")
            self.commit_all("older guide")
            self.write("docs/faq.md")
            self.commit_all("unrelated")
            self.assertEqual(self.run_main()[0], 0)
            self.write("docs/guides/specstream-mcp.md")
            self.commit_all("new guide")
            status, stderr = self.run_main()
        self.assertEqual(status, 1)
        self.assertIn("specstream", stderr)
        self.assertNotIn("sem-mcp", stderr)

    def test_explicit_base_older_than_the_parent_is_used(self):
        with mock.patch.dict(os.environ, {module.BASE_SHA_ENV: ""}):
            self.commit_all("root")
            root = module._rev_parse(self.root, "HEAD")
            self.write("docs/guides/sem-mcp.md")
            self.commit_all("older guide")
            self.write("docs/faq.md")
            self.commit_all("unrelated")
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                status = module.main(["--root", str(self.root), "--base", root])
        self.assertEqual(status, 1)
        self.assertIn("sem-mcp", stderr.getvalue())

    def test_env_base_sha_is_used(self):
        """CI passes the PR base SHA via env; it must beat the local fallback."""
        self.write("docs/guides/sem-mcp.md")
        self.commit_all("base")
        base_sha = subprocess.run(
            ["git", "rev-parse", "HEAD"],
            cwd=self.root,
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()
        self.git("checkout", "-q", "-b", "feature")
        self.write("docs/guides/specstream-mcp.md")
        self.git("add", "-A")
        self.git("commit", "-qm", "add provider")
        stderr = io.StringIO()
        with mock.patch.dict(os.environ, {module.BASE_SHA_ENV: base_sha}):
            with contextlib.redirect_stderr(stderr):
                status = module.main(["--root", str(self.root)])
        self.assertEqual(status, 1)
        self.assertIn("specstream", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
