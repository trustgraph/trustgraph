"""pr-brief.sh hands every agent a unique body/scratch filename to write to."""
from __future__ import annotations

import os
import subprocess
import sys
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SCRIPT = SKILL / "scripts" / "pr-brief.sh"

# gh's own --template rendering lives in the real binary; the fake just
# echoes the template argument verbatim, which is enough to prove the
# reminder text (a literal, not a {{ }} field) reached the output.
FAKE_GH = f"#!{sys.executable}\n" + '''import sys
args = sys.argv[1:]
if args[:2] == ["pr", "view"]:
    if "--template" in args:
        sys.stdout.write(args[args.index("--template") + 1])
    elif "--jq" in args:
        sys.stdout.write("PR body text")
    sys.exit(0)
if args[:1] == ["api"]:
    sys.exit(0)
sys.exit(1)
'''


@pytest.fixture
def repo(tmp_path):
    run = lambda *a: subprocess.run(a, cwd=tmp_path, check=True, capture_output=True, text=True)
    run("git", "init", "-q", "-b", "main")
    run("git", "config", "user.email", "t@example.invalid")
    run("git", "config", "user.name", "t")
    (tmp_path / "seed").write_text("x\n")
    run("git", "add", "seed")
    run("git", "commit", "-qm", "seed")

    bin_dir = tmp_path / "bin"
    bin_dir.mkdir()
    gh = bin_dir / "gh"
    gh.write_text(FAKE_GH)
    gh.chmod(0o755)

    env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}")
    return tmp_path, env


def test_brief_tells_the_agent_to_name_its_body_file_uniquely(repo):
    tmp_path, env = repo
    out = tmp_path / "brief.md"
    proc = subprocess.run([str(SCRIPT), "1234", str(out)], cwd=tmp_path, env=env,
                          capture_output=True, text=True)
    assert proc.returncode == 0, proc.stderr
    text = out.read_text()
    assert "body-1234-<agent>.md" in text, (
        f"brief did not name a unique per-PR/per-agent filename:\n{text}")
    assert "never a generic name" in text


# The PR links #10 and #11. A comment on #10 folds #12 and #13 into it; the
# other comments, and #11's, fold nothing.
FOLD_GH = f"#!{sys.executable}\n" + '''import sys
args = sys.argv[1:]
comments = {
    "10": ["Consolidated into this issue (same files). Include their scope here: - #12 - #13 (see acme/x#99)",
           "Unrelated: see #14."],
    "11": ["Looks like #15.", "> Consolidated into this issue: #17", "Was #18 consolidated into this issue?"],
}
if args[:2] == ["pr", "view"]:
    if "--template" in args:
        sys.stdout.write("# PR\\n")
    elif "--jq" in args:
        sys.stdout.write("Closes #10\\nRefs #11\\nCloses #20\\n\\nLike #16.\\n")
    sys.exit(0)
if args[:1] == ["api"]:
    path = next(a for a in args if a.startswith("repos/"))
    if "/issues/20/" in path:
        sys.stderr.write("HTTP 502"); sys.exit(1)
    if "/issues/" in path:
        sys.stdout.write("".join(c + "\\n" for c in comments[path.split("/")[4]]))
    sys.exit(0)
sys.exit(1)
'''


def test_brief_names_each_issue_a_linked_issue_folds_in(repo):
    tmp_path, env = repo
    (tmp_path / "bin" / "gh").write_text(FOLD_GH)
    out = tmp_path / "brief.md"
    proc = subprocess.run([str(SCRIPT), "77", str(out)], cwd=tmp_path, env=env, capture_output=True, text=True)
    assert proc.returncode == 0, proc.stderr
    folded = ["FOLDED|12|into=10", "FOLDED|13|into=10"]
    assert [ln for ln in proc.stdout.splitlines() if ln.startswith("FOLDED|")] == folded
    assert [ln for ln in out.read_text().splitlines() if ln.startswith("FOLDED|")] == folded
    assert "NOTE|could not read the comments of #20; its folds are unknown" in proc.stdout.splitlines()
