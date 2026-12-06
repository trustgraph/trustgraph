"""#56: the generated-file guard's two opt-in modes, and #57: `--preflight`.

- AOS_GENERATED_MATCH=file: the narrow rule counts only the generated files
  the PR also changes. A generator input always counts.
- AOS_GENERATED_CI=yes: where the guard would stop, the PR is brought forward
  and the CI run on the merged head decides. No seat refresh, no re-signoff.
- --preflight: the reads a land makes before its first write, with no turn, no
  write, no post and no handoff line. One PREFLIGHT| line, then the RESULT line.
"""

from __future__ import annotations

import os
from pathlib import Path

from merge_land_harness import H0, H1, _result, _status

AS_IS = [_status()]
GEN_FILES = ["apps/web/src/generated/views.ts", "apps/web/ui/views/home/board.ts"]
OTHER_GEN = ["apps/admin/src/generated/routes.ts"]
BF_COMPARE = {f"main...{H0}": "diverged", f"main...{H1}": "ahead", "*": "ahead"}
WRITES = ("gh pr update-branch", "gh pr edit", "gh pr merge", "tag ", "verify ")


def _merged(calls):
    return [c for c in calls if c.startswith("gh pr merge")]


def _env(tmp_path, monkeypatch, **kv):
    fixture = Path(os.environ["AOS_PR_SKILLS_ENV"]).read_text()
    cfg = tmp_path / "modes.env"
    cfg.write_text(fixture + "".join(f'{k}="{v}"\n' for k, v in kv.items()))
    monkeypatch.setenv("AOS_PR_SKILLS_ENV", str(cfg))


def _pf(out):
    lines = [ln for ln in out.splitlines() if ln.startswith("PREFLIGHT|")]
    assert len(lines) == 1, out
    return lines[0]


# ── #56: per-file mode ──────────────────────────────────────────────────────


def test_per_file_mode_passes_a_base_change_to_another_generated_file(land, tmp_path, monkeypatch):
    _env(tmp_path, monkeypatch, AOS_GENERATED_MATCH="file")
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged", main_delta=OTHER_GEN)
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out


def test_per_file_mode_stops_on_a_base_change_to_the_prs_own_generated_file(land, tmp_path, monkeypatch):
    _env(tmp_path, monkeypatch, AOS_GENERATED_MATCH="file")
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta=OTHER_GEN + ["apps/web/src/generated/views.ts"])  # fmt: skip
    assert proc.returncode == 1, out
    res = _result(out)
    assert "main changed apps/web/src/generated/views.ts" in res and "routes.ts" not in res, res
    assert not _merged(calls), calls


def test_per_file_mode_still_stops_on_a_generator_input(land, tmp_path, monkeypatch):
    _env(tmp_path, monkeypatch, AOS_GENERATED_MATCH="file", AOS_GENERATED_INPUTS="tools/gen/*")
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta=["tools/gen/views.py"])  # fmt: skip
    assert proc.returncode == 1 and "(generator input)" in _result(out), out


def test_the_default_match_still_stops_on_any_generated_file(land):
    proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged", main_delta=OTHER_GEN)
    assert proc.returncode == 1 and "routes.ts" in _result(out), out


def test_a_mode_value_that_is_a_typo_is_instrument(land, tmp_path, monkeypatch):
    for key, val in (("AOS_GENERATED_MATCH", "files"), ("AOS_GENERATED_CI", "true")):
        with monkeypatch.context() as m:
            _env(tmp_path, m, **{key: val})
            proc, out, calls, _ = land(as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged")
        assert proc.returncode == 2 and key in _result(out), (key, out)
        assert not _merged(calls), calls


# ── #56: CI mode ────────────────────────────────────────────────────────────


def test_ci_mode_brings_a_stopped_as_is_pr_forward_and_lands_on_green_ci(land, tmp_path, monkeypatch):
    _env(tmp_path, monkeypatch, AOS_GENERATED_CI="yes")
    proc, out, calls, _ = land(as_is=True, files=GEN_FILES, compare=BF_COMPARE, main_delta=OTHER_GEN,
                               status=[_status(), _status(head=H1, ci="SUCCESS")])  # fmt: skip
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert "AOS_GENERATED_CI=yes: bringing forward" in out, out
    assert "gh pr update-branch 7" in calls, calls
    assert [c for c in calls if c.startswith("gh pr edit")], "the CI run on the merged head decides"
    assert f"gh pr merge 7 --merge --match-head-commit {H1}" in calls, calls
    assert not [c for c in calls if c.startswith("tag ")], "no reopen, no seat refresh"


def test_ci_mode_lands_a_generator_input_pr_with_no_refresh(land, tmp_path, monkeypatch):
    # The costly case in #56: the strict rule for a PR that changes a generator input.
    _env(tmp_path, monkeypatch, AOS_GENERATED_CI="yes", AOS_GENERATED_INPUTS="tools/gen/*")
    proc, out, calls, _ = land(files=GEN_FILES + ["tools/gen/views.py"], compare=BF_COMPARE, main_delta=["README.md"])
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert "the CI run on the merged head decides" in out, out


def test_ci_mode_stops_on_red_ci_on_the_merged_head(land, tmp_path, monkeypatch):
    _env(tmp_path, monkeypatch, AOS_GENERATED_CI="yes")
    proc, out, calls, _ = land(files=GEN_FILES, compare=BF_COMPARE, main_delta=OTHER_GEN,
                               status=[_status(), _status(head=H1, ci="FAILURE")])  # fmt: skip
    assert proc.returncode == 1, out
    assert not _merged(calls), calls


def test_ci_mode_lets_ci_decide_a_text_merge_after_the_guard(land, tmp_path, monkeypatch):
    # The guard read `ahead`, then the base moved and update-branch pushed.
    _env(tmp_path, monkeypatch, AOS_GENERATED_CI="yes")
    proc, out, calls, _ = land(files=GEN_FILES, compare="ahead", main_delta=OTHER_GEN)
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert f"the CI run on {H1} decides" in out, out


def test_ci_mode_recheck_asks_for_a_resume_not_a_refresh(land, tmp_path, monkeypatch):
    # The base gained a generated path during the CI wait: the CI run never saw it.
    _env(tmp_path, monkeypatch, AOS_GENERATED_CI="yes")
    delta = {f"{H0}...main": OTHER_GEN, f"{H1}...main": ["apps/x/src/generated/late.ts"]}
    compare = dict(BF_COMPARE)
    compare[f"main...{H1}"] = "diverged"
    proc, out, calls, _ = land(files=GEN_FILES, compare=compare, main_delta=delta)
    assert proc.returncode == 1, out
    res = _result(out)
    assert "re-run with --resume" in res and "late.ts" in res and "re-signoff" not in res, res
    assert not _merged(calls), calls


def test_ci_mode_brings_forward_a_pr_the_blind_guard_cannot_read(land, tmp_path, monkeypatch):
    _env(tmp_path, monkeypatch, AOS_GENERATED_CI="yes")
    many = [f"docs/{i}.md" for i in range(3000)]
    proc, out, calls, _ = land(as_is=True, files=many, compare=BF_COMPARE,
                               status=[_status(), _status(head=H1, ci="SUCCESS")])  # fmt: skip
    assert proc.returncode == 0, out
    assert "guard is blind" in out and "gh pr update-branch 7" in calls, out


# ── #57: --preflight ────────────────────────────────────────────────────────


def test_preflight_ok_as_is_makes_no_write_no_turn_and_no_handoff_line(land):
    proc, out, calls, handoff = land("--preflight", as_is=True, status=AS_IS, files=GEN_FILES, compare="ahead")
    assert proc.returncode == 0, out
    assert _pf(out) == "PREFLIGHT|7|ok|route=as-is", out
    assert _result(out).startswith("RESULT: OK"), out
    assert not [c for c in calls if c.startswith(WRITES) or c.startswith("board ")], calls
    assert not handoff.exists() or "PREFLIGHT" not in handoff.read_text()
    assert not handoff.exists() or "RESULT" not in handoff.read_text()


def test_preflight_reports_a_generated_stop(land):
    proc, out, calls, _ = land("--preflight", as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta=OTHER_GEN)  # fmt: skip
    assert proc.returncode == 1, out
    line = _pf(out)
    assert line.startswith("PREFLIGHT|7|stop|generated|") and "routes.ts" in line, line


def test_preflight_reports_a_generator_input_on_the_base(land, tmp_path, monkeypatch):
    # The case #57 names: the PR's own files did not drift, but the base changed an input.
    _env(tmp_path, monkeypatch, AOS_GENERATED_INPUTS="tools/gen/*")
    proc, out, calls, _ = land("--preflight", as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta=["tools/gen/views.py"])  # fmt: skip
    assert proc.returncode == 1, out
    assert _pf(out).startswith("PREFLIGHT|7|stop|generated|") and "(generator input)" in _pf(out), out


def test_preflight_reports_a_conflict_and_posts_no_reopen(land):
    proc, out, calls, _ = land("--preflight", as_is=True, status=AS_IS, mergeable=["CONFLICTING"])
    assert proc.returncode == 1, out
    assert _pf(out).startswith("PREFLIGHT|7|stop|conflict|"), out
    assert not [c for c in calls if c.startswith(WRITES)], calls


def test_preflight_reports_a_ready_refusal(land):
    proc, out, calls, _ = land("--preflight", as_is=True, status=[_status(ready="no open finding 9")])
    assert proc.returncode == 1, out
    assert _pf(out).startswith("PREFLIGHT|7|stop|ready|") and "open finding" in _pf(out), out


def test_preflight_names_the_bring_forward_route_and_why(land, tmp_path, monkeypatch):
    # AOS_MERGE_ASIS_CI: no green run on the signoff head means a bring-forward.
    _env(tmp_path, monkeypatch, AOS_MERGE_ASIS_CI="yes")
    proc, out, calls, _ = land("--preflight", as_is=True, status=[_status(ci="ABSENT", jobs="n/a")],
                               files=["src/a.py"])  # fmt: skip
    assert proc.returncode == 0, out
    assert _pf(out).startswith("PREFLIGHT|7|ok|route=bring-forward|why=no green CI run"), out
    assert not [c for c in calls if c.startswith(WRITES)], calls


def test_preflight_in_ci_mode_names_the_bring_forward_ci_decides(land, tmp_path, monkeypatch):
    _env(tmp_path, monkeypatch, AOS_GENERATED_CI="yes")
    proc, out, calls, _ = land("--preflight", as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta=OTHER_GEN)  # fmt: skip
    assert proc.returncode == 0, out
    assert _pf(out).startswith("PREFLIGHT|7|ok|route=bring-forward|why=") and "CI on the merged head" in _pf(out), out


def test_preflight_broken_read_is_instrument(land):
    proc, out, calls, _ = land("--preflight", as_is=True, status=AS_IS, files=GEN_FILES, compare="diverged",
                               main_delta={"*": "FAIL"})  # fmt: skip
    assert proc.returncode == 2, out
    assert _pf(out).startswith("PREFLIGHT|7|instrument|"), out


def test_preflight_refuses_a_lane_and_a_gate(land):
    for flags, why in ((("--lane", "x"), "takes no turn: drop --lane"), (("--gate", "pytest"), "runs no gate: drop --gate")):
        proc, out, calls, _ = land("--preflight", *flags, as_is=True, status=AS_IS)
        assert proc.returncode == 2 and why in _result(out), (flags, out)
        assert not [c for c in calls if c.startswith("board ")], calls


def test_preflight_with_bring_forward_reads_the_same_guard(land):
    proc, out, calls, _ = land("--preflight", status=AS_IS, files=GEN_FILES, compare="diverged", main_delta=["x.md"])
    assert proc.returncode == 0, out
    assert _pf(out) == "PREFLIGHT|7|ok|route=bring-forward", out
    assert not [c for c in calls if c.startswith(WRITES)], calls


def test_preflight_skips_the_t3_guard(land):
    proc, out, calls, _ = land("--preflight", as_is=True, status=AS_IS, t3=(1, "GUARD|stop|x"))
    assert proc.returncode == 0, out
    assert "t3-thread.py guard" not in out, out


def test_a_misinvoked_preflight_still_prints_one_preflight_line(land):
    proc, out, calls, _ = land("--preflight", "--lane", "x", as_is=True, status=AS_IS)
    assert proc.returncode == 2, out
    assert _pf(out).startswith("PREFLIGHT|7|instrument|--preflight takes no turn"), out


def test_ci_mode_handover_clears_the_no_ci_route(land, tmp_path, monkeypatch):
    # Every file matches a no-CI glob, but one is generated: CI mode brings it
    # forward, the CI run happens, and the RESULT line must not say "no CI run".
    _env(tmp_path, monkeypatch, AOS_GENERATED_CI="yes", AOS_MERGE_ASIS_CI="yes", AOS_MERGE_NOCI_PATHS="apps/*")
    proc, out, calls, _ = land(as_is=True, files=GEN_FILES, compare=BF_COMPARE, main_delta=OTHER_GEN,
                               status=[_status(ci="ABSENT", jobs="n/a"), _status(head=H1, ci="SUCCESS")])  # fmt: skip
    assert proc.returncode == 0 and _result(out).startswith("RESULT: LANDED"), out
    assert [c for c in calls if c.startswith("gh pr edit")], "the CI run happened"
    assert "with no CI run" not in _result(out), out
