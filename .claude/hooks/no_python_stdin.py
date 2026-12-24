"""PreToolUse hook: refuse a shell command that runs python from stdin: `python -`, a python with no script at all
(`python <<EOF`, `python < file`, `... | python`, `python` alone), and the same with the interpreter given by a full
path, in quotes or in a shell variable (`"$PY" -`), anywhere in a command of several lines.
In some harness shells a python that reads its script from stdin never gets an end of input and hangs the call.
Write a script file and run it instead.

Reads the hook's JSON on stdin; exit 2 with a reason on stderr blocks the call; exit 0 lets it run.
Selftest: <python> no_python_stdin.py selftest
Standard library only; nothing in it depends on the host or the project.
"""
import json
import re
import sys

# python, python3, python3.12, py, optionally a path or .exe, then a lone "-" as an argument
# only where a command starts (line start, after ; & | ( or a backtick) or after a path separator, so prose
# that mentions "python -" inside a note or commit message is not blocked
PAT = re.compile(r"(?:^|[;&|(`]\s*|[/\\])(?:python(?:3(?:\.\d+)?)?|py)(?:\.exe)?\s+(?:-[A-Za-z]+\s+)*-(?=\s|$|<|\||;|&|\))",
                 re.MULTILINE)

REASON = ("Blocked: `python -` reads the script from stdin, which can hang the call in this shell. "
          "Write the script to a file (a scratch folder is fine) and run it by path: `<python> <file>`. "
          "If it was a stray probe, delete it and run the rest of the command. "
          "(The same holds for a python with no script: `python <<EOF`, `python < file`, `... | python`.)")


# a heredoc start (<<EOF, <<-EOF, <<'EOF', << "EOF"); not a here-string (<<<). The word must end where the shell
# word ends, so `<<E"OF"`, `<<EOF-1`, `<<E$x` or `<<EOF.x` give no match and fail closed
HEREDOC = re.compile(r"(?<!<)<<(-?)\s*(['\"]?)([A-Za-z_][A-Za-z0-9_]*)\2(?=[\s;&|<>()]|$)")
# characters after which a `#` starts a comment (a word start)
WORD_BREAK = " \t;&|()<>"


def heredoc_openers(line: str, stack: list):
    """The `<<` that bash reads as heredoc openers on one command line, skipping any inside quotes or after an
    unquoted comment `#`. `stack` carries the quote and `$(` state across lines and is updated in place. Returns a
    list of (tabs, word), or None for a `<<` in code that HEREDOC cannot read whole (fail closed)."""
    found, i, n = [], 0, len(line)
    while i < n:
        top = stack[-1] if stack else None
        c = line[i]
        if top == "sq":
            if c == "'":
                stack.pop()
            i += 1
            continue
        if c == "\\":
            i += 2
            continue
        if top == "dq":
            if c == '"':
                stack.pop()
            elif line.startswith("$(", i):
                stack.append(0)
                i += 2
                continue
            elif c == "`":
                stack.append("bt")
            i += 1
            continue
        # code: the top level, inside $( ) (an int: its open-paren depth) or inside backticks
        if c == "'":
            stack.append("sq")
        elif c == '"':
            stack.append("dq")
        elif c == "`":
            if top == "bt":
                stack.pop()
            else:
                stack.append("bt")
        elif line.startswith("$(", i):
            stack.append(0)
            i += 2
            continue
        elif c == "(" and isinstance(top, int):
            stack[-1] += 1
        elif c == ")" and isinstance(top, int):
            if top:
                stack[-1] -= 1
            else:
                stack.pop()
        elif c == "#" and (i == 0 or line[i - 1] in WORD_BREAK):
            break  # a comment runs to the end of the line
        elif line.startswith("<<<", i):
            i += 3
            continue
        elif line.startswith("<<", i):
            m = HEREDOC.match(line, i)
            if not m:
                return None
            found.append((bool(m.group(1)), m.group(3)))
            i = m.end()
            continue
        i += 1
    return found


def strip_heredoc_bodies(cmd: str) -> str:
    """The lines of a heredoc are data, not commands: a test file written with `cat > f <<EOF` whose data has a line
    starting `python -` must not be blocked. Drop each body (up to its delimiter line) and keep every command line,
    so `python - <<EOF` itself is still matched.

    A `<<word` with no delimiter line is not a heredoc we can trust (a shift in `$((x<<y))`, a `<<EOF` inside quotes
    or a comment), so the hook fails closed: if any heredoc is left open at the end, the whole command is checked
    as it came. A CRLF delimiter line (`EOF\\r`) still ends its body: a trailing \\r is ignored.

    A `<<` inside quotes or a comment opens nothing (heredoc_openers), so it cannot swallow the lines up to a later
    real heredoc's end. A `<<word` that HEREDOC cannot read whole keeps every line. An opener line ending in a
    backslash joins the next line in bash, so it keeps every line too."""
    lines, out, ends, stack = (cmd or "").split("\n"), [], [], []
    for line in lines:
        if ends:
            tabs, word = ends[0]
            end = line.rstrip("\r")
            if (end.lstrip("\t") if tabs else end) == word:
                ends.pop(0)
            continue
        out.append(line)
        ends = heredoc_openers(line, stack)
        if ends is None or (ends and line.rstrip("\r").endswith("\\")):
            return cmd or ""
    if ends:  # an unterminated <<word: keep every line (fail closed)
        return cmd or ""
    return "\n".join(out)


# Each of these once fooled a body-strip into dropping the later `python -` line (fail open).
# The first three have no delimiter line and are kept whole (fail closed). The CRLF case finds its end line
# with the \r ignored, so the `python -` after it is a command and is blocked.
OPEN_BAD = ["echo $((x<<y))\npython -", "echo \"use <<EOF here\"\npython -", "# see <<EOF\npython -",
          "cat <<EOF\r\nx\r\nEOF\r\npython -\r"]
# a fake `<<EOF` in quotes or a comment, then a real heredoc ending EOF, must not swallow the `python -` between them
FAKE_BAD = ["echo \"<<EOF\"\npython -\ncat <<EOF\nx\nEOF", "echo '<<EOF'\npython -\ncat <<EOF\nx\nEOF",
            "# see <<EOF\npython -\ncat <<EOF\nx\nEOF", "ls # <<EOF\npython -\ncat <<EOF\nx\nEOF"]
# bash ends each body at the whole word, not at a prefix of it
WORD_BAD = ["cat <<E\"OF\"\nx\nEOF\npython -\nE", "cat <<EOF-1\nx\nEOF-1\npython -\nEOF",
          "cat <<E$x\nx\nE$x\npython -\nE", "cat <<EOF.x\nx\nEOF.x\npython -\nEOF"]
# a backslash-newline joins the opener line with the next, which bash runs as a command
JOIN_BAD = ["cat <<EOF \\\n&& python -\nx\nEOF", "cat <<EOF \\\r\n&& python -\r\nx\r\nEOF\r"]


# --- the command read word by word: what PAT cannot see (a quoted path, a variable, no `-` at all)
INTERPRETER = re.compile(r"(?:python(?:3(?:\.\d+)?)?|py)(?:\.exe)?", re.I)
PY_VARIABLE = re.compile(r"(?:\w*_)?py(?:thon)?(?:3|_?exe|_?bin)?", re.I)  # a variable's name that says python
VARIABLE = re.compile(r"\$(?:env:)?\{?(\w+)\}?", re.I)
ASSIGN = re.compile(r"\$?(\w+)=(.*)", re.S)
# words that stand before a command and run it
BEFORE = {"env", "exec", "time", "nohup", "command", "sudo", "winpty", "timeout", "if", "then", "else", "elif", "do",
          "while", "until", "!", "{"}


def simple_commands(text: str) -> list:
    """The simple commands of a shell text, each a list of its words with the quotes taken off. Redirections and
    their targets are left out. Text inside quotes is one word and never a command, but a `$( )` inside double
    quotes is read as code, as the shell does."""
    done, words, word, target, stack, i, n = [], [], None, False, [], 0, len(text)
    kept = []  # the words of the commands that wait outside a `$( )` or backticks

    def end_word():
        nonlocal word, target
        if word is not None and not target:
            words.append(word)
        if word is not None:
            target = False
        word = None

    def end_command():
        nonlocal words, target
        end_word()
        target = False
        if words:
            done.append(words)
        words = []

    def enter(mark):
        nonlocal words, word, target
        kept.append((words, (word or "") + "$()", target))
        words, word, target = [], None, False
        stack.append(mark)

    def leave():
        nonlocal words, word, target
        end_command()
        stack.pop()
        words, word, target = kept.pop()

    while i < n:
        c, top = text[i], stack[-1] if stack else None
        if top == "sq":
            if c == "'":
                stack.pop()
            else:
                word += c
        elif c == "\\" and i + 1 < n:
            i += 1
            if text[i] == "\r" and text[i + 1:i + 2] == "\n":
                i += 1
            if text[i] != "\n":  # a backslash-newline joins two lines
                word = (word or "") + ("" if text[i] in " \"'$`" else "\\") + text[i]
        elif text.startswith("$(", i):
            enter(0)
            i += 1
        elif c == "`":
            leave() if top == "bt" else enter("bt")
        elif top == "dq":
            if c == '"':
                stack.pop()
            else:
                word += c
        elif c in "\"'":
            word = word or ""
            stack.append("dq" if c == '"' else "sq")
        elif c == "#" and word is None:
            while i < n and text[i] != "\n":
                i += 1
            continue
        elif c in " \t\r":
            end_word()
        elif c == "(" and isinstance(top, int):
            stack[-1] += 1
            end_command()
        elif c == ")" and isinstance(top, int):
            if top:
                stack[-1] -= 1
                end_command()
            else:
                leave()
        elif c in "\n;|&()":
            end_command()
        elif c in "<>":
            if word is not None and word.isdigit():
                word = None  # `2>`: a file descriptor, not an argument
            end_word()
            while i + 1 < n and text[i + 1] in "<>&":
                i += 1
            if text[i - 1:i + 2] == "<<-":
                i += 1
            target = True
        else:
            word = (word or "") + c
        i += 1
    while kept and stack:
        if stack[-1] in ("sq", "dq"):
            stack.pop()
        else:
            leave()
    end_command()
    return done


def reads_stdin(words: list, known: set) -> bool:
    """True when this simple command is a python with no script, no -c and no -m: it reads its program from stdin.
    `known` holds the variables an earlier part of the same text set to an interpreter, and is added to here."""
    words = list(words)
    while words:
        m = ASSIGN.fullmatch(words[0])
        if len(words) > 2 and words[0].startswith("$") and words[1] == "=":  # PowerShell: $py = "C:/.../python.exe"
            m, words = ASSIGN.fullmatch(words[0] + "=" + words[2]), words[2:]
        if m:
            if INTERPRETER.fullmatch(re.split(r"[/\\]", m.group(2))[-1]):
                known.add(m.group(1).lower())
            words.pop(0)
        elif words[0] in BEFORE:
            timed = words.pop(0) == "timeout"
            while timed and words and (words[0].startswith("-") or words[0][:1].isdigit()):
                words.pop(0)
        else:
            break
    if not words:
        return False
    v = VARIABLE.fullmatch(words[0])
    if not (v and (PY_VARIABLE.fullmatch(v.group(1)) or v.group(1).lower() in known)
            or INTERPRETER.fullmatch(re.split(r"[/\\]", words[0])[-1])):
        return False
    args = words[1:]
    while args:
        a = args.pop(0)
        if a == "-":
            return True
        if not a.startswith("-") or a.startswith("--") or re.fullmatch(r"-[A-Za-z]*[cmVh].*", a) and a[1] not in "WX":
            return False  # a script, --version, -c, -m, -V, -h
        if a in ("-W", "-X") and args:
            args.pop(0)
    return True


def blocked(cmd: str) -> bool:
    text, known = strip_heredoc_bodies(cmd or ""), set()
    if PAT.search(text):
        return True
    try:
        return any([reads_stdin(w, known) for w in simple_commands(text)])
    except (IndexError, TypeError):  # a text no shell would read either: PAT has had its say
        return False


def selftest() -> int:
    bad = ["python - <<'EOF'\nprint(1)\nEOF", "cd x && python -", "python3 - < a.py", "py -", "python -I - <<EOF",
           "C:/Python312/python.exe - <<EOF", "echo hi | python -", "(python -)"]
    good = ["python -m pytest", "python -c 'print(1)'", "python tools/office.py roster", "python -I x.py",
            "git log -- a.py", "python script.py -", "pip install x", "python3 -V", "grep 'python -' notes.md",
            "python tools/board.py note --by X \"a hook refusing python - in a shell\"",
            "git commit -m \"hook: no python - in a shell\"",
            # heredoc data is not a command
            "cat > cases.txt <<'EOF'\npython - <<X\npy -\nEOF", "cat > a.md <<-EOF\n\tpython -\n\tEOF\nls",
            "git commit -F - <<'EOF'\nfix\n\npython - hung here\nEOF"]
    bad += ["cat > a <<EOF\nx\nEOF\npython - <<EOF\nprint(1)\nEOF",  # a command after a heredoc's end still counts
            "python - <<'EOF'\npython -\nEOF", "cat <<A <<B\na\nA\nb\nB\npython -"]
    bad += OPEN_BAD
    good += ["cat <<EOF\r\nx\r\nEOF\r\nls\r"]  # a CRLF heredoc ends at `EOF\r`; its data is still data
    bad += FAKE_BAD + WORD_BAD + JOIN_BAD
    # still heredocs: inside "$( )", in $( ) and backticks, a redirect after the word, a `#` mid-word
    good += ["git commit -m \"$(cat <<'EOF'\nfix\npython - hung\nEOF\n)\"", "x=$(cat <<EOF\npython -\nEOF\n)",
             "cat <<EOF>f\npython -\nEOF", "echo a#b; cat <<EOF\npython -\nEOF", "echo \"#\" 'x' <<<s; cat <<EOF\npy -\nEOF"]
    # the interpreter by its path, in quotes, in a variable; no `-` at all; anywhere in a command of several lines
    bad += ['"$PY" -', "$PYTHON - <<'EOF'\nx\nEOF", "${py} -I -", '"C:/Program Files/Python312/python.exe" -',
            "P=/usr/bin/python3; $P - < a.py", "A=1 python3 -", "ls\ncd x\npython.exe - <<EOF\nx\nEOF\nls",
            "python <<'EOF'\nprint(1)\nEOF", "python3 < /dev/null", "cat a.py | python", "python", "ls; python -I < a.py",
            "x=$(python <<EOF\nprint(1)\nEOF\n)", "echo \"$(cat a | python3)\"", "timeout 5 python -", "env python <a.py",
            "if true; then python -; fi", "$py = \"C:/Python312/python.exe\"; & $py -", "python 2>&1 | head", "python -X utf8 -",
            "/usr/bin/python3.12 -W ignore < x"]
    good += ['"$PY" x.py -', "$PYTHON -m pytest -q", '"C:/Program Files/Python312/python.exe" a.py < in.txt',
             "python -m json.tool < a.json", "cat a.json | python -c 'import sys'", "cat a | python x.py", "which python",
             "command -v python", "python --version", "python -V 2>&1", "python -VV", "$EDITOR -", "tar -xf - ",
             "board.py log add --done \"a | python | b\"", "echo 'x; python'", "python \\\n  x.py", "python -Ic 'x'",
             "for f in *.py; do python \"$f\"; done", "FOO=python bar", "python -X utf8 x.py", "(cd a && python x.py)",
             "echo \"$(python x.py) | python\"", "python -W ignore -m x", "# python\nls", "echo it\\'s | cat", "python x.py &> log",
             "git commit -m 'one\ntwo | python\nthree'"]
    fails = [c for c in bad if not blocked(c)] + [c for c in good if blocked(c)]
    for c in fails:
        print("FAIL", repr(c))
    print(f"no_python_stdin selftest: {len(bad) + len(good) - len(fails)} ok, {len(fails)} failed")
    return 1 if fails else 0


def main() -> int:
    if len(sys.argv) > 1 and sys.argv[1] == "selftest":
        return selftest()
    try:
        data = json.load(sys.stdin)
    except Exception:
        return 0
    cmd = (data.get("tool_input") or {}).get("command", "")
    if blocked(cmd):
        print(REASON, file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main())
