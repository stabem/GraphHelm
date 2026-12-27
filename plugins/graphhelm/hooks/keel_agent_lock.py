"""Keel agent lock (#2987, #2989): a PreToolUse hook that refuses three shell forms for Keel agents, and a brief that starts a Keel agent with a bad identity line.

It also refuses a merge (`gh pr merge`, or `gh api` on a pull's `/merge`) to every Keel agent but the
reviewer, and an Edit, Write, MultiEdit or NotebookEdit of an approved journey under
`.graphhelm/journeys/` to every Keel agent; a new journey or a draft (no `status: approved`) stays writable. An MCP tool
whose name holds "merge" is refused like the shell merge. A shell command that writes a journey is not seen: the
lock reads command text, and the reviewer still checks the journey diff.

A project that names its merge command (#3165): `mergeCommand` in its guard file. There, a merge typed
by any caller, the reviewer and the main session included, is refused and the refusal names the command.
The lock stops a merge typed by habit or mistake, not one somebody hides. It reads the parsed command:
`gh` as a command word (or in the text given to `bash -c` and its like), its subcommand, the endpoint of
`gh api` and the query of `gh api graphql`; for a caller that is not a Keel agent a mention in any other
value is not refused. Not seen, as classes: text built at run time, scripts, other launchers, anything
outside a shell tool or a merge tool (the GitHub page), and a session standing outside the project.

Two entries of hooks.json run this file. The broad one, on every tool it lists, fails open. The merge one
(`if` on `gh`, `onFailure: "block"`) calls `decide(raw, strict=True)`, where any failure raises
and the call is refused.

Protected paths (#3073), for every caller: in a project whose guard file lists `protectedPaths`, an edit
of a listed file needs the task's card to name it. `keel_protected_paths.py` beside this file holds the
rule; a failure of it lets the call through. Not seen: an edit made through the shell, and a host that
runs no hook from this file.

The agent files say "no heredoc", "no sleep", "never git stash" and agents broke each of them. This
is the machine side of those sentences. It reads the host's PreToolUse JSON on stdin; the caller is
`agent_type` (absent in a main session, `<plugin>:<agent>` in a plugin subagent; observed on Claude
Code 2.1.323). The agent rules touch only the names below; the protected paths, anyone.

The tool that starts an agent is `Agent`; its input carries `prompt` and
`subagent_type` (host hooks documentation, PreToolUse tool input). Starting a Keel agent
(`keel-author`, `keel-reviewer`, `keel-scout`, `keel-journey-qa`, bare or `keel:`/`graphhelm:` prefixed) is
refused from any caller unless some `Session:` line in the brief has a non-empty name that does not begin
with a Keel role name, and refused when a `Session:` line outside a code span still carries a `<...>`
placeholder in the name position (the template quoted inside a code span is not refused). Any other agent type is never refused.

A refusal is exit 0 with a `permissionDecision: deny` reply, never exit 2. In the broad entry any failure
of the hook lets the command through and says so in a `systemMessage`. A process starts, hidden, only for
the protected paths (`git`, a local read for an edit inside a checkout, plus the card lookup for a listed
file) and for a merge call (`git`, the guard file on origin/main). Codex runs no hook from this file; that is unobserved.

The plugin ships this file and the graphhelm plugin ships a byte-identical copy (a plugin cannot read
a sibling plugin's files); the test beside it keeps the two equal.
"""
import json
import os
from pathlib import Path
import re
import sys

KEEL_AGENTS = frozenset({
    "keel:keel-author", "keel:keel-reviewer", "keel:keel-scout",
    "graphhelm:keel-author", "graphhelm:keel-reviewer",
})
SHELL_TOOLS = ("Bash", "PowerShell")
AGENT_TOOLS = ("Agent",)
EDIT_TOOLS = ("Edit", "Write", "MultiEdit", "NotebookEdit")
# Only the reviewer that approves merges (docs/process/DELIVERY.md section 5); an author or a scout never does.
MERGERS = frozenset({"keel:keel-reviewer", "graphhelm:keel-reviewer"})
# Approved journeys are what proves a change; the agent being proven may not rewrite them.
PROOF_DIRS = (".graphhelm/journeys/",)
ROLE_NAMES = ("keel-author", "keel-reviewer", "keel-scout", "keel-journey-qa")

MESSAGES = {
    "heredoc": ("Keel rule: no heredoc in a shell command. Write the text to a file with the Write tool "
                "and pass its path (git commit -F <file>, gh pr create --body-file <file>)."),
    "sleep": ("Keel rule: no sleep. Wait on the command itself: run it in the background and read its "
              "result when it ends, or give the command a timeout; never poll with a delay."),
    "session": ("Keel rule: the brief to a Keel agent needs an identity line `Session: <session name> [ref] "
                "(keel-author subagent)`. The session name comes first and is never a Keel role name; the role "
                "goes in parentheses after it. Read the session name from the host, fill it in (no `<...>` "
                "placeholder left in a Session line), then brief again."),
    "named": ("Keel rule: this project merges only through `%s` (mergeCommand in .graphhelm/keel-guard.json). "
              "Use that command; never gh pr merge, the merge API or a merge tool. A Keel agent that is not the "
              "approving reviewer does not merge at all."),
    "merge": ("Keel rule: only the approving reviewer merges. Push the branch, open the PR and send its number "
              "and head to the reviewer; never run gh pr merge or the merge API yourself."),
    "proof": ("Keel rule: an approved journey (status: approved) under .graphhelm/journeys/ proves the work, so the agent being proven "
              "never edits them. If a journey looks wrong, say why in the PR and leave the change to the owner."),
    "stash": ("Keel rule: never git stash (the stash list is shared across worktrees). Commit the work "
              "on its own branch, or copy it to a file; only `git stash list` and `git stash show` are allowed."),
}

ROLE_PATTERN = "(?:(?:keel|graphhelm):)?(?:" + "|".join(ROLE_NAMES) + ")"
SESSION_LINE = re.compile(r"Session:[ \t]*([^\n`]*)")
PLACEHOLDER = re.compile(r"<[^>\n]*>")  # `<your session name>` where the name goes
# The commands that run another command, each with its options that take the next word as their value.
WRAPPERS = {
    "timeout": frozenset({"-s", "--signal", "-k", "--kill-after"}),
    "sudo": frozenset({"-u", "--user", "-g", "--group", "-h", "--host", "-p", "--prompt", "-C", "--close-from",
                       "-D", "--chdir", "-R", "--chroot", "-T", "--command-timeout", "-U", "--other-user",
                       "-r", "--role", "-t", "--type"}),
    "env": frozenset({"-u", "--unset", "-C", "--chdir", "-a", "--argv0"}),
    "nice": frozenset({"-n", "--adjustment"}),
    "xargs": frozenset({"-a", "--arg-file", "-d", "--delimiter", "-E", "-I", "-L", "-n", "--max-args", "-P", "--max-procs",
                        "-s", "--max-chars", "--process-slot-var", "-J", "-R", "-S"}),
    "exec": frozenset({"-a"}),
    "time": frozenset({"-f", "--format", "-o", "--output"}),
}
HEREDOC = re.compile(r"(?<!<)<<(?![<=])-?\s*[\w\\]")
ARITHMETIC = re.compile(r"\(\((?:[^()\n]|\([^()\n]*\))*\)\)")  # `(( mask = 1<<3 ))`: a shift, no heredoc
# Where a PowerShell word ends without a blank: a quoted word or a closed `{...}`; at the start of a command also
# a variable, its `=`, or a number. A `#` or `<#` there opens a comment; inside a word (`a#`, `a<#`) it does not.
PS_WORD_END = re.compile(r"""(?:(?:^|(?<!`)[\s;|&(){},]|\$[\w:]+=)(?:"[^"]*"|'[^']*')|\s\}|(?<!\$)\{[^{}]*\}
                             |(?:^|(?<!`)[\n;|&({])[ \t]*(?:\$[\w:]+(?:[ \t]*[-+*/]?=)?|\d+))$""", re.VERBOSE)
PS_LOOK_BACK = 200, 40  # characters: to where a quoted word or a block starts, and a variable or a number
SEPARATORS = re.compile(r"[;|&\n(){}`]+")
SKIPPED_WORDS = frozenset({"then", "do", "else", "elif", "if", "while", "until", "!", "command", "nohup"})
GIT_OPTIONS_WITH_VALUE = frozenset({"-C", "-c", "--git-dir", "--work-tree", "--namespace",
                                    "--super-prefix", "--config-env", "--attr-source", "--exec-path"})


def is_keel_agent(agent_type):
    return isinstance(agent_type, str) and agent_type in KEEL_AGENTS


def _in_ps_word(text, i, escaped):
    """True when position `i` of a PowerShell text is inside a word; `escaped` as in `code_text`."""
    if i == 0 or i == escaped or text[i - 1] in " \t\r\n;|&(){,":
        return i > 0 and i == escaped
    back = PS_LOOK_BACK[text[i - 1] not in "\"'}"]
    return not PS_WORD_END.search(text, max(0, i - back), i)


def _escaped_end(text, i, escaped, powershell):
    """Where the escaped character at `i` ends, or -1 when the pair is only white space: a line that goes on,
    or in PowerShell a backtick and a blank outside a word."""
    after = text[i + 1]
    blank = after in "\r\n" or (powershell and after in " \t" and not text[i - 1:i].isdigit()
                               and not _in_ps_word(text, i, escaped))
    return -1 if blank else i + 2


def code_text(command, tool):
    """The command with every quoted span replaced by one `Q`; command substitutions stay code.

    A quoted span cannot hide a rule, but `$(...)` inside a double quote is code again (that is where
    `git commit -m "$(cat <<'EOF' ...)"` lives), and a comment is no command.
    """
    escape = "`" if tool == "PowerShell" else "\\"
    out = []
    stack = ["code"]  # "code", "dq", "sq", "sub", "bt", "arith"
    depth = [0]
    i, n, escaped = 0, len(command), -1  # `escaped`: where reading goes on after an escaped character
    while i < n:
        ch = command[i]
        top = stack[-1]
        if top == "sq":
            if ch == "'":
                stack.pop()
            i += 1
            continue
        if ch == escape and top in ("code", "dq", "sub", "bt") and i + 1 < n:
            out.append(" " if top != "dq" else "")
            escaped = _escaped_end(command, i, escaped, tool == "PowerShell")
            i += 2
            continue
        if top == "arith":
            if ch == "(":
                depth[-1] += 1
            elif ch == ")":
                if depth[-1] == 0 and command[i + 1:i + 2] == ")":
                    stack.pop()
                    depth.pop()
                    out.append("Q")
                    i += 2
                    continue
                depth[-1] = max(depth[-1] - 1, 0)
            i += 1
            continue
        if top == "dq":
            if ch == '"':
                stack.pop()
            elif ch == "$" and command[i + 1:i + 2] == "(" and command[i + 2:i + 3] != "(":
                stack.append("sub")
                depth.append(0)
                out.append(" ")
                i += 2
                continue
            elif ch == "`" and tool != "PowerShell":
                stack.append("bt")
                out.append(" ")
            i += 1
            continue
        # code-like: "code", "sub", "bt"
        if tool == "PowerShell" and command.startswith("<#", i) and not _in_ps_word(command, i, escaped):
            i = _comment_end(command, i)
            continue
        if ch == "#" and (not _in_ps_word(command, i, escaped) if tool == "PowerShell" else i != escaped and (
                not out or out[-1] in " \t\n;|&(") and command[i - 1:i] != "$"):
            while i < n and command[i] != "\n":
                i += 1
            continue
        if ch == "'":
            stack.append("sq")
            out.append("Q")
        elif ch == '"':
            stack.append("dq")
            out.append("Q")
        elif ch == "$" and command[i + 1:i + 3] == "((":
            stack.append("arith")
            depth.append(0)
            i += 3
            continue
        elif ch == "$" and command[i + 1:i + 2] == "(":
            stack.append("sub")
            depth.append(0)
            out.append(" ")
            i += 2
            continue
        elif ch == "`" and tool != "PowerShell":
            if top == "bt":
                stack.pop()
            else:
                stack.append("bt")
            out.append(" ")
        elif top == "sub" and ch == "(":
            depth[-1] += 1
            out.append(ch)
        elif top == "sub" and ch == ")":
            if depth[-1] == 0:
                stack.pop()
                depth.pop()
                out.append(" ")
            else:
                depth[-1] -= 1
                out.append(ch)
        else:
            out.append(ch)
        i += 1
    return "".join(out)


def _without_shifts(text):
    """The text with the `<<` of each arithmetic command blanked, so it opens no heredoc."""
    return ARITHMETIC.sub(lambda found: found[0].replace("<<", "  "), text)


def _comment_end(text, i):
    """The index after the PowerShell block comment at `i`; one without an end runs nothing after it."""
    end = text.find("#>", i + 2)
    return end + 2 if end >= 0 else len(text)


def _takes_next(option, with_value):
    """True when `option` takes the next word as its value: `-n`, `-En`, `--signal`, but not `-n5`."""
    if option.startswith("--"):
        # A long option may be cut short: `--adj 5`.
        return len(option) > 2 and any(name.startswith(option) for name in with_value)
    at = next((at for at, letter in enumerate(option) if "-" + letter in with_value), 0)
    return 0 < at == len(option) - 1


def _without_prefix(words):
    """The words from the command word on: keywords, assignments and wrappers with their options are dropped."""
    words = list(words)
    while words:
        wrapper = _base(words[0]).removesuffix(".exe")
        if words[0] in SKIPPED_WORDS or re.fullmatch(r"[A-Za-z_]\w*=.*", words[0], re.DOTALL):
            words.pop(0)
        elif wrapper in WRAPPERS:
            words.pop(0)
            while words and words[0].startswith("-"):
                del words[:2 if _takes_next(words[0], WRAPPERS[wrapper]) else 1]
            if wrapper == "timeout" and words:
                words.pop(0)  # the duration
        else:
            break
    return words


def _first_words(segment):
    return _without_prefix(segment.split())


def _base(word):
    return re.split(r"[\\/]", word)[-1].lower()


def _git_subcommand(args):
    i = 0
    while i < len(args) and args[i].startswith("-"):
        i += 2 if args[i] in GIT_OPTIONS_WITH_VALUE else 1
    if i >= len(args):
        return None, []
    return args[i], args[i + 1:]


GH_MERGE_API = re.compile(r"pulls/[^\s'\"/]+/merge\b|/merge['\"]?(?:\s|$)")
# Read on the raw text, quotes included, so `bash -c "gh pr merge 1"` or a curl PUT to the merge
# endpoint is refused too. A commit message that quotes these words is refused as well: write it
# with -F <file>.
RAW_MERGE = re.compile(r"\bgh(?:\.exe)?\s+pr\s+merge\b|pulls/[^\s'\"/]+/merge\b", re.IGNORECASE)
# What the parsed-command reader (`_commands`) and `typed_merge` use.
GH_LONG_WITH_VALUE = frozenset({"--repo", "--method", "--header", "--raw-field", "--field", "--jq",
                                "--template", "--input", "--hostname", "--preview", "--cache"})
GH_SHORT_WITH_VALUE = frozenset("RXHfFqtp")
GH_FIELD_FLAGS = frozenset({"-f", "-F", "--field", "--raw-field"})
GRAPHQL_MERGE = re.compile(r"\b(?:mergePullRequest|enablePullRequestAutoMerge|enqueuePullRequest)\s*\(")
HEREDOC_OPEN = re.compile(r"<<-?[ \t]*\\?(['\"]?)([A-Za-z_]\w*)\1")
PS_TARGET = re.compile(r"(?:\[[^\]]*\])?\$[\w:.]+[-+*/]?")  # what stands before the `=` of `$r = gh ...`
SHELL_DEPTH = 1  # how many `bash -c` texts are read inside one another
MAX_NESTING = 20  # substitutions read inside one another; deeper, a parenthesis only separates commands
MAX_ARITHMETIC = 200  # characters a `$((...))` is looked through
MAX_READ = 200_000  # characters; above it the merge rule searches the text for a merge instead
APPROVED = re.compile(r"^status:\s*['\"]?approved\b", re.MULTILINE)


def _options(words):
    """(flag, value) for each argument of a `gh` command; a positional has the flag ""."""
    rest = iter(words)
    for word in rest:
        if word.startswith("--"):
            name, equals, value = word.partition("=")
            yield name, value if equals or name not in GH_LONG_WITH_VALUE else next(rest, "")
        elif word.startswith("-") and len(word) > 1:
            for at, letter in enumerate(word[1:], 1):
                if letter in GH_SHORT_WITH_VALUE:
                    yield "-" + letter, word[at + 1:].lstrip("=") or next(rest, "")
                    break
        else:
            yield "", word


def _gh_merge(words):
    """True when these `gh` arguments merge. Only the subcommand, the endpoint of `api` and, for
    `graphql`, its query field decide; the value of any other flag never does."""
    parsed = list(_options(words))
    args = [value for flag, value in parsed if not flag]
    if args[:2] == ["pr", "merge"]:
        return True
    if args[:1] != ["api"] or len(args) < 2:
        return False
    endpoint = re.split(r"[?#]", args[1])[0].rstrip("/")
    if endpoint.rsplit("/", 1)[-1] != "graphql":
        return endpoint.endswith("/merge")
    return any(flag in GH_FIELD_FLAGS and value.startswith("query=") and GRAPHQL_MERGE.search(value)
               for flag, value in parsed)


def _arithmetic_end(text, i):
    """The index after the `))` that closes the `$((` at `i`, or 0 when it is not arithmetic."""
    depth = 0
    for at in range(i + 1, min(len(text), i + MAX_ARITHMETIC)):
        depth += {"(": 1, ")": -1}.get(text[at], 0)
        if not depth:
            return at + 1 if text[at - 1] == ")" else 0
    return 0


def _scan(text, i, closer, level, powershell, found, mark):
    """Append to `found` the commands of `text` from `i` up to `closer`, each a list of words with the
    quotes taken off; return where reading goes on. A substitution stays in its command as the word `_`
    and its own commands are appended too. Heredoc and here-string bodies are data. With a `mark`, a quoted
    span is that mark instead of its text. Linear in the text."""
    escape = "`" if powershell else "\\"
    words, word, heredocs = [], [], []
    quote, quoted, braces = "", False, 0
    n, escaped = len(text), -1  # `escaped`: where reading goes on after an escaped character

    def end_word():
        nonlocal quoted, braces
        if word or quoted:
            words.append("".join(word))
        word.clear()
        quoted, braces = False, 0

    def end_command():
        end_word()
        if words:
            found.append(list(words))
            words.clear()

    while i < n:
        ch, after = text[i], text[i + 1:i + 2]
        deeper = level < MAX_NESTING
        if quote == "'":
            if ch == "'":
                quote = ""
            elif not mark:
                word.append(ch)
            i += 1
        elif ch == escape and after:
            escaped = _escaped_end(text, i, escaped, powershell)
            if escaped < 0 and not (mark and quote):
                end_word()
            elif not quote:
                word.append(mark if mark and after.isspace() else after)
            elif not mark:  # a backslash stays inside double quotes: a Windows path
                word.append(after if powershell or after in '$"\\`' else ch + after)
            i += 2
        elif ch == closer and not quote:
            break
        elif ch == "$" and after == "(" and deeper and text[i + 2:i + 3] == "(" and _arithmetic_end(text, i):
            word.append("_")
            i = _arithmetic_end(text, i)
        elif ch == "$" and after == "(" and deeper:
            word.append("_")
            i = _scan(text, i + 2, ")", level + 1, powershell, found, mark)
        elif ch == "`" and not powershell and deeper:
            word.append("_")
            i = _scan(text, i + 1, "`", level + 1, powershell, found, mark)
        elif quote:
            if ch == quote:
                quote = ""
            elif not mark:
                word.append(ch)
            i += 1
        elif powershell and ch == "@" and after in ("'", '"') and text[i + 2:i + 3] in ("\r", "\n"):
            end = text.find("\n" + after + "@", i + 2)
            word.append(mark or (text[i + 2:end] if end >= 0 else ""))
            quoted = True
            i = end + 3 if end >= 0 else n
        elif ch in "'\"":
            quote, quoted = ch, True
            word.append(mark)
            i += 1
        elif ch == "(" and deeper:
            if words or word:
                word.append("_")  # an argument; at the start of a command it only groups
            i = _scan(text, i + 1, ")", level + 1, powershell, found, mark)
        elif ch in " \t\r":
            end_word()
            i += 1
        elif powershell and text.startswith("<#", i) and not _in_ps_word(text, i, escaped):
            i = _comment_end(text, i)
        elif ch == "#" and not (_in_ps_word(text, i, escaped) if powershell else word or quoted):
            end = text.find("\n", i)
            i = end if end >= 0 else n
        elif ch == "<" and after == "<" and not powershell and text[i - 1:i] != "<" and HEREDOC_OPEN.match(text, i):
            opened = HEREDOC_OPEN.match(text, i)
            end_word()
            heredocs.append(opened[2])
            i = opened.end()
        elif ch == "\n":
            end_command()
            i += 1
            for delimiter in heredocs:
                line = None
                while line != delimiter and i < n:
                    end = text.find("\n", i)
                    end = end if end >= 0 else n
                    line, i = text[i:end].strip(), end + 1
            heredocs.clear()
        elif ch in ";|&()" or (ch == "{" and not word) or (ch == "}" and not braces):
            end_command()
            i += 1
        elif (ch == "=" and powershell and len(words) <= 1 and len(word) < 200
              and PS_TARGET.fullmatch("".join(words) + "".join(word))):
            words.clear()
            word.clear()
            i += 1
        else:
            braces += {"{": 1, "}": -1}.get(ch, 0)
            word.append(ch)
            i += 1
    end_command()
    return i + 1


def _commands(command, tool, mark=""):
    """The simple commands of a line as word lists, without what stands before the command word."""
    found = []
    if len(command) <= MAX_READ:
        powershell = tool == "PowerShell"
        _scan(command if powershell else _without_shifts(command), 0, "", 0, powershell, found, mark)
    return [words for words in map(_without_prefix, found) if words]


def _inner(words):
    """(text, tool) a shell is told to run (`bash -c`, `pwsh -Command`, `cmd /c`, `eval`), else ("", "")."""
    name = _base(words[0]).removesuffix(".exe")
    if name == "eval":
        return " ".join(words[1:]), "Bash"
    for at, word in enumerate(words[1:], 1):
        flag = word.lower()
        if name in ("bash", "sh", "zsh") and re.fullmatch(r"-[a-z]*c", flag):
            return " ".join(words[at + 1:at + 2]), "Bash"
        if name in ("pwsh", "powershell") and len(flag) > 1 and "-command".startswith(flag):
            return " ".join(words[at + 1:]), "PowerShell"
        if name == "cmd" and flag in ("/c", "//c", "/k"):
            return " ".join(words[at + 1:]), "PowerShell"  # no backslash escapes
    return "", ""


def typed_merge(command, tool, depth=0):
    """True when the command types a merge; a mention inside a quoted value is not one. Above
    `MAX_READ` characters the command is not parsed and any merge in its text counts."""
    if len(command) > MAX_READ:
        return bool(RAW_MERGE.search(command) or GRAPHQL_MERGE.search(command))
    for words in _commands(command, tool):
        if _base(words[0]) in ("gh", "gh.exe"):
            if _gh_merge(words[1:]):
                return True
        elif depth < SHELL_DEPTH:
            text, inner = _inner(words)
            if text and typed_merge(text, inner, depth + 1):
                return True
    return False


def refusal(command, tool="Bash", may_merge=True):
    """(rule, message) for a refused command, else None. Pure; the table test drives it."""
    code = code_text(command, tool)
    if not may_merge and (RAW_MERGE.search(command) or typed_merge(command, tool)):
        return "merge", MESSAGES["merge"]
    if tool == "Bash" and HEREDOC.search(_without_shifts(code)):
        return "heredoc", MESSAGES["heredoc"]
    # Two readings, so neither can lose a refusal: the segments of the line, then the parsed commands, which
    # also see into substitutions. Both take a quoted span as `Q`.
    for words in [_first_words(segment) for segment in SEPARATORS.split(code)] + _commands(command, tool, mark="Q"):
        if not words:
            continue
        name = _base(words[0])
        if name in ("start-sleep", "start-sleep.exe") or (name in ("sleep", "sleep.exe") and len(words) > 1):
            return "sleep", MESSAGES["sleep"]
        if name in ("git", "git.exe"):
            sub, rest = _git_subcommand(words[1:])
            if sub == "stash" and not (rest and rest[0] in ("list", "show")):
                return "stash", MESSAGES["stash"]
        if not may_merge and name in ("gh", "gh.exe") and len(words) > 1:
            if words[1:3] == ["pr", "merge"]:
                return "merge", MESSAGES["merge"]
            if words[1] == "api" and GH_MERGE_API.search(command):
                return "merge", MESSAGES["merge"]
    return None


def _approved(path):
    """True when the journey file, or the `.journey.yaml` a compiled `.json` comes from, says
    `status: approved`. A new file or a draft is not approved."""
    candidates = [path]
    if path.suffix == ".json":
        candidates.append(path.with_name(path.name[:-5] + ".journey.yaml"))
    for candidate in candidates:
        try:
            if candidate.is_file() and APPROVED.search(candidate.read_text(encoding="utf-8", errors="replace")):
                return True
        except OSError:
            continue
    return False


def edit_refusal(tool_input, cwd=None):
    """(rule, message) when an edit tool targets an approved journey, else None."""
    if not isinstance(tool_input, dict):
        return None
    path = tool_input.get("file_path") or tool_input.get("notebook_path")
    if not isinstance(path, str):
        return None
    norm = "/" + path.replace("\\", "/").lstrip("/").lower()  # Windows opens the file in any letter case
    if not any("/" + d in norm for d in PROOF_DIRS):
        return None
    target = Path(path.replace("\\", "/"))
    if not target.is_absolute() and isinstance(cwd, str):
        target = Path(cwd) / target
    if _approved(target):
        return "proof", MESSAGES["proof"]
    return None


def _agent_refusal(tool_input):
    """(rule, message) when this Agent call starts a Keel agent with a bad identity line, else None."""
    if not isinstance(tool_input, dict):
        return None
    agent = tool_input.get("subagent_type")
    if not isinstance(agent, str) or not re.fullmatch(ROLE_PATTERN, agent.strip(), re.IGNORECASE):
        return None
    prompt = tool_input.get("prompt")
    prompt = prompt if isinstance(prompt, str) else ""
    good = False
    for found in SESSION_LINE.finditer(prompt):
        name = re.sub(r"^[\s*\"'(\[]+", "", found.group(1))
        if PLACEHOLDER.match(name):
            line_start = prompt.rfind("\n", 0, found.start()) + 1
            if prompt.count("`", line_start, found.start()) % 2 == 0:
                return "session", MESSAGES["session"]  # an unfilled template outside a code span
            continue  # the template quoted in a code span is not the identity line
        if name and not re.match(ROLE_PATTERN, name, re.IGNORECASE):
            good = True  # a brief may quote the wrong form before or after the real line
    return None if good else ("session", MESSAGES["session"])


def _sibling():
    """`keel_protected_paths`, from beside this file: it reads the project's guard file."""
    here = os.path.dirname(os.path.abspath(__file__))
    if sys.path[:1] != [here]:  # the host starts this file with runpy, which does not add its folder
        sys.path.insert(0, here)
    import keel_protected_paths
    return keel_protected_paths


def _named_refusal(event, found):
    """The refusal of a merge call in a project that names its merge command, else `found` unchanged."""
    tool, tool_input, cwd = event.get("tool_name"), event.get("tool_input"), event.get("cwd")
    if found is not None and found[0] != "merge":
        return found
    if found is None:
        if tool in SHELL_TOOLS:
            command = tool_input.get("command") if isinstance(tool_input, dict) else None
            if not (isinstance(command, str) and typed_merge(command, tool)):
                return None
        elif not (isinstance(tool, str) and tool.startswith("mcp__") and "merge" in tool.lower()):
            return None
    named = _sibling().merge_command(cwd) if isinstance(cwd, str) and cwd else None
    return ("merge", MESSAGES["named"] % named) if named else found


def _protected(event):
    """(refusal, note) from the protected paths. Contained: its failure never stops the other rules."""
    if event.get("tool_name") not in EDIT_TOOLS:
        return None, None
    try:
        return _sibling().edit_refusal(event.get("tool_input"), event.get("cwd"))
    except Exception as error:  # fail open, and say so
        return None, "keel protected paths skipped: " + type(error).__name__


def decide(raw, strict=False):
    """The JSON line to print for this stdin (bytes), or None to say nothing. Raises only when `strict`,
    the merge entry of hooks.json, which refuses the call on any failure."""
    contained = () if strict else Exception  # strict catches nothing: the gate refuses the call
    try:
        event = json.loads(raw.decode("utf-8", errors="replace"))
        if not isinstance(event, dict):
            raise ValueError("input is not an object")
        tool_input = event.get("tool_input")
        if event.get("tool_name") in AGENT_TOOLS:
            found = _agent_refusal(tool_input)
        elif is_keel_agent(event.get("agent_type")) and event.get("tool_name") in SHELL_TOOLS:
            command = tool_input.get("command") if isinstance(tool_input, dict) else None
            may_merge = event.get("agent_type") in MERGERS
            found = refusal(command, event["tool_name"], may_merge) if isinstance(command, str) else None
        elif is_keel_agent(event.get("agent_type")) and event.get("tool_name") in EDIT_TOOLS:
            found = edit_refusal(tool_input, event.get("cwd"))
        elif (is_keel_agent(event.get("agent_type")) and isinstance(event.get("tool_name"), str)
              and event["tool_name"].startswith("mcp__") and "merge" in event["tool_name"].lower()
              and event.get("agent_type") not in MERGERS):
            found = "merge", MESSAGES["merge"]
        else:
            found = None
        note = None
        try:
            found = _named_refusal(event, found)
        except contained as error:  # a refusal already decided stands
            note = "keel merge command not checked: " + type(error).__name__
        if found is None and not strict:
            found, skipped = _protected(event)
            note = skipped or note
        if found is None:
            return json.dumps({"systemMessage": note}) if note else None
        return json.dumps({"hookSpecificOutput": {
            "hookEventName": "PreToolUse",
            "permissionDecision": "deny",
            "permissionDecisionReason": found[1],
        }})
    except contained as error:  # fail open, and say so
        return json.dumps({"systemMessage": "keel agent lock skipped: " + type(error).__name__})


def main():
    reply = decide(sys.stdin.buffer.read())
    if reply is not None:
        sys.stdout.write(reply + "\n")
    return 0


if __name__ == "__main__":
    try:
        code = main()
    except BaseException:  # noqa: BLE001 - nothing here may turn into exit 2
        sys.stdout.write('{"systemMessage": "keel agent lock skipped: hook failed"}\n')
        code = 0
    sys.stdout.flush()
    os._exit(code)
