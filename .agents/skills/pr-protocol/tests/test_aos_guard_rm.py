"""aos-guard-rm.py: the PreToolUse hook that refuses to delete the shared Claude temp root."""
from __future__ import annotations

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

HOOK = Path(__file__).resolve().parents[1] / "scripts" / "aos-guard-rm.py"
TMPDIR = "/var/folders/ab/cd1234/T/"
SESSION = "/private/tmp/claude-501/-Users-me-code-app/0b9f6c3e-1a2b-4c5d-8e7f-001122334455"


def run(command: str, *, cwd: str = "/Users/me/code/app", tool: str = "Bash", raw: str | None = None):
    env = {**os.environ, "TMPDIR": TMPDIR, "HOME": "/Users/me"}
    payload = raw if raw is not None else json.dumps(
        {"hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": {"command": command}, "cwd": cwd}
    )
    out = subprocess.run([sys.executable, str(HOOK)], input=payload, capture_output=True, text=True, env=env)
    assert out.returncode == 0, out.stderr
    return json.loads(out.stdout)["hookSpecificOutput"] if out.stdout.strip() else None


DENIED = [
    "rm -rf /tmp/claude-501",  # the incident
    "rm -rf /private/tmp/claude-501/",
    "rm -r -f //tmp//claude-501",
    "rm -fr /tmp/claude-501/-Users-me-code-app",
    f"rm --recursive --force {SESSION}",
    f"rm -rf {SESSION}/",
    "rm /tmp/claude-501",
    "sudo rm -rf /tmp",
    "sudo -u root rm -rf /private/tmp",
    "command rm -rf /tmp/claude-501",
    "/bin/rm -rf /tmp/claude-501",
    "env FOO=1 rm -rf /tmp/claude-501",
    "rm -rf \"$TMPDIR\"",
    "rm -rf ${TMPDIR}",
    f"rm -rf {TMPDIR}",
    f"rm -rf {TMPDIR}claude-501/x",
    "rm -rf /",
    "rm -rf /private",
    "rm -rf /tmp/claude-501/x/..",
    # globs
    "rm -rf /tmp/claude-*",
    "rm -rf /tmp/claude-*/*",
    "rm -rf /tmp/*",
    "rm -rf /private/tmp/claude-501/*/*",
    "rm -rf /tmp/claude-[0-9]*",
    "rm -rf $TMPDIR/*",
    # rmdir, unlink, find
    "rmdir /tmp/claude-501/-Users-me-code-app",
    "find /tmp/claude-501 -type f -delete",
    "find /private/tmp -name 'claude-*' -exec rm -rf {} +",
    "find -L /tmp/claude-501/-Users-me-code-app -mindepth 1 -execdir /bin/rm -f {} \\;",
    "find / -name foo -delete",
    # lists, pipes, shells
    "echo hi && rm -rf /tmp/claude-501",
    "false || rm -rf /tmp/claude-501",
    "ls; rm -rf /tmp/claude-501",
    "ls | rm -rf /tmp/claude-501",
    "echo start\nrm -rf /tmp/claude-501\necho done",
    "rm -rf /tmp/claude-501 2>/dev/null",
    "bash -c 'rm -rf /tmp/claude-501'",
    "sh -lc \"cd /tmp && rm -rf claude-501\"",
    "eval 'rm -rf /tmp/claude-501'",
    "(rm -rf /tmp/claude-501)",
    "cd /tmp && rm -rf claude-501",
    "cd /private/tmp/claude-501 && rm -rf ./*",
    "xargs rm -rf /tmp/claude-501",
]


@pytest.mark.parametrize("command", DENIED)
def test_denies_deleting_the_temp_root(command):
    out = run(command)
    assert out is not None, command
    assert out["hookEventName"] == "PreToolUse"
    assert out["permissionDecision"] == "deny"
    assert "aos-guard-rm: refused" in out["permissionDecisionReason"]


def test_denies_a_relative_path_from_the_payload_cwd():
    assert run("rm -rf ../..", cwd=SESSION + "/scratchpad")["permissionDecision"] == "deny"


ALLOWED = [
    f"rm -rf {SESSION}/scratchpad/foo",
    f"rm -rf {SESSION}/scratchpad",
    f"rm -rf {SESSION}/scratchpad/*",
    f"rm -f {SESSION}/tasks/b1x2.output",
    f"find {SESSION}/scratchpad -name '*.log' -delete",
    f"rmdir {SESSION}/scratchpad/empty",
    "rm -rf /tmp/claude-notes.md",
    "rm -rf /tmp/foo.txt /tmp/build-cache",
    f"rm -rf {TMPDIR}pytest-of-me",
    "rm -rf ./target node_modules",
    "find /tmp/claude-501 -name '*.output'",
    "ls -la /tmp/claude-501",
    "du -sh /tmp/claude-*",
    "git commit -m 'never rm -rf /tmp/claude-501'",
    "echo 'rm -rf /tmp' > notes.txt",
    "grep -rn 'rm -rf /tmp/claude-501' .",
    "cat > notes.md <<'EOF'\nrm -rf /tmp/claude-501\nEOF\necho ok",
    "",
]


@pytest.mark.parametrize("command", ALLOWED)
def test_allows_other_commands(command):
    assert run(command) is None, command


def test_relative_cleanup_inside_the_scratchpad_is_allowed():
    assert run("rm -rf foo bar/*", cwd=SESSION + "/scratchpad") is None


def test_other_tools_are_not_read():
    assert run("rm -rf /tmp/claude-501", tool="Write") is None


@pytest.mark.parametrize("raw", ["", "not json", "[]"])
def test_fails_open_on_bad_input(raw):
    assert run("", raw=raw) is None
