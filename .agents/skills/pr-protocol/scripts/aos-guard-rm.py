#!/usr/bin/env python3
"""aos-guard-rm.py — a Claude Code PreToolUse hook (matcher Bash): refuse to delete the shared Claude temp root.

Usage: aos-guard-rm.py   (the hook input JSON on stdin)

Every Claude Code session on a machine keeps its scratchpad and background-task output under one shared root:
`/tmp/claude-<uid>/<project-slug>/<session-id>/`. One `rm -rf /tmp/claude-501` wiped every running session's
files. Hooks still run in bypass-permissions mode, so this hook is the guard.

It denies a Bash command that would delete, by `rm`, `rmdir`, `unlink`, or `find ... -delete` / `-exec rm`:
- `/tmp`, `/private/tmp` or `$TMPDIR`, or a directory above one of them (`/`, `/private`);
- `claude-<uid>` under one of them, a project-slug directory in it, or a session directory in that;
- a glob that matches one of those (`/tmp/*`, `/tmp/claude-*/*`).
A path below a session directory (`.../<session>/scratchpad/foo`) is allowed, and so is every other command.

It reads a command as the shell does, in one quote-aware pass: `'...'`, `"..."` and `$'...'` quotes, `\\`
escapes, `\\`-newline line continuations, `#` comments (only at the start of a word, to the end of the line) and
heredoc bodies. It reads each part of a command list (`;`, `&&`, `||`, `|`, newlines), skips shell keywords (`if`,
`then`, `do`, `!`, `{`, ...) and wrappers (`sudo`, `command`, `env`, `xargs`, ...), follows `cd`, and reads the
script of `bash -c` / `sh -c` / `eval`. It reads the uid written as `$UID`, `$EUID` or `$(id -u)`, and
`${TMPDIR:-/tmp}`.
Best effort: exotic shell syntax (such as a path held in a variable) can get past it. It fails open: on any error
it prints nothing and exits 0.
A denial is the PreToolUse JSON `permissionDecision: "deny"` on stdout, with exit 0.
"""

from __future__ import annotations

import fnmatch
import glob
import json
import os
import posixpath
import re
import sys

DELETERS = {"rm", "rmdir", "unlink"}
SHELLS = {"sh", "bash", "zsh", "dash", "ksh"}
# Wrappers run the command after them. Each maps to its options that take a value.
WRAPPERS = {
    "sudo": {"-u", "-g", "-C", "-D", "-h", "-p", "-r", "-t", "-T", "-U"},
    "doas": {"-u", "-C"},
    "command": set(),
    "builtin": set(),
    "exec": {"-a"},
    "env": {"-u", "-C", "-S", "-P"},
    "nice": {"-n"},
    "nohup": set(),
    "time": {"-f", "-o"},
    "timeout": {"-s", "-k"},
    "xargs": {"-I", "-n", "-P", "-L", "-d", "-E", "-s", "-a"},
}
# Shell keywords that can come before a command: `if rm ...`, `then rm ...`, `{ rm ...; }`, `! rm ...`.
KEYWORDS = {"if", "then", "else", "elif", "do", "while", "until", "!", "{"}
# The uid written as a variable or a command substitution: `$UID`, `${EUID}`, `$(id -u)`, `` `id -u` ``.
UID_FORMS = re.compile(
    r"\$\{E?UID\}|\$E?UID(?![A-Za-z0-9_])|\$\(\s*(?:/usr/bin/|/bin/)?id\s+-u\s*\)|`\s*(?:/usr/bin/|/bin/)?id\s+-u\s*`"
)
# `${TMPDIR:-x}`, `${TMPDIR-x}`, `${TMPDIR:=x}`, `${TMPDIR=x}`: TMPDIR when set, else x.
TMPDIR_DEFAULT = re.compile(r"\$\{TMPDIR(:?)[-=]([^}]*)\}")
GLOB_CHARS = re.compile(r"[*?\[]")
ASSIGN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
# A heredoc's delimiter: `<<EOF`, `<<-EOF`, `<< 'END-MSG'`, `<<"EOF"`, `<<\EOF`. Not the here-string `<<<`.
HEREDOC = re.compile(r"<<(?!<)-?[ \t]*(?:'([^'\n]*)'|\"([^\"\n]*)\"|\\?([^\s;&|()<>'\"]+))")
UID_DIR = re.compile(r"^claude-\d+$")
OPERATORS = "();<>|&"
MAX_DEPTH = 4  # nested `bash -c` levels read


def strip_private(path: str) -> str:
    """macOS: /tmp and /var are symlinks into /private."""
    if path.startswith("/private/"):
        return path[len("/private") :]
    return path


def roots() -> list[str]:
    out = ["/tmp"]
    tmpdir = os.environ.get("TMPDIR")
    if tmpdir:
        out.append(strip_private(posixpath.normpath(re.sub(r"/+", "/", tmpdir))))
    return list(dict.fromkeys(out))


def uid() -> str:
    return str(os.getuid()) if hasattr(os, "getuid") else "501"


def expand(token: str) -> str:
    home = os.environ.get("HOME", "")
    tmpdir = os.environ.get("TMPDIR") or "/tmp"

    def tmpdir_or(m: re.Match) -> str:
        value = os.environ.get("TMPDIR")
        is_set = bool(value) if m.group(1) else value is not None  # `:-` also takes the default when empty
        return value if is_set and value is not None else m.group(2)

    token = TMPDIR_DEFAULT.sub(tmpdir_or, token)
    token = re.sub(r"\$\{TMPDIR\}|\$TMPDIR(?![A-Za-z0-9_])", lambda _: tmpdir, token)
    token = re.sub(r"\$\{HOME\}|\$HOME(?![A-Za-z0-9_])", lambda _: home, token)
    if home and (token == "~" or token.startswith("~/")):
        token = home + token[1:]
    return token


def canon(token: str, cwd: str | None) -> str | None:
    """The absolute, normalized path a token names, or None when it cannot be known."""
    path = expand(token)
    if not path or "$" in path or "`" in path:
        return None
    if not path.startswith("/"):
        if not cwd:
            return None
        path = cwd + "/" + path
    path = posixpath.normpath(re.sub(r"/+", "/", path))
    return "/private" if path == "/private" else strip_private(path)


def protected(path: str) -> bool:
    """A temp root, a directory above one, or claude-<uid> and its two levels below."""
    if path == "/private":
        return True
    for root in roots():
        if path == root or root.startswith(path.rstrip("/") + "/"):
            return True
        if path.startswith(root + "/"):
            parts = path[len(root) + 1 :].split("/")
            if UID_DIR.match(parts[0]) and len(parts) <= 3:
                return True
    return False


def samples() -> list[str]:
    """Paths a glob is matched against when the real directories do not exist."""
    out = []
    for root in roots():
        parts = root.strip("/").split("/")
        out += ["/" + "/".join(parts[:i]) for i in range(len(parts) + 1)]
        for name in dict.fromkeys([f"claude-{uid()}", "claude-0", "claude-501", "claude-1000"]):
            base = f"{root}/{name}"
            out += [
                base,
                f"{base}/-Users-me-code-app",
                f"{base}/-Users-me-code-app/0b9f6c3e-1a2b-4c5d-8e7f-001122334455",
            ]
    return out


def glob_hits(pattern: str) -> bool:
    try:
        if any(protected(canon(m, None) or "") for m in glob.glob(pattern)):
            return True
    except (OSError, ValueError, re.error):
        pass
    pat = strip_private(posixpath.normpath(re.sub(r"/+", "/", pattern)))
    want = pat.split("/")
    for sample in samples():
        have = sample.split("/") if sample != "/" else ["", ""]
        if len(have) == len(want) and all(fnmatch.fnmatchcase(h, w) for h, w in zip(have, want)):
            return True
    return False


def hits(token: str, cwd: str | None) -> bool:
    path = canon(token, cwd)
    if path is None:
        return False
    if GLOB_CHARS.search(path):
        return glob_hits(path)
    return protected(path)


def heredoc_at(command: str, i: int) -> str | None:
    """The delimiter of a heredoc that starts at `command[i]`, or None."""
    if i > 0 and command[i - 1] == "<":
        return None
    m = HEREDOC.match(command, i)
    return next((g for g in m.groups() if g), None) if m else None


def after_heredocs(command: str, start: int, delims: list[str]) -> int:
    """Where the commands go on after the heredoc bodies that start at `start`.

    A body is data (a file or a commit message may quote `rm -rf /tmp/claude-501`). A delimiter with no end line
    (`$((1<<x))` is not a heredoc) skips nothing: the lines after it are read as commands.
    """
    pos = start
    for delim in delims:
        k = pos
        while True:
            end = command.find("\n", k)
            line = command[k:] if end < 0 else command[k:end]
            if line.strip() == delim:
                pos = len(command) if end < 0 else end + 1
                break
            if end < 0:
                return pos
            k = end + 1
    return pos


def tokens(command: str) -> list[str]:
    """The words and operators of a command, read in one pass in the shell's order.

    Quotes are removed. Outside single quotes, `\\`-newline is removed (a line continuation). Outside quotes, a
    `#` at the start of a word starts a comment that ends at the newline (a `\\` in it escapes nothing), and a
    newline ends a command. A heredoc body is skipped. A backtick ends a command, so its script is read too.
    """
    command = UID_FORMS.sub(lambda _: uid(), command)
    out: list[str] = []
    word: list[str] = []
    in_word = False  # a word has begun: `''#x` is the word `#x`, not a comment
    quote = ""  # "", "'", '"' or "$'"
    delims: list[str] = []  # heredocs started on this line
    dollar = -1  # the index of the last unquoted, unescaped `$`
    i, n = 0, len(command)

    def end_word() -> None:
        nonlocal in_word
        if in_word:
            out.append("".join(word))
        word.clear()
        in_word = False

    while i < n:
        c = command[i]
        nxt = command[i + 1] if i + 1 < n else ""
        if quote == "'":
            if c == "'":
                quote = ""
            else:
                word.append(c)
            i += 1
            continue
        if quote == "$'":
            if c == "\\" and nxt:
                word.append(nxt if nxt in "\\'\"" else c + nxt)
                i += 2
                continue
            if c == "'":
                quote = ""
            else:
                word.append(c)
            i += 1
            continue
        if c == "\\":
            if nxt == "\n":  # a line continuation, outside quotes or in double quotes
                i += 2
                continue
            if quote == '"' and nxt not in ("$", "`", '"', "\\"):
                word.append(c)
                i += 1
                continue
            word.append(nxt)
            in_word = True
            i += 2
            continue
        if c == "\n":
            if quote:
                word.append(c)
            else:
                end_word()
                out.append("\n")
            i = after_heredocs(command, i + 1, delims)
            delims = []
            continue
        if c == "<":
            delim = heredoc_at(command, i)
            if delim:
                delims.append(delim)
        if quote == '"':
            if c == '"':
                quote = ""
            else:
                word.append(c)
            i += 1
            continue
        if c in " \t\r":
            end_word()
        elif c == "#" and not in_word and command[i - 1 : i] not in ("`", ")"):  # `$(date)#x` is one word
            end = command.find("\n", i)
            i = n if end < 0 else end
            continue
        elif c == "`":
            end_word()
            out.append(";")
        elif c in OPERATORS:
            end_word()
            j = i + 1
            while j < n and command[j] in OPERATORS:
                if command[j] == "<":
                    delim = heredoc_at(command, j)
                    if delim:
                        delims.append(delim)
                j += 1
            out.append(command[i:j])
            i = j
            continue
        elif c == "'":
            in_word = True
            if dollar == i - 1 and word and word[-1] == "$":
                word.pop()
                quote = "$'"
            else:
                quote = "'"
        elif c == '"':
            in_word = True
            quote = '"'
        else:
            word.append(c)
            in_word = True
            if c == "$":
                dollar = i
        i += 1
    end_word()
    return out


def segments(toks: list[str]) -> list[list[str]]:
    """Split on list operators, and drop redirections and their targets."""
    out, cur, skip = [], [], False
    for tok in toks:
        if skip:
            skip = False
            continue
        if tok and set(tok) <= set("();<>|&\n"):
            if "<" in tok or ">" in tok:
                if cur and cur[-1].isdigit():
                    cur.pop()
                skip = True
                continue
            if cur:
                out.append(cur)
            cur = []
            continue
        cur.append(tok)
    if cur:
        out.append(cur)
    return out


def unwrap(seg: list[str]) -> list[str]:
    """Drop leading assignments, shell keywords and wrappers (`sudo`, `command`, `env`, ...) and their options."""
    i = 0
    while i < len(seg):
        word = seg[i]
        if ASSIGN.match(word) or word in KEYWORDS:
            i += 1
            continue
        name = posixpath.basename(word)
        if name not in WRAPPERS:
            break
        i += 1
        takes = WRAPPERS[name]
        while i < len(seg) and (seg[i].startswith("-") or ASSIGN.match(seg[i])):
            i += 2 if seg[i] in takes else 1
        if name == "timeout" and i < len(seg):
            i += 1  # the duration
    return seg[i:]


def operands(args: list[str]) -> list[str]:
    out, opts = [], True
    for arg in args:
        if opts and arg == "--":
            opts = False
        elif opts and arg.startswith("-") and arg != "-":
            continue
        else:
            out.append(arg)
    return out


def find_deletes(args: list[str]) -> tuple[list[str], bool]:
    """`find`'s start paths, and whether its expression deletes."""
    i = 0
    while i < len(args) and args[i] in ("-H", "-L", "-P"):
        i += 1
    starts = []
    while i < len(args) and not args[i].startswith("-") and args[i] not in ("(", "!", "\\("):
        starts.append(args[i])
        i += 1
    expr = args[i:]
    deletes = "-delete" in expr
    for j, arg in enumerate(expr[:-1]):
        if arg in ("-exec", "-execdir", "-ok", "-okdir") and posixpath.basename(expr[j + 1]) in DELETERS:
            deletes = True
    return (starts or ["."]), deletes


def check(command: str, cwd: str | None, depth: int = 0) -> str | None:
    """The first protected path the command would delete, or None."""
    if depth > MAX_DEPTH:
        return None
    for seg in segments(tokens(command)):
        seg = unwrap(seg)
        if not seg:
            continue
        name, args = posixpath.basename(seg[0]), seg[1:]
        if name in ("cd", "pushd"):
            dest = operands(args)
            cwd = canon(dest[0], cwd) if dest else canon("~", cwd)
            continue
        if name in SHELLS:
            for j, arg in enumerate(args[:-1]):
                if re.fullmatch(r"-[A-Za-z]*c[A-Za-z]*", arg):
                    found = check(args[j + 1], cwd, depth + 1)
                    if found:
                        return found
                    break
            continue
        if name == "eval":
            found = check(" ".join(args), cwd, depth + 1)
            if found:
                return found
            continue
        if name in DELETERS:
            targets = operands(args)
        elif name == "find":
            targets, deletes = find_deletes(args)
            if not deletes:
                continue
        else:
            continue
        for target in targets:
            if hits(target, cwd):
                return target
    return None


def deny(target: str) -> None:
    reason = (
        f"aos-guard-rm: refused. This command would delete `{target}`: a shared Claude temp directory "
        "(/tmp, $TMPDIR, /tmp/claude-<uid>, or a project or session directory in it). Every running Claude "
        "Code session keeps its scratchpad and task output there. Delete only paths inside your own session "
        "directory, such as your scratchpad's files."
    )
    print(json.dumps({"hookSpecificOutput": {
        "hookEventName": "PreToolUse", "permissionDecision": "deny", "permissionDecisionReason": reason,
    }}))  # fmt: skip


def main() -> int:
    try:
        inp = json.load(sys.stdin)
        if inp.get("tool_name") not in (None, "Bash"):
            return 0
        command = str((inp.get("tool_input") or {}).get("command") or "")
        cwd = inp.get("cwd") or os.getcwd()
        target = check(command, canon(cwd, None))
        if target:
            deny(target)
    except Exception:  # noqa: BLE001 — the hook fails open, always
        return 0
    return 0


if __name__ == "__main__":
    sys.exit(main())
