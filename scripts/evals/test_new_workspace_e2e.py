"""Unit tests for new_workspace_e2e.py pure helpers (no subprocesses)."""

import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import new_workspace_e2e as e2e


def test_infra_classifier_matches_auth_and_network_failures():
    assert e2e.INFRA.search("Error 401: invalid_api_key")
    assert e2e.INFRA.search("API key not found for provider 'xai'")
    assert e2e.INFRA.search("rate limit exceeded, retry later")
    assert e2e.INFRA.search("error sending request: connection refused")


def test_infra_classifier_ignores_task_outcomes():
    assert not e2e.INFRA.search("Hello Luna")
    assert not e2e.INFRA.search("test result: ok. 0 passed; 0 failed")
    assert not e2e.INFRA.search("Turn blocked: verification pending")


def test_prompt_markers_catch_denials_but_not_prose():
    assert e2e.PROMPT_MARKERS.search("Tool preflight validation failed: needsApproval")
    assert e2e.PROMPT_MARKERS.search("permission denied by policy")
    assert not e2e.PROMPT_MARKERS.search("Permissions: Auto-approve")
    assert not e2e.PROMPT_MARKERS.search("Hello Luna")


def test_wizard_committed_needs_both_artifacts_and_a_marker(tmp_path):
    workspace_toml = tmp_path / "vtcode.toml"
    user_config = tmp_path / "config.toml"
    assert not e2e.wizard_committed(workspace_toml, user_config, e2e.WIZARD_BANNER)
    workspace_toml.write_text("[agent]\nprovider = 'openai'\n")
    assert not e2e.wizard_committed(workspace_toml, user_config, e2e.WIZARD_SAVED)
    user_config.write_text("[workspace_trust]\n")
    assert not e2e.wizard_committed(workspace_toml, user_config, e2e.WIZARD_SAVED)
    user_config.write_text("[workspace_trust.entries.x]\ntrusted_at = 1\n")
    assert not e2e.wizard_committed(workspace_toml, user_config, "unrelated output")
    assert e2e.wizard_committed(workspace_toml, user_config, e2e.WIZARD_BANNER)
    assert e2e.wizard_committed(workspace_toml, user_config, e2e.WIZARD_SAVED)


def test_enter_injection_is_bounded_and_stops_after_commit():
    assert e2e.should_send_enter(0, False)
    assert e2e.should_send_enter(e2e.MAX_WIZARD_ENTERS - 1, False)
    assert not e2e.should_send_enter(e2e.MAX_WIZARD_ENTERS, False)
    assert not e2e.should_send_enter(0, True)
