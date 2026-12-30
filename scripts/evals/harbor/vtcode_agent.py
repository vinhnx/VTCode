"""Harbor agent that runs a local VT Code Linux binary with the settings Leaderboard Lite uses for it.

Source: the public run config for `vtcode` 0.191.1 in the harness-hub/harness-leaderboard bucket.
"""

from __future__ import annotations

import os
from pathlib import Path
from typing import override

from harbor.agents.installed.base import BaseInstalledAgent
from harbor.environments.base import BaseEnvironment
from harbor.models.agent.context import AgentContext

from compare import MODEL, lite_config

HOME = "/opt/vtcode-eval"
TASK_FILE = "/tmp/vtcode-eval-task.md"
BINARY = f"{HOME}/vtcode"


class VtCode(BaseInstalledAgent):
    """`binary` is the Linux executable to test and `base_url` is the meter as the container reaches it."""

    def __init__(self, *args, binary: str, base_url: str, **kwargs):
        super().__init__(*args, **kwargs)
        self._binary = Path(binary)
        self._meter_url = base_url

    @staticmethod
    @override
    def name() -> str:
        return "vtcode"

    @override
    def get_version_command(self) -> str | None:
        return f"{BINARY} --version | head -n 1"

    @override
    async def install(self, environment: BaseEnvironment) -> None:
        await self.exec_as_root(environment, f"mkdir -p {HOME}/config {HOME}/data /logs/agent && chmod -R 777 {HOME}")
        await environment.upload_file(self._binary, BINARY)
        await self.exec_as_root(environment, f"chmod 755 {BINARY}")
        files = {"vtcode.toml": lite_config(self._meter_url), "update.toml": "check_interval_hours = 0\n"}
        for filename, content in files.items():
            await self._upload_config_text(
                environment, content=content, remote_path=f"{HOME}/config/{filename}", filename=filename
            )

    @override
    async def run(self, instruction: str, environment: BaseEnvironment, context: AgentContext) -> None:
        await self._upload_config_text(environment, content=instruction, remote_path=TASK_FILE, filename="task.md")
        # The exit status is recorded, not raised: a run that stops early is still graded on what it committed.
        await self.exec_as_agent(
            environment,
            f"{BINARY} exec --json --last-message-file /logs/agent/vtcode-last-message.txt - < {TASK_FILE} "
            "> /logs/agent/vtcode-events.jsonl 2> /logs/agent/vtcode-stderr.txt; "
            "echo $? > /logs/agent/vtcode-exit-status; "
            "cp -r .vtcode/sessions /logs/agent/vtcode-sessions 2>/dev/null || true",
            env={
                "HLB_VTCODE_API_KEY": os.environ["VTCODE_EVAL_METER_TOKEN"],
                "VTCODE_CONFIG": f"{HOME}/config",
                "VTCODE_DATA": f"{HOME}/data",
                "VTCODE_TRUST_WORKSPACE": "full-auto",
                "VTCODE_TRUST_WORKSPACE_QUIET": "1",
            },
        )
        context.metadata = {"model": MODEL}
