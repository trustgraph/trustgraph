"""The pr-protocol core stays small, its Roles references exist, and each doc cite has an install row."""

from __future__ import annotations

import re
import subprocess
from pathlib import Path

import pytest

SKILL = Path(__file__).resolve().parents[1]
SKILLS = SKILL.parent
REPO = Path(subprocess.run(["git", "-C", str(SKILL), "rev-parse", "--show-toplevel"],
                           capture_output=True, text=True, check=True).stdout.strip()).resolve()
CORE = SKILL / "SKILL.md"
INSTALL = SKILL / "references" / "install.md"
# Every seat reads the whole core; a reader that stops early must still meet the contents line.
MAX_BODY_LINES = 150
CONTENTS_WITHIN = 15


def _body(text: str) -> list[str]:
    return text.split("\n---\n", 1)[1].splitlines()


def _fleet_files() -> list[Path]:
    files = [p for d in SKILLS.glob("pr-*") for p in d.rglob("*.md")]
    # Outside the bundle: a repo that copies the fleet may not have them.
    files += [p for p in (SKILLS / "triage-issues" / "SKILL.md",) if p.is_file()]
    return files


def test_the_core_stays_small_with_its_contents_first():
    body = _body(CORE.read_text(encoding="utf-8"))
    assert len(body) <= MAX_BODY_LINES, f"pr-protocol/SKILL.md body is {len(body)} lines; move detail to references/"
    assert any(ln.startswith("Contents:") for ln in body[:CONTENTS_WITHIN]), "the contents line left the top"


def test_every_reference_the_roles_table_names_exists():
    roles = CORE.read_text(encoding="utf-8").split("## Roles", 1)[1].split("\n## ", 1)[0]
    named = set(re.findall(r"`([a-z-]+\.md)`", roles))
    assert named, "the Roles table names no reference; this test has gone blind"
    missing = sorted(n for n in named if not (CORE.parent / "references" / n).is_file())
    assert not missing, missing


# Backticks are optional: a bare `AGENTS.md, "<heading>"` is a cite a port must satisfy too.
CITE = re.compile(r'`?((?:docs/[\w/.-]+|AGENTS)\.md)`?(?:, "([^"]+)")?')
ROW = re.compile(r'^\| `([^`]+)` \| ([^|]+?) \|', re.M)


def _cites() -> dict[tuple[str, str | None], set[str]]:
    cites: dict[tuple[str, str | None], set[str]] = {}
    for f in _fleet_files():
        if f == INSTALL:
            continue
        text = re.sub(r"\s+", " ", f.read_text(encoding="utf-8"))
        for m in CITE.finditer(text):
            cites.setdefault((m.group(1), m.group(2)), set()).add(f.relative_to(SKILLS).as_posix())
    return cites


def _install_rows() -> set[tuple[str, str | None]]:
    rows = {(f, None if sec == "—" else sec) for f, sec in ROW.findall(INSTALL.read_text(encoding="utf-8"))}
    return {r for r in rows if r[0].endswith(".md")}


def test_every_doc_cite_in_the_skills_has_an_install_row():
    cites, rows = _cites(), _install_rows()
    assert len(cites) >= 10 and len(rows) >= 10, (cites, rows)
    missing = {f"{f}, {sec!r}": sorted(where) for (f, sec), where in cites.items() if (f, sec) not in rows}
    assert not missing, f"add a row to pr-protocol/references/install.md: {missing}"


@pytest.mark.consumer
def test_every_install_row_names_a_heading_this_repo_has():
    rows = _install_rows()
    assert rows, "install.md lists no docs; this test has gone blind"
    absent = []
    for f, sec in sorted(rows, key=str):
        path = REPO / f
        if not path.is_file():
            absent.append(f)
        elif sec and not re.search(rf"^#+ {re.escape(sec)}$", path.read_text(encoding="utf-8"), re.M):
            absent.append(f"{f}, {sec!r}")
    assert not absent, absent


def test_no_skill_names_a_skill_outside_the_bundle():
    others = [d.name for d in SKILLS.iterdir() if (d / "SKILL.md").is_file() and not d.name.startswith("pr-")]
    named = {
        f.relative_to(SKILLS).as_posix(): hits
        for f in _fleet_files()
        if f.relative_to(SKILLS).parts[0].startswith("pr-")
        if (hits := [s for s in others if re.search(rf"(?<![\w-])(?<!\w/){re.escape(s)}(?![\w-])", f.read_text(encoding="utf-8"))])
    }
    assert not named, f"a port may not have these skills; describe the step instead: {named}"


def test_no_cite_uses_a_retired_form():
    stale = sorted(
        f.relative_to(SKILLS).as_posix()
        for f in _fleet_files()
        if re.search(r"\bThis repo:|\bRepo facts:|\bthe testing reference\b", re.sub(r"\s+", " ", f.read_text(encoding="utf-8")))
    )
    assert not stale, f"cite a doc section as `<file>`, \"<heading>\": {stale}"


def test_the_skills_live_in_agents_skills_and_claude_skills_links_there():
    assert SKILLS == REPO / ".agents" / "skills", f"copy the skills to .agents/skills/, not {SKILLS}"
    claude = REPO / ".claude" / "skills"
    if claude.exists() or claude.is_symlink():
        assert claude.is_symlink() and claude.resolve() == SKILLS, \
            "make .claude/skills a symlink: ln -s ../.agents/skills .claude/skills"


def _origin_names(url: str) -> list[str]:
    """The owner and repo segments of a forge origin (https, ssh or scp form); only the repo for a local path,
    whose parent is just a directory."""
    path = re.sub(r"\.git$", "", url.strip().rstrip("/"))
    forge = "://" in path or re.match(r"^[\w.-]+@[\w.-]+:", path) is not None
    segs = [s for s in re.split(r"[/:]", path) if s]
    return segs[-2:] if forge and len(segs) >= 2 else segs[-1:]


def _repo_names() -> list[str]:
    url = subprocess.run(["git", "-C", str(REPO), "remote", "get-url", "origin"],
                         capture_output=True, text=True).stdout.strip()
    return _origin_names(url) if url else []


def _repo_config(path: Path) -> dict[str, str]:
    """The target repo's own `.aos-pr-skills.env`, never the fixture conftest names: this check is about the target."""
    text = path.read_text(encoding="utf-8") if path.is_file() else ""
    return dict(re.findall(r'^(AOS_[A-Z_]+)="([^"]*)"$', text, re.M))


def _skill_files(skills: Path) -> list[Path]:
    """Every text file of the bundle, scripts and tests too: a port copies them all."""
    files = []
    for p in sorted(skills.glob("pr-*/**/*")):
        if not p.is_file() or "__pycache__" in p.parts:
            continue
        try:
            p.read_text(encoding="utf-8")
        except UnicodeDecodeError:
            continue  # binary: nothing a reader takes as prose
        files.append(p)
    return files


def _names_the_repo(text: str, name: str, allow: list[str]) -> bool:
    # Letters and digits bound the name; `-`, `_`, `/` and `.` do not, so `<repo>-gateway` and
    # `<repo>_cli` count. A word on the allow list (`AOS_SKILL_NAME_ALLOW`) is dropped first.
    for word in allow:
        text = re.sub(rf"(?<![\w-]){re.escape(word)}(?![\w-])", " ", text, flags=re.I)
    return re.search(rf"(?<![A-Za-z0-9]){re.escape(name)}(?![A-Za-z0-9])", text, re.I) is not None


def _files_naming_the_repo(skills: Path, name: str, config: dict[str, str]) -> list[str]:
    if config.get("AOS_SKILL_NAME_CHECK", "on") == "off":
        return []
    allow = config.get("AOS_SKILL_NAME_ALLOW", "").split()
    return [f.relative_to(skills).as_posix() for f in _skill_files(skills)
            if _names_the_repo(f.read_text(encoding="utf-8"), name, allow)]


@pytest.mark.consumer
def test_no_skill_names_the_repo():
    # The skills are the same in every repo; a repo's own name and product line go in its docs (install.md).
    names = _repo_names()  # the owner too: `<owner>/<repo>` in a skill breaks in every fork and port
    config = _repo_config(REPO / ".aos-pr-skills.env")
    named = sorted({f for name in names for f in _files_naming_the_repo(SKILLS, name, config)})
    assert not named, (f"move the repo-specific text to the repo's docs (docs/agents/), or list a common-word "
                       f"use in .aos-pr-skills.env AOS_SKILL_NAME_ALLOW: {named}")


def _bundle(tmp_path: Path, files: dict[str, str]) -> Path:
    for rel, text in files.items():
        (tmp_path / rel).parent.mkdir(parents=True, exist_ok=True)
        (tmp_path / rel).write_text(text, encoding="utf-8")
    return tmp_path


def test_the_name_check_reads_the_owner_and_the_repo_from_any_origin_form():
    for url in ("git@github.com:acme/widgets.git", "https://github.com/acme/widgets", "https://github.com/acme/widgets.git/",
                "ssh://git@github.com:443/acme/widgets.git"):
        assert _origin_names(url) == ["acme", "widgets"], url
    assert _origin_names("/srv/git/widgets.git") == ["widgets"]


def test_the_name_check_catches_hyphen_and_underscore_forms():
    assert _names_the_repo("deploy the widgets-gateway worker", "widgets", [])
    assert _names_the_repo("run widgets_cli", "widgets", [])
    assert _names_the_repo("see Widgets.", "widgets", [])
    assert not _names_the_repo("the widgetsmith tool", "widgets", [])


def test_the_name_check_reads_scripts_and_tests_too(tmp_path):
    skills = _bundle(tmp_path, {"pr-a/SKILL.md": "generic\n", "pr-a/scripts/x.sh": "cd ~/widgets\n",
                                "pr-a/tests/t.py": "REPO = 'widgets-api'\n", "other/SKILL.md": "widgets\n"})
    assert _files_naming_the_repo(skills, "widgets", {}) == ["pr-a/scripts/x.sh", "pr-a/tests/t.py"]


def test_a_common_word_repo_can_allow_words_or_turn_the_check_off(tmp_path):
    skills = _bundle(tmp_path, {"pr-a/SKILL.md": "Read docs/agents first; the review owner reads it.\n"})
    assert _files_naming_the_repo(skills, "review", {}) == ["pr-a/SKILL.md"]
    assert _files_naming_the_repo(skills, "review", {"AOS_SKILL_NAME_ALLOW": "review"}) == []
    assert _files_naming_the_repo(skills, "docs", {"AOS_SKILL_NAME_ALLOW": "docs/agents"}) == []
    assert _files_naming_the_repo(skills, "review", {"AOS_SKILL_NAME_CHECK": "off"}) == []


def test_the_name_check_reads_the_repos_own_config(tmp_path):
    (tmp_path / ".aos-pr-skills.env").write_text('# a comment\nAOS_SKILL_NAME_CHECK="off"\nAOS_SKILL_NAME_ALLOW="a b"\n')
    assert _repo_config(tmp_path / ".aos-pr-skills.env") == {"AOS_SKILL_NAME_CHECK": "off", "AOS_SKILL_NAME_ALLOW": "a b"}
    assert _repo_config(tmp_path / "absent.env") == {}
