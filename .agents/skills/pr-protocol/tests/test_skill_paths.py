"""Every relative path in a pr-* skill resolves from that skill's directory (AGENTS.md, "Harness operations")."""

from __future__ import annotations

import re
from pathlib import Path

SKILLS = Path(__file__).resolve().parents[2]
PR_SKILLS = sorted(p for p in SKILLS.glob("pr-*") if p.is_dir())
SPAN = re.compile(r"`([^`]+)`")
# A cite into another skill names it first: pr-protocol `references/harness.md`.
CITE = re.compile(r"\b(pr-[a-z-]+)(?:'s)?\s*$")
RELATIVE = ("../", "scripts/", "references/", "tests/", "SKILL.md")


def _docs():
    for skill in PR_SKILLS:
        for md in sorted(skill.rglob("*.md")):
            if "tests" not in md.relative_to(skill).parts:
                yield skill, md


def _paths(line: str, prev: str = ""):
    for m in SPAN.finditer(line):
        word = m.group(1).split()[0].rstrip(".,;:)")
        if re.search(r"[<>*{}$]", word):
            continue
        before = line[: m.start()]
        cite = CITE.search(before) or (CITE.search(prev) if not before.strip() else None)
        yield word, (SKILLS / cite.group(1)) if cite else None


def test_the_sweep_sees_the_pr_skills():
    assert len(PR_SKILLS) >= 10, [p.name for p in PR_SKILLS]
    assert sum(1 for _ in _docs()) >= 30


def test_every_relative_path_resolves_inside_a_skill():
    bad = []
    for skill, md in _docs():
        lines = md.read_text(encoding="utf-8").splitlines()
        for n, line in enumerate(lines, 1):
            for word, cited in _paths(line, lines[n - 2] if n > 1 else ""):
                if not word.startswith(RELATIVE):
                    continue
                base = cited or skill
                target = (base / word).resolve()
                inside = target.is_relative_to(SKILLS) and target.relative_to(SKILLS).parts[0] in {
                    p.name for p in SKILLS.iterdir() if (p / "SKILL.md").is_file()
                }
                if not target.exists() or not inside:
                    bad.append(f"{md.relative_to(SKILLS)}:{n}: {word}")
    assert not bad, "paths resolve from the skill's directory:\n" + "\n".join(bad)


def test_a_sibling_reference_is_named_by_its_path():
    bad = []
    for skill, md in _docs():
        refs = {p.name for p in (skill / "references").glob("*.md")}
        lines = md.read_text(encoding="utf-8").splitlines()
        for n, line in enumerate(lines, 1):
            # The Roles table's column header says its names are in `references/`.
            if md.name == "SKILL.md" and skill.name == "pr-protocol" and line.startswith("| ") and "`pr-" in line:
                continue
            for word, cited in _paths(line, lines[n - 2] if n > 1 else ""):
                if cited is None and word in refs:
                    bad.append(f"{md.relative_to(SKILLS)}:{n}: {word} -> references/{word}")
    assert not bad, "\n".join(bad)
