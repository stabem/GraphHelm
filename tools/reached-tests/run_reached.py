#!/usr/bin/env python3
"""Run the reached-test plan with bounded build-slot leases.

The selector owns reachability. This runner owns only orchestration: short adjacent Cargo
checks use one bounded slot batch by default; --no-batch-slot opts out and --batch-slot
remains accepted for compatibility. Format, Python, and Studio steps run directly. No command is passed through a shell. Whole-package plans are expanded
by the selector into explicit Cargo targets; a target requiring features runs with
those features (#1280), and anything the selector cannot run is reported as unsupported
and remains incomplete rather than being silently skipped.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import math
import os
import shutil
import subprocess
import sys
import traceback
import tempfile
import time
import re
from pathlib import Path
from typing import Any

# Owner rule: children run hidden in the calling terminal, never in a new console window.
NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0


MAX_CAPTURE = 4000
MAX_VITEST_REPORT = 2 * 1024 * 1024
_SHELL_MARKERS = ("&&", "||", "|", ">", "<", "`", "$(")
_SHELL_EXECUTABLES = {"sh", "bash", "cmd", "cmd.exe", "powershell", "powershell.exe", "pwsh", "pwsh.exe"}
_CARGO_TEST_TARGET_FLAGS = ("--test", "--bin", "--lib", "--doc", "--example")
_UNITTEST_ZERO = re.compile(r"\bRan\s+0\s+tests?\b")
_BATCH_SCHEMA = "graphhelm.slot-batch/1"
_BATCH_RESULT_SCHEMA = "graphhelm.slot-batch-result/1"
_BATCH_STOP_REASONS = {"exhausted", "leaseBoundary", "deadline", "childFailure", "spawnFailure"}
# The selector and the judges come from this folder, so a runner pointed at another checkout with
# --repo applies its own rules there and a change cannot rewrite what judges it.
BESIDE = Path(__file__).resolve().parent
# Judge script -> whether it must be told the repository (the others read their working directory).
JUDGES = {"claude_plugin_check.py": False, "plugin_shipped_digest.py": True,
          "plugin_version_guard.py": False, "test_no_console_window.py": True}
SELECTOR_TIMEOUT = 900
# The steps that run the GraphHelm program judge the head, so they need a build of it.
INSTALL_OBSERVER = ".graphhelm/fixtures/install-first-use/test_run.py"  # the step the selector plans
INSTALL_CHECK = ".graphhelm/fixtures/install-first-use/run.py"  # owns "is this CLI built from the head"
HEAD_CLI_BUILD = ["cargo", "+1.97.1", "build", "--locked", "-p", "graphhelm-cli", "--bin", "graphhelm"]
_GAP_PROBE = "import runpy, sys; print(runpy.run_path(sys.argv[1])['provenance_gap']() or '')"


def _git(repo: Path, *args: str) -> str:
    return subprocess.run(["git", *args], cwd=repo, check=True, capture_output=True, text=True,
                          stdin=subprocess.DEVNULL, creationflags=NO_WINDOW, timeout=300).stdout.strip()


def _tail(path: Path) -> str:
    try:
        with path.open("rb") as stream:
            stream.seek(0, 2)
            stream.seek(max(0, stream.tell() - MAX_CAPTURE))
            data = stream.read().decode("utf-8", errors="replace")
    except OSError as exc:
        return f"<log unavailable: {exc}>"
    return data[-MAX_CAPTURE:]


def _absolute(value: str) -> Path:
    candidate = Path(value).expanduser()
    return candidate if candidate.is_absolute() else Path(os.path.join(os.getcwd(), str(candidate)))


def _machine_env() -> dict[str, str]:
    """The environment, without a GRAPHHELM_CLI that names no file: it is a default of the machine,
    so a dead one is passed over instead of being handed on."""
    env = os.environ.copy()
    if env.get("GRAPHHELM_CLI") and not _absolute(env["GRAPHHELM_CLI"]).is_file():
        del env["GRAPHHELM_CLI"]
    return env


def _resolve_graphhelm(args: argparse.Namespace) -> Path:
    """Select and resolve the GraphHelm executable once for this run."""
    explicit = getattr(args, "graphhelm", None)
    configured = explicit or _machine_env().get("GRAPHHELM_CLI")
    if configured:
        candidate = _absolute(configured)
        if not candidate.is_file():
            raise RuntimeError(f"--graphhelm does not name an existing executable: {configured}")
        return candidate
    found = shutil.which("graphhelm")
    if not found:
        raise RuntimeError("graphhelm executable was not found on PATH")
    candidate = Path(found) if os.path.isabs(found) else Path(os.path.join(os.getcwd(), found))
    if not candidate.is_file():
        raise RuntimeError(f"graphhelm PATH entry is not an existing executable: {found}")
    return candidate


def _selector(repo: Path, base: str, head: str, log: Path, graphhelm: Path | None = None) -> dict[str, Any]:
    selector = BESIDE / "reached_tests.py"
    if not selector.is_file():
        raise RuntimeError(f"selector missing beside the runner: {selector}")
    env = _machine_env()
    if graphhelm is not None:
        env["GRAPHHELM_CLI"] = str(graphhelm)
        env["PATH"] = str(graphhelm.parent) + os.pathsep + env.get("PATH", "")
    try:
        proc = subprocess.run(
            [sys.executable, str(selector), "--repo", str(repo), "--base", base, "--head", head, "--json"],
            cwd=repo, capture_output=True, text=True, env=env, stdin=subprocess.DEVNULL,
            creationflags=NO_WINDOW, timeout=SELECTOR_TIMEOUT
        )
    except subprocess.TimeoutExpired as exc:
        raise RuntimeError(f"selector did not answer in {SELECTOR_TIMEOUT} s") from exc
    log.write_text(proc.stdout + ("\n[selector stderr]\n" + proc.stderr if proc.stderr else ""), encoding="utf-8")
    if proc.returncode:
        raise RuntimeError(f"selector failed ({proc.returncode}); see {log}")
    try:
        return json.loads(proc.stdout)
    except (OSError, json.JSONDecodeError) as exc:
        raise RuntimeError(f"selector did not produce JSON: {exc}") from exc


def _steps(plan: dict[str, Any]) -> tuple[list[dict[str, Any]], str | None]:
    raw = plan.get("steps")
    if not isinstance(raw, list):
        return [], "selector steps must be a list"
    result = []
    for index, step in enumerate(raw):
        if not isinstance(step, dict) or not isinstance(step.get("argv"), list) or not step["argv"]:
            return [], f"invalid selector step {index}"
        if any(not isinstance(arg, str) or not arg for arg in step["argv"]):
            return [], f"invalid argv in selector step {index}"
        observer_argv = ["powershell.exe", "-NoProfile", "-ExecutionPolicy", "Bypass",
                         "-File", "tools/no-window/test_observe.ps1"]
        allowed_observer = (step["argv"] == observer_argv and step.get("cwd", ".") == "."
                            and step.get("slot") is False)
        if (step["argv"][0].lower() in _SHELL_EXECUTABLES and not allowed_observer) or any(
            any(marker in arg for marker in _SHELL_MARKERS) for arg in step["argv"]
        ):
            return [], f"shell syntax is forbidden in selector step {index}; use argv entries"
        cwd = step.get("cwd", ".")
        if cwd != "." and cwd not in STUDIO_APPS:
            return [], f"invalid cwd in selector step {index}: {cwd!r}"
        if type(step.get("slot")) is not bool:
            return [], f"slot must be boolean in selector step {index}"
        argv = step["argv"]
        if argv[:2] == ["cargo", "+1.97.1"]:
            try:
                command = argv[2]
            except IndexError:
                return [], f"incomplete Cargo argv in selector step {index}"
            if command in ("build", "test", "clippy") and not step["slot"]:
                return [], f"Cargo {command} must use a build slot in selector step {index}"
            if command == "fmt" and step["slot"]:
                return [], f"Cargo fmt must run outside the build slot in selector step {index}"
            if command == "test" and not any(flag in argv for flag in _CARGO_TEST_TARGET_FLAGS):
                return [], f"unscoped Cargo test is forbidden in selector step {index}; use an explicit target"
        observer = step.get("observer")
        if observer not in (None, "browser"):
            return [], f"invalid observer in selector step {index}"
        result.append({"argv": argv, "cwd": cwd, "slot": step["slot"], "observer": observer})
    return result, None


def _whole_reason(plan: dict[str, Any], reason: str | None) -> str | None:
    whole = bool(plan.get("packages")) or bool(plan.get("wholePackage"))
    whole = whole or any(isinstance(step, dict) and step.get("whole") for step in plan.get("steps", []))
    if whole and not reason:
        return "whole-package reach requires --allow-whole-package with an explicit reason"
    return None


def _slot_telemetry(path: Path, command: list[str]) -> tuple[float | None, float | None]:
    """Read only the final slot envelope, after bounded backwards log reading."""
    if len(command) < 4 or command[1:4] != ["--json", "workspace", "slot"]:
        return None, None
    text = _tail(path)
    lines = [line for line in text.splitlines() if line.strip()]
    if not lines:
        return None, None
    try:
        value = json.loads(lines[-1])
    except json.JSONDecodeError:
        return None, None
    if not isinstance(value, dict) or value.get("command") != "workspace.slot":
        return None, None
    data = value.get("data")
    if not isinstance(data, dict) or not ("waitedSeconds" in data and "heldSeconds" in data):
        return None, None
    waited, held = data.get("waitedSeconds"), data.get("heldSeconds")
    if not all(isinstance(v, (int, float)) and math.isfinite(v) and v >= 0 for v in (waited, held)):
        return None, None
    return float(waited), float(held)


# #1829: the Studio app folders whose local Node tools a step may run; each has its own lockfile.
STUDIO_APPS = ("apps/studio",)


def _studio_app(repo: Path, cwd: Path) -> str | None:
    """The Studio app folder `cwd` is, relative to the repo, or None."""
    return next((app for app in STUDIO_APPS if cwd == repo / app), None)


def studio_install_problem(studio: Path) -> str | None:
    """Return why apps/studio/node_modules is not whole, or None. Reads files only; never repairs."""
    modules = studio / "node_modules"
    if not (modules / ".bin").is_dir():
        return "node_modules/.bin is missing"
    try:
        wanted = json.loads((studio / "package-lock.json").read_text(encoding="utf-8")).get("packages", {})
        have = json.loads((modules / ".package-lock.json").read_text(encoding="utf-8")).get("packages", {})
    except (OSError, ValueError):
        return "node_modules/.package-lock.json or package-lock.json is missing or unreadable"
    for key, meta in wanted.items():
        if not key or meta.get("optional") or meta.get("peer"):
            continue
        if key not in have or have[key].get("version") != meta.get("version"):
            return f"{key} is missing or differs from package-lock.json"
    return None


STUDIO_INSTALL_TIMEOUT = 900


def _is_lane_worktree(repo: Path) -> bool:
    """A linked worktree has a `.git` file; the main checkout has a `.git` directory."""
    return (repo / ".git").is_file()


def _install_absent_studio(repo: Path, studio: Path) -> None:
    """Run a hidden `npm ci` when node_modules is wholly absent, in a lane worktree only.

    A half-installed tree and the main checkout (a running Studio may hold locks) are never touched.
    """
    if (studio / "node_modules").exists() or not _is_lane_worktree(repo):
        return
    npm = shutil.which("npm") or "npm"
    app = studio.relative_to(repo).as_posix()
    print(f"[reached-tests] {app}/node_modules is absent: npm ci in {studio}", file=sys.stderr, flush=True)
    try:
        proc = subprocess.run([npm, "ci"], cwd=studio, capture_output=True, text=True,
                              timeout=STUDIO_INSTALL_TIMEOUT, stdin=subprocess.DEVNULL,
                              creationflags=NO_WINDOW)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise RuntimeError(f"npm ci in {app} failed ({type(exc).__name__})") from exc
    if proc.returncode != 0:
        raise RuntimeError(f"npm ci in {app} failed (exit {proc.returncode}): {(proc.stderr or '')[-400:]}")


def _resolve_argv(repo: Path, cwd: Path, argv: list[str]) -> list[str]:
    """Resolve local Node package entrypoints without npx downloading anything."""
    if not argv or argv[0] != "npx":
        return argv
    app = _studio_app(repo, cwd)
    if len(argv) < 2 or app is None:
        raise RuntimeError("npx is allowed only for a local Studio tool")
    package = argv[1]
    _install_absent_studio(repo, cwd)
    problem = studio_install_problem(cwd)
    if problem:
        raise RuntimeError(
            f"{app} install is not whole ({problem}); run `npm ci` in {app}. "
            "A running Studio may lock files in node_modules (EPERM): stop it first, or rename the locked .node file aside. "
            "Not repaired automatically.")
    command = _effective_argv(repo, cwd, argv, graphhelm=None)
    if not Path(command[1]).is_file():
        raise RuntimeError(f"local Studio tool missing: {package}; run npm ci in {app}")
    return command


def _vitest_step(step: dict[str, Any]) -> bool:
    return step["cwd"] in STUDIO_APPS and step["argv"][:2] == ["npx", "vitest"]


def _vitest_evidence(path: Path) -> tuple[dict[str, Any] | None, str | None]:
    try:
        if path.stat().st_size > MAX_VITEST_REPORT:
            return None, "Vitest report exceeds size limit"
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        return None, f"Vitest report missing or malformed: {type(exc).__name__}"
    fields = ("numTotalTests", "numPassedTests", "numFailedTests", "numPendingTests", "numTodoTests",
              "numFailedTestSuites")
    if not isinstance(data, dict) or any(type(data.get(key)) is not int or data[key] < 0 for key in fields):
        return None, "Vitest report has invalid counts"
    if type(data.get("success")) is not bool or not isinstance(data.get("testResults"), list):
        return None, "Vitest report has invalid result fields"
    passed, failed = data["numPassedTests"], data["numFailedTests"]
    if passed + failed + data["numPendingTests"] + data["numTodoTests"] > data["numTotalTests"]:
        return None, "Vitest report has inconsistent counts"
    evidence = {"passed": passed, "failed": failed, "skipped": data["numPendingTests"] + data["numTodoTests"],
                "errors": data["numFailedTestSuites"], "total": data["numTotalTests"],
                "success": data["success"], "files": len(data["testResults"]), "report": str(path)}
    return evidence, None


def _browser_toolchain_ready() -> bool:
    project = os.environ.get("GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT")
    return bool(project) and (Path(project) / "node_modules" / "@playwright" / "test").is_dir()


def _cargo(argv: list[str]) -> bool:
    return len(argv) >= 3 and argv[0] == "cargo" and argv[1].startswith("+")


def _fmt_check(argv: list[str]) -> bool:
    return _cargo(argv) and argv[2:] == ["fmt", "--all", "--", "--check"]


def _batchable(step: dict[str, Any]) -> bool:
    argv = step["argv"]
    return bool(step["slot"] and _cargo(argv) and not _fmt_check(argv))


def _execution_order(steps: list[dict[str, Any]], batch_slot: bool) -> list[dict[str, Any]]:
    """Return execution entries while retaining each selector index."""
    entries = [{**step, "index": index} for index, step in enumerate(steps)]
    if not batch_slot:
        return entries
    fmts = [entry for entry in entries if _fmt_check(entry["argv"])]
    rest = [entry for entry in entries if not _fmt_check(entry["argv"])]
    first_cargo = next((index for index, entry in enumerate(rest) if entry["slot"] and _cargo(entry["argv"])), len(rest))
    return rest[:first_cargo] + fmts + rest[first_cargo:]


# #1892: libtest threads scale with the host instead of a fixed 2. One thread per ~1.5 GB of free
# memory and per two logical cores, never below the old floor of 2 and never above 8:
# at 16 threads with 2.3 GB free, a runtime_http test could not bind its port.
TEST_THREADS_FLOOR = 2
TEST_THREADS_CEILING = 8
GB_PER_TEST_THREAD = 1.5


def _free_memory_gb() -> float | None:
    """Free physical memory in GB, or None when the host does not say."""
    try:
        if os.name == "nt":
            import ctypes

            class _Status(ctypes.Structure):
                _fields_ = [("dwLength", ctypes.c_ulong), ("dwMemoryLoad", ctypes.c_ulong),
                            ("ullTotalPhys", ctypes.c_ulonglong), ("ullAvailPhys", ctypes.c_ulonglong),
                            ("ullTotalPageFile", ctypes.c_ulonglong), ("ullAvailPageFile", ctypes.c_ulonglong),
                            ("ullTotalVirtual", ctypes.c_ulonglong), ("ullAvailVirtual", ctypes.c_ulonglong),
                            ("ullAvailExtendedVirtual", ctypes.c_ulonglong)]
            status = _Status()
            status.dwLength = ctypes.sizeof(_Status)
            if not ctypes.windll.kernel32.GlobalMemoryStatusEx(ctypes.byref(status)):
                return None
            return status.ullAvailPhys / 1e9
        return os.sysconf("SC_AVPHYS_PAGES") * os.sysconf("SC_PAGE_SIZE") / 1e9
    except (AttributeError, OSError, ValueError):
        return None


# #1962: a review's tests starved the owner's Runtime into an allocation abort. Free memory below
# this reserve is never spent on test parallelism: threads drop to 1 and executables run one at a
# time. GiB; `--memory-reserve-gib` or GRAPHHELM_MEMORY_RESERVE_GIB overrides it.
MEMORY_RESERVE_GIB = 3.0


def _reserve_gb(gib: float | None = None) -> float:
    """The reserve in the GB unit `_free_memory_gb` reports."""
    if gib is None:
        try:
            gib = float(os.environ.get("GRAPHHELM_MEMORY_RESERVE_GIB", MEMORY_RESERVE_GIB))
        except ValueError:
            gib = MEMORY_RESERVE_GIB
    return max(0.0, gib) * (1 << 30) / 1e9


def _test_threads(free_gb: float | None, cores: int | None, reserve_gb: float = 0.0) -> int:
    """Threads for every cargo test step: the floor when memory or cores are unknown or short,
    and 1 when free memory is at or under the reserve."""
    if free_gb is None or not cores:
        return TEST_THREADS_FLOOR
    usable = free_gb - reserve_gb
    if usable <= 0:
        return 1
    wanted = min(int(usable // GB_PER_TEST_THREAD), cores // 2, TEST_THREADS_CEILING)
    return max(TEST_THREADS_FLOOR, wanted)


def _with_test_threads(argv: list[str], threads: int) -> list[str]:
    """Rewrite the selector's pinned `--test-threads=N` in a cargo test command to `threads`."""
    if not _cargo(argv) or "test" not in argv or "--" not in argv:
        return list(argv)
    split = argv.index("--")
    return argv[:split] + [f"--test-threads={threads}" if arg.startswith("--test-threads=") else arg
                           for arg in argv[split:]]


# #1932: the cargo test steps of one slot batch are built there with `--no-run`, then their test
# executables run side by side outside the lease, as many at once as free memory allows (one per
# GB_PER_PARALLEL_STEP, at most PARALLEL_STEPS_CEILING). One target, so nothing is built twice.
GB_PER_PARALLEL_STEP = 3.0
PARALLEL_STEPS_CEILING = 4
_NO_RUN_FLAGS = ("--no-run", "--message-format=json-render-diagnostics")
_CARGO_VALUE_FLAGS = {"-p", "--package", "--test", "--bin", "--example", "--bench", "-F", "--features",
                      "--target", "--profile", "--color", "--message-format"}
_CARGO_BOOL_FLAGS = {"--locked", "--offline", "--frozen", "--release", "-r", "--all-features",
                     "--no-default-features", "--lib", "--quiet", "-q", "--verbose", "-v"}
_LIB_KINDS = {"lib", "rlib", "dylib", "proc-macro", "cdylib", "staticlib"}


def _parallel_limit(free_gb: float | None, reserve_gb: float = 0.0) -> int:
    """How many test executables may run at once: 1 (serial) when memory above the reserve is
    short or unknown."""
    if free_gb is None:
        return 1
    return max(1, min(int((free_gb - reserve_gb) // GB_PER_PARALLEL_STEP), PARALLEL_STEPS_CEILING))


def _test_split(argv: list[str]) -> tuple[str, list[tuple[str, str]], list[str]] | None:
    """(package, targets, libtest args) of a plain `cargo test`, or None when it is not one.

    Only the forms this runner can replay outside cargo qualify: one package, explicit
    --test/--bin/--lib targets, known flags, and no cargo-side test filter."""
    if not argv or Path(argv[0]).name.lower() not in ("cargo", "cargo.exe") or "--no-run" in argv:
        return None
    cursor = 1
    if len(argv) > cursor and argv[cursor].startswith("+"):
        cursor += 1
    if len(argv) <= cursor or argv[cursor] != "test":
        return None
    head = argv[cursor + 1:argv.index("--")] if "--" in argv else argv[cursor + 1:]
    tail = argv[argv.index("--") + 1:] if "--" in argv else []
    packages: list[str] = []
    targets: list[tuple[str, str]] = []
    index = 0
    while index < len(head):
        raw = head[index]
        flag, equals, inline = raw.partition("=")
        if flag in _CARGO_VALUE_FLAGS:
            value = inline if equals else (head[index + 1] if index + 1 < len(head) else "")
            index += 1 if equals else 2
            if not value or value.startswith("-"):
                return None
            if flag in ("-p", "--package"):
                packages.append(value)
            elif flag in ("--test", "--bin"):
                targets.append((flag, value))
            elif flag in ("--example", "--bench", "--message-format"):
                return None
            continue
        if raw in _CARGO_BOOL_FLAGS:
            if raw == "--lib":
                targets.append(("--lib", ""))
            index += 1
            continue
        return None
    if len(packages) != 1 or not targets:
        return None
    return packages[0], targets, tail


def _no_run(argv: list[str]) -> list[str]:
    """The build half of a cargo test command: same targets, `--no-run`, JSON artifact lines."""
    head = argv[:argv.index("--")] if "--" in argv else list(argv)
    return head + list(_NO_RUN_FLAGS)


def _package_matches(package_id: str, package: str) -> bool:
    if package_id.startswith(package + " "):
        return True  # cargo before 1.77: "name version (source)"
    source, _, fragment = package_id.rpartition("#")
    if fragment.startswith(package + "@"):
        return True
    # "path+file:///.../name#version" when the directory name is the package name.
    return bool(source) and "@" not in fragment and source.rstrip("/").rpartition("/")[2] == package


def _test_executables(log: Path, package: str, targets: list[tuple[str, str]]) -> list[dict[str, str]] | None:
    """One {executable, cwd} per target from the batch log's compiler-artifact lines, or None."""
    found: dict[tuple[str, str], dict[str, str]] = {}
    try:
        lines = log.read_text(encoding="utf-8", errors="replace").splitlines()
    except OSError:
        return None
    for line in lines:
        if not line.startswith("{") or '"compiler-artifact"' not in line:
            continue
        try:
            value = json.loads(line)
        except json.JSONDecodeError:
            continue
        target = value.get("target") or {}
        executable = value.get("executable")
        if (value.get("reason") != "compiler-artifact" or not executable
                or not (value.get("profile") or {}).get("test")
                or not _package_matches(str(value.get("package_id", "")), package)):
            continue
        kinds = set(target.get("kind") or [])
        for flag, name in targets:
            hit = (flag == "--lib" and bool(kinds & _LIB_KINDS)
                   or flag == "--test" and "test" in kinds and target.get("name") == name
                   or flag == "--bin" and "bin" in kinds and target.get("name") == name)
            if hit:
                found[(flag, name)] = {"executable": executable,
                                       "cwd": str(Path(str(value.get("manifest_path", ""))).parent)}
    if len(found) != len(targets):
        return None
    return [found[target] for target in targets]


def _cargo_config_env(start: Path, environ: dict[str, str]) -> dict[str, str]:
    """#2018: the `[env]` cargo would give a test it runs from `start`, for an executable run
    outside cargo. Every `.cargo/config.toml` (or `.cargo/config`) from `start` upward counts, the
    nearest winning; a value already in `environ` is kept unless the entry says `force`, and a
    `relative` value is resolved against the directory holding that `.cargo`, as cargo does.
    Without it the side-by-side run lost GRAPHHELM_RUNTIME_DIR and every test `serve` published
    into the home (#1449)."""
    import tomllib
    found: dict[str, str] = {}
    for directory in [start.resolve(), *start.resolve().parents]:
        for name in ("config.toml", "config"):
            path = directory / ".cargo" / name
            if not path.is_file():
                continue
            try:
                table = tomllib.loads(path.read_text(encoding="utf-8")).get("env") or {}
            except (OSError, tomllib.TOMLDecodeError):
                break
            for key, entry in table.items():
                if key in found:
                    continue
                value, force, relative = entry, False, False
                if isinstance(entry, dict):
                    value = entry.get("value")
                    force, relative = bool(entry.get("force")), bool(entry.get("relative"))
                if not isinstance(value, str) or (key in environ and not force):
                    continue
                found[key] = str(directory / value) if relative else value
            break
    return found


def _run_parallel(jobs: list[dict[str, Any]], limit: int, env: dict[str, str],
                  reserve_gb: float = 0.0, free_gb: Any = None,
                  report: dict[str, Any] | None = None) -> None:
    """Run every job's executables, at most `limit` processes at once; fill returncode and seconds.
    #1962: a second or later process starts only while free memory stays above `reserve_gb`;
    under it the rest wait for the running ones, so the run degrades to one at a time."""
    free_gb = free_gb or _free_memory_gb
    pending = [(job, exe) for job in jobs for exe in job["executables"]]
    for job in jobs:
        job.update({"returncode": 0, "started": None, "running": 0, "seconds": 0.0})
        job["log"].write_text("", encoding="utf-8")
    running: list[tuple[subprocess.Popen, dict[str, Any], Any]] = []
    while pending or running:
        while pending and len(running) < limit:
            if running and reserve_gb > 0:
                free = free_gb()
                if free is None or free < reserve_gb + GB_PER_PARALLEL_STEP:
                    break
            job, exe = pending.pop(0)
            child_env = dict(env)
            child_env.update({"CARGO_MANIFEST_DIR": exe["cwd"], "CARGO_PKG_NAME": job["package"]})
            child_env.update(job.get("extraEnv", {}))
            if job["started"] is None:
                job["started"] = time.monotonic()
            stream = job["log"].open("a", encoding="utf-8")
            stream.write(f"$ {exe['executable']} {' '.join(job['args'])}\n")
            stream.flush()
            try:
                proc = subprocess.Popen([exe["executable"], *job["args"]], cwd=exe["cwd"], env=child_env,
                                        stdin=subprocess.DEVNULL, stdout=stream,
                                        stderr=subprocess.STDOUT, creationflags=NO_WINDOW)
            except OSError as exc:
                stream.write(f"spawn failed: {exc}\n")
                stream.close()
                job["returncode"] = job["returncode"] or 1
                continue
            job["running"] += 1
            running.append((proc, job, stream))
        if running:
            time.sleep(0.2)
        for item in list(running):
            proc, job, stream = item
            code = proc.poll()
            if code is None:
                continue
            stream.close()
            running.remove(item)
            job["running"] -= 1
            if code != 0 and job["returncode"] == 0:
                job["returncode"] = code
            if job["running"] == 0 and not any(j is job for j, _ in pending):
                job["seconds"] = round(time.monotonic() - job["started"], 3)
                message = (f"[reached-tests]   step {job['index']}: tests {job['seconds']:.1f}s side by side "
                           f"(exit {job['returncode']})")
                if report is None:
                    print(message, file=sys.stderr, flush=True)
                else:
                    _progress(message, report)


def _batch_result(value: Any, count: int, cli_returncode: int) -> tuple[dict[str, Any] | None, str | None]:
    """Strictly validate the CLI batch envelope and return local indices."""
    if not isinstance(value, dict) or value.get("schema") != _BATCH_RESULT_SCHEMA:
        return None, "missing or malformed batch telemetry"
    completed = value.get("completed")
    remaining = value.get("remaining")
    stop = value.get("stopReason")
    if not isinstance(completed, list) or not isinstance(remaining, list) or stop not in _BATCH_STOP_REASONS:
        return None, "missing or malformed batch telemetry"
    parsed: list[dict[str, Any]] = []
    if len(completed) > count:
        return None, "batch completed entries exceed command count"
    for expected, item in enumerate(completed):
        if not isinstance(item, dict) or type(item.get("index")) is not int or item.get("index") != expected:
            return None, "batch completed entries must be an ordered prefix"
        code = item.get("exitCode")
        elapsed = item.get("elapsedSeconds")
        if type(code) is not int or isinstance(code, bool) or not isinstance(elapsed, (int, float)) or isinstance(elapsed, bool) or not math.isfinite(elapsed) or elapsed <= 0:
            return None, "invalid batch completion telemetry"
        parsed.append(item)
    if any(type(index) is not int for index in remaining) or remaining != list(range(len(parsed), count)):
        return None, "batch remaining entries are not the exact complement"
    codes = [item["exitCode"] for item in parsed]
    if any(code != 0 for code in codes[:-1]):
        return None, "only the final completed command may fail"
    if stop == "exhausted" and (len(parsed) != count or remaining or cli_returncode or any(codes)):
        return None, "exhausted batch must complete successfully"
    if stop == "leaseBoundary" and (not parsed or not remaining or cli_returncode or any(codes)):
        return None, "leaseBoundary must leave successful pending commands"
    if stop == "deadline" and (not remaining or cli_returncode or any(codes)):
        return None, "deadline must leave successful pending commands"
    if stop == "childFailure" and (not parsed or codes[-1] == 0 or codes[-1] != cli_returncode):
        return None, "childFailure must end with the CLI's nonzero child code"
    if stop == "spawnFailure" and (not remaining or cli_returncode == 0 or any(codes)):
        return None, "spawnFailure must leave pending commands without completed failures"
    return {"completed": parsed, "remaining": remaining, "stopReason": stop}, None


def _last_json(path: Path) -> Any:
    lines = [line for line in _tail(path).splitlines() if line.strip()]
    if not lines:
        return None
    try:
        return json.loads(lines[-1])
    except json.JSONDecodeError:
        return None


def _slot_refusal(path: Path) -> str | None:
    """The slot's own refusal (cap, floor, wait limit), when its final envelope is one (#1542)."""
    value = _last_json(path)
    if not isinstance(value, dict) or value.get("command") != "workspace.slot" or value.get("ok") is not False:
        return None
    diagnostics = value.get("diagnostics")
    if not isinstance(diagnostics, list):
        return None
    messages = [d["message"] for d in diagnostics if isinstance(d, dict) and isinstance(d.get("message"), str)]
    return "slot refused the batch: " + "; ".join(messages) if messages else None


def _batch_envelope(path: Path, cli_returncode: int | None = None) -> tuple[dict[str, Any] | None, float | None, float | None]:
    value = _last_json(path)
    if not isinstance(value, dict) or value.get("command") != "workspace.slot":
        return None, None, None
    data = value.get("data")
    if not isinstance(data, dict):
        return None, None, None
    waited, held = data.get("waitedSeconds"), data.get("heldSeconds")
    if not all(isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v) and v >= 0 for v in (waited, held)):
        return None, None, None
    if cli_returncode is not None:
        outer_ok = value.get("ok")
        data_exit = data.get("exitCode")
        if type(outer_ok) is not bool or outer_ok is not True:
            return None, None, None
        if type(data_exit) is not int or data_exit != cli_returncode:
            return None, None, None
    return data.get("batch"), float(waited), float(held)


# Environment names whose values can change a test verdict. A changed value, an added or a removed
# name changes the fingerprint and every reused result reruns. GRAPHHELM_SLOT_BATCH is the runner's
# own per-call channel, never an input.
_ENV_PREFIXES = ("CARGO", "RUST", "GRAPHHELM_", "NODE", "NPM_CONFIG", "PYTHON", "VITEST", "PG", "DATABASE_URL")
_ENV_IGNORED = {"GRAPHHELM_SLOT_BATCH"}


def _sha(value: Any) -> str:
    return hashlib.sha256(json.dumps(value, sort_keys=True, separators=(",", ":")).encode("utf-8")).hexdigest()


def _env_fingerprint(env: dict[str, str]) -> str:
    return _sha(sorted(((k.upper() if os.name == "nt" else k), v) for k, v in env.items()
                       if (k.upper() if os.name == "nt" else k).startswith(_ENV_PREFIXES + ("PATH", "PATHEXT")) and k not in _ENV_IGNORED))


class _MissingExecutable(RuntimeError):
    """No existing invocation can be selected for this required command."""


def _console_python(executable: str) -> str:
    """Use the installed console sibling when a Windows runner is pythonw.exe."""
    if os.name != "nt" or Path(executable).name.lower() not in ("pythonw.exe", "pythonw"):
        return executable
    sibling = Path(executable).with_name("python.exe")
    if not sibling.is_file():
        raise _MissingExecutable(f"matching console Python is missing beside {executable}")
    return str(sibling)


def _slot_program(program: str) -> str:
    """#1842: Windows resolves `cargo` to `...\\cargo.EXE` (PATHEXT's spelling). The same file under
    its lower-case name, which every `workspace slot` admits; an older slot compares the name with
    case and refused every reached step (GHCLI037)."""
    path = Path(program)
    return str(path.with_name("cargo.exe")) if path.name.lower() == "cargo.exe" else program


def _foreign(repo: Path) -> bool:
    """Whether the judged checkout is not the one this runner sits in."""
    return (repo / "tools" / "reached-tests").resolve() != BESIDE


def _beside_judge(repo: Path, argv: list[str]) -> list[str]:
    """A planned judge step, pointed at the copy beside this runner when the checkout is another."""
    start = 3 if argv[1:3] == ["-m", "unittest"] else 1
    if not _foreign(repo) or len(argv) <= start:
        return argv
    folder, _, name = argv[start].rpartition("/")
    if folder != "tools/reached-tests" or name not in JUDGES:
        return argv
    target = ["--repo", str(repo)] if JUDGES[name] else []
    return [argv[0], str(BESIDE / name), *target, *argv[start + 1:]]


def _effective_argv(repo: Path, cwd: Path, argv: list[str], graphhelm: Path | None) -> list[str]:
    """Select existing bounded rewrites, without preparing or installing anything."""
    command = list(argv)
    if command[0] == "npx":
        entries = {"vitest": "vitest/vitest.mjs", "tsc": "typescript/bin/tsc"}
        if _studio_app(repo, cwd) is None or len(command) < 2 or command[1] not in entries:
            raise RuntimeError("unsupported local Studio command identity")
        command = ["node", str(cwd / "node_modules" / entries[command[1]]), *command[2:]]
    if command[0] in ("python", "python3"):
        command = _beside_judge(repo, command)
        command[0] = _console_python(sys.executable)
    if graphhelm is not None and Path(command[0]).name.lower() in ("graphhelm", "graphhelm.exe"):
        command[0] = str(graphhelm)
    return command


def _needs_head_cli(argv: list[str]) -> bool:
    return Path(argv[0]).name.lower() in ("graphhelm", "graphhelm.exe") or argv[1:] == [INSTALL_OBSERVER]


def _cli_at_hand(repo: Path, candidate: Path, env: dict[str, str], timeout: float) -> str:
    """`path` when `candidate` is a build of the head, `stale` when it cannot be shown to be one, and
    `path-unchecked` in a checkout that has no such check."""
    check = repo / INSTALL_CHECK
    if not check.is_file():
        return "path-unchecked"
    probe = subprocess.run([_console_python(sys.executable), "-c", _GAP_PROBE, str(check)], cwd=repo,
                           env={**env, "GRAPHHELM_CLI": str(candidate)}, capture_output=True, text=True,
                           stdin=subprocess.DEVNULL, creationflags=NO_WINDOW, timeout=timeout)
    return "stale" if probe.returncode or (probe.stdout or "").strip() else "path"


def _build_head_cli(slot: list[str], repo: Path, log: Path, env: dict[str, str], timeout: float) -> dict[str, Any]:
    """Build the head's CLI in the run's slot and keep a copy beside the step logs, where no later
    cargo step overwrites or locks it. Only a command that ran and failed is red."""
    with log.open("w", encoding="utf-8") as stream:
        try:
            proc = subprocess.run([*slot, "--", *HEAD_CLI_BUILD], cwd=repo, stdout=stream,
                                  stderr=subprocess.STDOUT, text=True, env=env, stdin=subprocess.DEVNULL,
                                  creationflags=NO_WINDOW, timeout=timeout)
        except subprocess.TimeoutExpired:
            return {"status": "budgetExceeded",
                    "error": f"the graphhelm-cli build from the head exceeded the remaining runner budget; see {log}"}
    envelope = _last_json(log)
    ran = isinstance(envelope, dict) and envelope.get("command") == "workspace.slot" and envelope.get("ok") is True
    if proc.returncode:
        if ran:
            return {"status": "failed", "returncode": proc.returncode,
                    "error": f"graphhelm-cli build from the head failed (exit {proc.returncode}); see {log}"}
        return {"status": "incomplete", "error": "graphhelm-cli was not built from the head: "
                + (_slot_refusal(log) or f"the slot did not answer (exit {proc.returncode}); see {log}")}
    name = "graphhelm.exe" if os.name == "nt" else "graphhelm"
    target = ((envelope or {}).get("data") or {}).get("targetDir") if ran else None
    if not target or not (Path(target) / "debug" / name).is_file():
        return {"status": "incomplete", "error": f"the graphhelm-cli build left no program to use; see {log}"}
    copy = log.parent / "head-cli" / name
    copy.parent.mkdir(exist_ok=True)
    shutil.copy2(Path(target) / "debug" / name, copy)
    return {"path": str(copy), "source": "head-build"}


def _needs_studio_preparation(repo: Path, cwd: Path) -> bool:
    return _studio_app(repo, cwd) is not None and _is_lane_worktree(repo) and not (cwd / "node_modules").exists()


class _DiscoveryCleanupError(RuntimeError):
    """#2393: the runner's own identity-discovery helper outlived its cleanup deadline.

    A tool hiccup, not a test outcome: the run stays unreusable, but a plan whose steps all
    finished with a result keeps their verdict and names this as a tool warning.
    """


def _discovery_output(argv: list[str], cwd: Path, env: dict[str, str], timeout: float) -> str:
    """Bound only identity discovery, including output held by descendants."""
    import threading
    cleanup_timeout = 1.0
    deadline = time.monotonic() + timeout
    output = bytearray()
    overflow = threading.Event()
    proc = subprocess.Popen(argv, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT, creationflags=NO_WINDOW)

    def read():
        try:
            while True:
                chunk = proc.stdout.read(4096)
                if not chunk:
                    break
                if len(output) + len(chunk) > 65536:
                    overflow.set()
                    proc.kill()
                    break
                output.extend(chunk)
        except OSError:
            overflow.set()
        finally:
            proc.stdout.close()

    reader = threading.Thread(target=read, daemon=True)
    reader.start()

    def reap_child(cleanup_deadline: float) -> bool:
        try:
            proc.kill()
        except ProcessLookupError:
            return proc.poll() is not None
        try:
            proc.wait(timeout=max(0.0, cleanup_deadline - time.monotonic()))
        except subprocess.TimeoutExpired:
            return False
        return True

    def join_reader_and_close(cleanup_deadline: float) -> bool:
        reader.join(timeout=max(0.0, cleanup_deadline - time.monotonic()))
        if reader.is_alive():
            return False
        return proc.stdout.closed

    try:
        code = proc.wait(timeout=max(0.001, timeout - 0.1))
    except subprocess.TimeoutExpired:
        cleanup_deadline = time.monotonic() + cleanup_timeout
        reaped = reap_child(cleanup_deadline)
        closed = join_reader_and_close(cleanup_deadline)
        if not reaped:
            raise _DiscoveryCleanupError("executable identity discovery child could not be reaped before its cleanup deadline") from None
        if not closed:
            raise _DiscoveryCleanupError("executable identity discovery output remained open after cleanup") from None
        raise RuntimeError("executable identity discovery exceeded its deadline") from None
    reader.join(timeout=max(0, deadline - time.monotonic()))
    if reader.is_alive() or overflow.is_set():
        cleanup_deadline = time.monotonic() + cleanup_timeout
        if not join_reader_and_close(cleanup_deadline):
            raise _DiscoveryCleanupError("executable identity discovery output remained open after cleanup") from None
        raise RuntimeError("executable identity discovery output is unavailable or exceeds its bound")
    if code:
        raise RuntimeError("executable identity discovery refused the selected tool")
    return output.decode("utf-8", errors="replace").strip()


_PYTHON_IMAGE_DISCOVERY = """import ctypes, json
from ctypes import wintypes
kernel = ctypes.WinDLL("kernel32", use_last_error=True)
image = kernel.GetModuleFileNameW
image.argtypes = [wintypes.HMODULE, wintypes.LPWSTR, wintypes.DWORD]
image.restype = wintypes.DWORD
buffer = ctypes.create_unicode_buffer(32768)
current_process_module = None
length = image(current_process_module, buffer, len(buffer))
if not length or length >= len(buffer):
    raise OSError(ctypes.get_last_error(), "loaded image path unavailable or truncated")
print(json.dumps({"loadedImage": buffer.value}, ensure_ascii=True))
"""


class _ExecutableCapture:
    """Capture-local executable resolution, discovery and streamed-byte caches."""

    def __init__(self, env: dict[str, str]):
        self.env = env
        self.deadline = time.monotonic() + 60
        self.candidates = 0
        self.bytes = 0
        self.digests: dict[str, dict[str, Any]] = {}
        self.discovered: dict[tuple, str] = {}
        self.configs: dict[str, str] = {}
        self.config_bytes = 0
        self.programs: dict[tuple[str, str], str] = {}

    def _remaining(self) -> float:
        remaining = self.deadline - time.monotonic()
        if remaining <= 0:
            raise RuntimeError("executable identity capture exceeded its deadline")
        return min(5.0, remaining)

    def _program(self, name: str, cwd: Path, *, allow_batch: bool = False) -> str:
        self._remaining()
        cache_key = (name, str(cwd), allow_batch)
        if cache_key in self.programs:
            return self.programs[cache_key]
        env = {key.upper(): value for key, value in self.env.items()} if os.name == "nt" else self.env
        if os.name == "nt" and len(env) != len(self.env):
            raise RuntimeError("case-aliased Windows environment is not attested")
        explicit = os.path.isabs(name) or os.path.dirname(name)
        directories = [""] if explicit else env.get("PATH", os.defpath).split(os.pathsep)
        extensions = [""]
        if os.name == "nt" and not Path(name).suffix:
            extensions = env.get("PATHEXT", ".COM;.EXE;.BAT;.CMD").split(";")
        for directory in directories:
            base = name if explicit else os.path.join(directory, name)
            # Prefixing retains symlink-sensitive '..'; abspath/resolve would change invocation.
            invocation = base if os.path.isabs(base) else os.path.join(str(cwd), base)
            for extension in extensions:
                self.candidates += 1
                if self.candidates > 4096:
                    raise RuntimeError("executable identity PATH search exceeded its bound")
                candidate = invocation + extension
                if os.path.isfile(candidate) and os.access(candidate, os.X_OK):
                    if os.name == "nt" and not allow_batch and Path(candidate).suffix.lower() in (".cmd", ".bat"):
                        raise RuntimeError("existing Windows batch invocation runs without reusable identity")
                    self.programs[cache_key] = candidate
                    return candidate
        raise _MissingExecutable("required reached executable is missing or not executable")

    def _npm(self, cwd: Path) -> str:
        """npm for the Studio preparation identity.

        On Windows `npm` resolves to the `npm.cmd` batch wrapper, which has no reusable identity (#1789).
        A standard install's wrapper only runs node on the npm CLI script beside it, so that script is
        the identity. A wrapper without that script keeps the batch refusal: no identity is invented.
        """
        if os.name != "nt":
            return self._program("npm", cwd)
        wrapper = self._program("npm", cwd, allow_batch=True)
        cli = os.path.join(os.path.dirname(wrapper), "node_modules", "npm", "bin", "npm-cli.js")
        if Path(wrapper).suffix.lower() in (".cmd", ".bat") and os.path.isfile(cli):
            return cli
        return self._program("npm", cwd)

    def _identity(self, invocation: str, cwd: Path, *, python_selected: bool = False) -> dict[str, Any]:
        import stat
        self._remaining()
        # AppExecLink may raise WinError1920 on strict resolve; inspect its lexical tag first.
        # Only an explicitly selected Python role permits the fixed isolated child discovery.
        if (sys.platform == "win32" and python_selected
                and getattr(os.lstat(invocation), "st_reparse_tag", None) == 0x8000001B):
            reply = json.loads(self._discover([invocation, "-I", "-S", "-X", "utf8", "-c", _PYTHON_IMAGE_DISCOVERY], cwd))
            image = reply.get("loadedImage") if isinstance(reply, dict) else None
            if (not isinstance(image, str) or not image or not os.path.isabs(image)
                    or set(reply) != {"loadedImage"} or os.path.normcase(image) == os.path.normcase(invocation)):
                raise RuntimeError("selected Python alias did not identify a distinct absolute executable image")
            if getattr(os.lstat(image), "st_reparse_tag", 0):
                raise RuntimeError("selected Python alias image is another unsupported reparse point")
            target = str(Path(image).resolve(strict=True))
            if os.path.normcase(target) == os.path.normcase(invocation):
                raise RuntimeError("selected Python alias image resolves to its unreadable invocation")
        else:
            try:
                target = str(Path(invocation).resolve(strict=True))
            except RuntimeError:
                raise RuntimeError("executable identity has an unsupported link chain") from None
        if target not in self.digests:
            if len(self.digests) >= 128:
                raise RuntimeError("executable identity count exceeds its bound")
            before = os.stat(target)
            if not stat.S_ISREG(before.st_mode) or before.st_size > 256 * 1024 * 1024:
                raise RuntimeError("executable identity requires a bounded regular file")
            digest = hashlib.sha256()
            with open(target, "rb") as stream:
                opened = os.fstat(stream.fileno())
                if not stat.S_ISREG(opened.st_mode) or (opened.st_dev, opened.st_ino) != (before.st_dev, before.st_ino):
                    raise RuntimeError("executable identity changed while opening")
                opened_metadata = (opened.st_size, opened.st_mtime_ns, opened.st_ctime_ns)
                while True:
                    self._remaining()
                    chunk = stream.read(1 << 20)
                    if not chunk:
                        break
                    self.bytes += len(chunk)
                    if self.bytes > 1024 * 1024 * 1024 or stream.tell() > 256 * 1024 * 1024:
                        raise RuntimeError("executable identity bytes exceed the capture bound")
                    digest.update(chunk)
                after = os.fstat(stream.fileno())
            if opened_metadata != (after.st_size, after.st_mtime_ns, after.st_ctime_ns):
                raise RuntimeError("executable identity changed while reading")
            current = os.stat(target)
            if ((before.st_dev, before.st_ino, before.st_size, before.st_mtime_ns, before.st_ctime_ns)
                    != (current.st_dev, current.st_ino, current.st_size, current.st_mtime_ns, current.st_ctime_ns)):
                raise RuntimeError("executable identity changed while reading")
            self.digests[target] = {"digestTarget": target, "sha256": digest.hexdigest()}
        return {"invocationPath": invocation, **self.digests[target]}

    def _discover(self, argv: list[str], cwd: Path, env: dict[str, str] | None = None) -> str:
        effective_env = self.env if env is None else env
        key = (str(cwd), tuple(argv), _env_fingerprint(effective_env))
        if key not in self.discovered:
            self.discovered[key] = _discovery_output(argv, cwd, effective_env, self._remaining())
        return self.discovered[key]

    def _rust(self, command: list[str], cwd: Path) -> dict[str, Any]:
        try:
            import tomllib
        except ImportError:
            raise RuntimeError("Cargo configuration attestation needs an available standard-library TOML reader") from None
        override_names = ("RUSTC", "RUSTC_WRAPPER", "RUSTC_WORKSPACE_WRAPPER", "CARGO_BUILD_RUSTC",
                          "CARGO_BUILD_RUSTC_WRAPPER", "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER")
        if any(self.env.get(name) for name in override_names):
            raise RuntimeError("compiler override execution runs without reusable identity")
        paths = {Path(self.env.get("CARGO_HOME", str(Path.home() / ".cargo")))}
        paths.update(parent / ".cargo" for parent in (cwd, *cwd.parents))
        for directory in sorted(paths):
            for filename in ("config", "config.toml"):
                path = directory / filename
                if not path.exists() or str(path) in self.configs:
                    continue
                if not path.is_file():
                    raise RuntimeError("compiler configuration is not a regular readable file")
                if len(self.configs) >= 64 or path.stat().st_size > 65536:
                    raise RuntimeError("compiler configuration exceeds identity bounds")
                with path.open("rb") as stream:
                    data = stream.read(65537)
                if len(data) > 65536:
                    raise RuntimeError("compiler configuration exceeds identity bounds")
                self.config_bytes += len(data)
                if self.config_bytes > 1024 * 1024:
                    raise RuntimeError("compiler configuration capture exceeds its bound")
                self.configs[str(path)] = hashlib.sha256(data).hexdigest()
                config = tomllib.loads(data.decode("utf-8"))
                build = config.get("build", {})
                if not isinstance(build, dict):
                    raise RuntimeError("compiler configuration selection is ambiguous")
                if any(build.get(key) for key in ("rustc", "rustc-wrapper", "rustc-workspace-wrapper")):
                    raise RuntimeError("compiler configuration override runs without reusable identity")
        selection = command[1][1:] if len(command) > 1 and command[1].startswith("+") else None
        kind = command[2 if selection else 1] if len(command) > (2 if selection else 1) else ""
        names = ["cargo", "rustc"] + (["rustfmt"] if kind == "fmt" else ["cargo-clippy", "clippy-driver"] if kind == "clippy" else [])
        try:
            rustup = self._program("rustup", cwd)
        except _MissingExecutable:
            raise RuntimeError("native Rust toolchain execution has no supported identity discovery") from None
        result = {"rustup": self._identity(rustup, cwd)}
        discovery_env = {**self.env, "RUSTUP_AUTO_INSTALL": "0"}
        for name in names:
            proxy = self._program(command[0] if name == "cargo" else name, cwd)
            argv = [rustup, "which", *(["--toolchain", selection] if selection else []), name]
            selected = self._discover(argv, cwd, discovery_env)
            result[name] = {"proxy": self._identity(proxy, cwd), "selected": self._identity(selected, cwd)}
        rustc = self._program("rustc", cwd)
        result["version"] = self._discover([rustc, *(["+" + selection] if selection else []), "-Vv"], cwd)
        return result


def _tool_fingerprint(steps: list[dict[str, Any]], graphhelm: Path | None,
                      repo: Path | None = None, env: dict[str, str] | None = None) -> dict[str, Any]:
    """Unattested existing execution stays runnable, but never supplies reusable proof."""
    repo = repo or Path.cwd()
    capture = _ExecutableCapture(dict(os.environ) if env is None else env)
    tools: dict[str, Any] = {"python": sys.version, "platform": sys.platform, "identityComplete": True,
                             "stepPrograms": [], "executables": [], "preparationSteps": []}
    try:
        if _foreign(repo):
            # The judged tree does not hold these files, so a resumed pass must be keyed on them.
            tools["judges"] = {name: hashlib.sha256((BESIDE / name).read_bytes()).hexdigest()
                               for name in sorted(JUDGES) if (BESIDE / name).is_file()}
        tools["runnerPython"] = capture._identity(capture._program(sys.executable, repo), repo, python_selected=True)
        tools["graphhelmExecutable"] = capture._identity(capture._program(str(graphhelm), repo), repo) if graphhelm else None
        tools["graphhelm"] = tools["graphhelmExecutable"]["sha256"] if graphhelm else None
        for index, step in enumerate(steps):
            if step.get("identitySkipped"):
                tools["stepPrograms"] += [None]
                continue
            cwd = repo / step["cwd"]
            command = _effective_argv(repo, cwd, step["argv"], graphhelm)
            invocation = capture._program(command[0], cwd)
            tools["stepPrograms"].append(invocation)
            # The original selected command declares the role. A configured GraphHelm/Rust/npm
            # path named python.exe is not thereby authorized to run Python discovery.
            python_selected = (Path(step["argv"][0]).name.lower() in ("python", "python3", "python.exe", "python3.exe")
                               or os.path.normcase(step["argv"][0]) == os.path.normcase(sys.executable))
            tools["executables"].append(capture._identity(invocation, cwd, python_selected=python_selected))
            name = Path(command[0]).name.lower()
            if name in ("cargo", "cargo.exe"):
                rust = capture._rust(command, cwd)
                tools.setdefault("rust", {})[str(index)] = rust
                selection = command[1] if len(command) > 1 and command[1].startswith("+") else ""
                tools["rustc" + selection] = "0:" + rust["version"]
            elif name in ("node", "node.exe") and "node" not in tools:
                tools["node"] = "0:" + capture._discover([invocation, "--version"], cwd)
            if step["argv"][0] == "npx" and _needs_studio_preparation(repo, cwd):
                tools["preparationSteps"].append(index)
                npm = capture._npm(cwd)
                tools["executables"].append(capture._identity(npm, cwd))
                tools["executables"].append(capture._identity(capture._program("node", cwd), cwd))
        tools["compilerConfigs"] = capture.configs
    except _MissingExecutable:
        raise
    except (OSError, RuntimeError, ValueError) as exc:
        tools.update(identityComplete=False, identityReason=str(exc) if isinstance(exc, RuntimeError) else
                     "executable identity cannot be read or decoded", stepPrograms=[])
        if isinstance(exc, _DiscoveryCleanupError):
            tools["identityCleanupOnly"] = True
    return tools

def _fingerprint(repo: Path, steps: list[dict[str, Any]], graphhelm: Path | None, env: dict[str, str]) -> dict[str, Any]:
    """What a proof was taken against: committed code, tool versions and the environment."""
    tools = _tool_fingerprint(steps, graphhelm, repo, env)
    return {"tree": _git(repo, "rev-parse", "HEAD^{tree}"), "tools": tools,
            "toolsSha256": _sha(tools), "envSha256": _env_fingerprint(env)}


def _proof_key(fingerprint: dict[str, Any], step: dict[str, Any]) -> str:
    return _sha({"tree": fingerprint["tree"], "tools": fingerprint["toolsSha256"], "env": fingerprint["envSha256"],
                 "argv": step["argv"], "cwd": step["cwd"], "slot": step["slot"]})


def _reusable_results(output: Path) -> tuple[dict[str, dict[str, Any]], str | None]:
    """Passed results the previous run vouched for, keyed by proof key.

    Only entries the previous run marked `reusable` qualify: that mark is written after the run
    proved HEAD unchanged and the worktree clean. Anything unreadable reuses nothing.
    """
    if not output.is_file():
        return {}, None
    try:
        prior = json.loads(output.read_text(encoding="utf-8"))
    except (OSError, ValueError) as exc:
        return {}, f"previous report unreadable, rerunning everything: {exc}"
    if not isinstance(prior, dict) or prior.get("schema") != "graphhelm-reached-run/1":
        return {}, "previous report has another schema, rerunning everything"
    found: dict[str, dict[str, Any]] = {}
    for entry in prior.get("completed") or []:
        if (isinstance(entry, dict) and entry.get("reusable") is True and entry.get("returncode") == 0
                and isinstance(entry.get("proofKey"), str) and not entry.get("error") and not entry.get("zeroTests")):
            if _vitest_step(entry) and (not isinstance(entry.get("vitest"), dict)
                                        or entry["vitest"].get("passed", 0) + entry["vitest"].get("failed", 0) <= 0
                                        or entry["vitest"].get("failed") != 0 or entry["vitest"].get("errors") != 0):
                continue
            found[entry["proofKey"]] = entry
    return found, None


def _preflight(repo: Path, output: Path, steps: list[dict[str, Any]],
               min_free_gb: float | None, root: str | None = None) -> tuple[list[str], list[str]]:
    """Problems that would stop the proof midway, found before any step runs, and warnings.

    #1459: the build floor (10 GB with Cargo steps) is checked where the builds write, the slot
    root and CARGO_TARGET_DIR; the checkout and the report only need the small floor."""
    problems: list[str] = []
    warnings: list[str] = []
    cargo = any(Path(step["argv"][0]).name.lower() in ("cargo", "cargo.exe") for step in steps)
    small = min_free_gb if min_free_gb is not None else 1.0
    build = min_free_gb if min_free_gb is not None else (10.0 if cargo else 1.0)
    places = {"repository": (repo, small), "report": (output.parent, small)}
    target = os.environ.get("CARGO_TARGET_DIR")
    if cargo and root:
        places["slot root"] = (Path(root), build)
    if cargo and target:
        places["CARGO_TARGET_DIR"] = (Path(target), build)
    for label, (place, floor) in places.items():
        probe = place
        while not probe.exists() and probe.parent != probe:
            probe = probe.parent
        try:
            free = shutil.disk_usage(probe).free / 1e9
        except OSError as exc:
            problems.append(f"disk: cannot read free space for {label} ({place}): {exc}")
            continue
        if free < floor:
            problems.append(f"disk: {label} ({place}) has {free:.1f} GB free, needs {floor:.1f} GB")
    if target and not Path(target).is_absolute():
        problems.append(f"env: CARGO_TARGET_DIR={target} is relative; each step's cwd would get its own target")
    for name, found in (("GRAPHHELM_CLI", warnings), ("GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT", problems)):
        value = os.environ.get(name)
        if value and not Path(value).exists():
            found.append(f"env: {name}={value} does not exist")
    for key in ("user.name", "user.email"):
        if subprocess.run(["git", "config", key], cwd=repo, capture_output=True, text=True,
                          stdin=subprocess.DEVNULL, creationflags=NO_WINDOW, timeout=30).returncode != 0:
            warnings.append(f"identity: git {key} is not set; steps that commit will fail")
    return problems, warnings


def _summary(report: dict[str, Any], output: Path) -> str:
    """The short agent-facing answer: what passed, what failed, what is missing, where to look."""
    completed = report.get("completed", [])
    passed = [e for e in completed if e.get("returncode") == 0 and not e.get("error") and not e.get("zeroTests")]
    reused = [e for e in passed if e.get("reused")]
    unobserved = [e for e in completed if e not in passed and e.get("returncode") == 0 and e.get("error")
                  and not (isinstance(e.get("vitest"), dict) and (e["vitest"]["failed"] or e["vitest"]["errors"]))]
    failed = [e for e in completed if e not in passed and e not in unobserved]
    lines = [f"reached-tests: {report.get('status')} | passed {len(passed)} (reused {len(reused)})"
             f" | failed {len(failed)} | unobserved {len(unobserved)} | pending {len(report.get('pending', []))}"
             f" | {report.get('elapsedSeconds')}s"]
    if report.get("status") == "planned":
        lines[0] += f" | planned {len(report.get('plan', {}).get('steps', []))}"
    for problem in report.get("preflight", {}).get("problems", []):
        lines.append(f"  BLOCKED {problem}")
    for entry in failed:
        lines.append(f"  FAILED step {entry['index']}: {' '.join(entry['argv'])} (exit {entry.get('returncode')}) -> {entry.get('log')}")
    for entry in unobserved:
        lines.append(f"  UNOBSERVED step {entry['index']}: {entry.get('error')} -> {entry.get('log')}")
    for item in report.get("skipped", []):
        steps = report.get("plan", {}).get("steps", [])
        argv = ' '.join(steps[item["index"]]["argv"]) if item["index"] < len(steps) else "?"
        lines.append(f"  UNOBSERVED step {item['index']}: {item['reason']}: {argv}")
    for index in report.get("pending", []):
        steps = report.get("plan", {}).get("steps", [])
        argv = ' '.join(steps[index]["argv"]) if index < len(steps) else "?"
        lines.append(f"  PENDING step {index}: {argv}")
    for value in sorted({e["cli"]["passedOver"] for e in completed if "passedOver" in e.get("cli", {})}):
        lines.append(f"  GRAPHHELM_CLI passed over, not a build of the head: {value}")
    if report.get("error"):
        lines.append(f"  error: {report['error']}")
    lines.append(f"  report: {output}")
    return "\n".join(lines)


def _progress(message: str, report: dict[str, Any]) -> None:
    """Keep batch evidence and record a failed advisory stderr write in the receipt."""
    try:
        print(message, file=sys.stderr, flush=True)
    except OSError as exc:
        report.setdefault("progressErrors", []).append(
            {"operation": "stderr.write", "error": str(exc)}
        )


def run(args: argparse.Namespace) -> int:
    # #1188: the slot's build parallelism. Six when the caller does not choose; one root may go to
    # 16, and the jobs of every root building at the same time add up to at most 24 (LANES.md §3).
    jobs = str(getattr(args, "jobs", 6))
    # #1470: an older caller without `stage` queues as implement work, as before.
    stage = getattr(args, "stage", "implement")
    # The default sends no flag, so a CLI older than #1470 (which refuses `--stage`) still runs
    # every implement plan unchanged.
    stage_args = [] if stage == "implement" else ["--stage", stage]
    started = time.monotonic()
    deadline_unix_ms = time.time() * 1000.0 + args.budget_seconds * 1000.0
    repo = Path(args.repo).resolve()
    output = Path(args.output).resolve()
    if not math.isfinite(args.budget_seconds) or args.budget_seconds <= 0:
        raise ValueError("--budget-seconds must be finite and positive")
    try:
        output.relative_to(repo)
    except ValueError:
        pass
    else:
        raise ValueError("--output must be outside the repository")
    if output.exists() and output.is_symlink():
        raise ValueError("--output may not be a symlink")
    output.parent.mkdir(parents=True, exist_ok=True)
    logs = output.parent / (output.stem + "-steps")
    logs.mkdir(parents=True, exist_ok=True)
    report: dict[str, Any] = {"schema": "graphhelm-reached-run/1", "status": "incomplete", "completed": [], "pending": []}
    try:
        before = _git(repo, "rev-parse", "HEAD")
        requested = _git(repo, "rev-parse", args.head)
        if requested != before:
            raise RuntimeError(f"requested --head {args.head} resolves to {requested}, actual HEAD is {before}")
        status = _git(repo, "status", "--porcelain=v1")
        report["headBefore"] = before
        report["baseSha"] = _git(repo, "rev-parse", args.base)
        report["untracked"] = [line for line in status.splitlines() if line.startswith("??")]
        if status:
            raise RuntimeError("worktree is not clean; tracked or untracked source could affect the proof")
        configured_graphhelm = getattr(args, "graphhelm", None) or _machine_env().get("GRAPHHELM_CLI")
        selected_graphhelm = _resolve_graphhelm(args) if configured_graphhelm else None
        if args.plan:
            plan = _selector(repo, args.base, args.head, logs / "selector.log", selected_graphhelm)
            report.update({"plan": plan, "status": "planned"})
            if selected_graphhelm is not None:
                report["graphhelmPath"] = str(selected_graphhelm)
        else:
            plan = _selector(repo, args.base, args.head, logs / "selector.log", selected_graphhelm)
            reason = _whole_reason(plan, args.allow_whole_package)
            report["wholePackageReason"] = args.allow_whole_package
            unsupported = plan.get("unsupported", [])
            if not isinstance(unsupported, list):
                raise RuntimeError("selector unsupported field must be a list")
            report["unsupported"] = unsupported
            if plan.get("unmapped"):
                raise RuntimeError("selector returned unmapped paths")
            if reason:
                raise RuntimeError(reason)
            steps, error = _steps(plan)
            if error:
                raise RuntimeError(error)
            report["plan"] = {"steps": steps, "unsupported": unsupported}
            report["pending"] = list(range(len(steps)))
            needs_graphhelm = any(
                step["slot"] or Path(step["argv"][0]).name.lower() in ("graphhelm", "graphhelm.exe")
                for step in steps
            )
            if needs_graphhelm and selected_graphhelm is None:
                selected_graphhelm = _resolve_graphhelm(args)
            if selected_graphhelm is not None:
                report["graphhelmPath"] = str(selected_graphhelm)
            if unsupported:
                reasons = "; ".join(
                    str(item.get("reason", item)) if isinstance(item, dict) else str(item)
                    for item in unsupported
                )
                raise RuntimeError(f"selector returned unsupported targets; no steps executed: {reasons}")
            browser_steps = [i for i, step in enumerate(steps) if step["observer"] == "browser"]
            if browser_steps and not _browser_toolchain_ready() and getattr(args, "include_browser", False):
                raise RuntimeError("--include-browser requires GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT with local @playwright/test")
            # #2033: a browser step the change reaches runs by default when Playwright is present; when it is
            # absent the step is reported unobserved (OBSERVER_MISSING), never passed.
            skip_browser = browser_steps if browser_steps and not _browser_toolchain_ready() else []
            report["skipped"] = [{"index": index, "reason": "OBSERVER_MISSING: GRAPHHELM_JOURNEY_TOOLCHAIN_PROJECT"}
                                 for index in skip_browser]
            for index in skip_browser:
                report["pending"].remove(index)
            child_env = _machine_env()
            child_env.update({"CARGO_BUILD_JOBS": jobs, "RUST_TEST_THREADS": "2"})
            if getattr(args, "graphhelm", None):
                # #2276: the CLI the author named reaches every step, as it reaches the selector.
                # Only --graphhelm: a PATH lookup is never exported, so fail-closed observers stay so,
                # and GRAPHHELM_CLI is already in the environment the steps inherit.
                child_env["GRAPHHELM_CLI"] = str(selected_graphhelm)
                child_env["PATH"] = str(selected_graphhelm.parent) + os.pathsep + child_env.get("PATH", "")
                report["stepGraphhelm"] = str(selected_graphhelm)
            identity_steps = [{**step, "identitySkipped": index in skip_browser} for index, step in enumerate(steps)]
            report["fingerprint"] = _fingerprint(repo, identity_steps, selected_graphhelm, child_env)
            # #1892: the thread count is chosen after the fingerprint, so a pass proven at one thread
            # count stays reusable at another; the report names the count that actually ran.
            reserve = _reserve_gb(getattr(args, "memory_reserve_gib", None))
            threads = getattr(args, "test_threads", None) or _test_threads(_free_memory_gb(), os.cpu_count(), reserve)
            child_env["RUST_TEST_THREADS"] = str(threads)
            report["testThreads"] = threads
            _progress(f"[reached-tests] test threads: {threads}", report)
            identities = report["fingerprint"].get("tools", {})
            identity_complete = identities.get("identityComplete", True)
            keys = [_proof_key(report["fingerprint"], step) if identity_complete else None for step in steps]
            problems, warnings = _preflight(repo, output, steps, getattr(args, "min_free_gb", None),
                                             getattr(args, "root", None))
            report["preflight"] = {"problems": problems, "warnings": warnings}
            reused_seconds = 0.0
            reuse: dict[str, dict[str, Any]] = {}
            if identity_complete and getattr(args, "resume", True):
                reuse, note = _reusable_results(output)
                if note:
                    report["resumeNote"] = note
            for index in list(report["pending"]):
                prior = reuse.get(keys[index])
                if prior is None:
                    continue
                # Same tree, argv, cwd, tool versions and environment as a vouched pass: reuse it.
                report["pending"].remove(index)
                report["completed"].append({"index": index, "argv": steps[index]["argv"], "cwd": steps[index]["cwd"],
                                            "slot": steps[index]["slot"], "returncode": 0, "reused": True,
                                            "proofKey": keys[index], "log": prior.get("log"),
                                            "stepSeconds": prior.get("stepSeconds"), "vitest": prior.get("vitest"),
                                            **({"cli": prior["cli"]} if "cli" in prior else {})})
                reused_seconds += float(prior.get("stepSeconds") or 0.0)
            report["measure"] = {"plannedSteps": len(steps), "reusedSteps": len(steps) - len(report["pending"]),
                                 "reusedSecondsSaved": round(reused_seconds, 3)}
            queue: float | None = 0.0
            held: float | None = 0.0
            # Batch is the safe default for the official runner. Keep the fallback for
            # tests and embedders that construct an Args object directly.
            batch_mode = bool(getattr(args, "batch_slot", True))
            order = _execution_order(steps, batch_mode)
            work = [entry for entry in order if entry["index"] in report["pending"]]
            if problems and not getattr(args, "skip_preflight", False):
                report["status"] = "blocked"
                work = []
            keep_going, red = bool(getattr(args, "keep_going", False)), False
            built: list[dict[str, Any]] = []  # #1932: built test executables waiting to run side by side
            head_cli: dict[str, Any] | None = None  # decided once, at the first step that needs it
            while work:
                remaining_budget = args.budget_seconds - (time.monotonic() - started)
                if remaining_budget <= 0:
                    report["status"] = "budgetExceeded"
                    break
                entry = work.pop(0)
                cli: dict[str, Any] | None = None
                if _needs_head_cli(entry["argv"]):
                    if head_cli is None:
                        # Only --graphhelm is the caller's choice; with no CLI at all the step says so
                        # itself. GRAPHHELM_CLI is used only when it is shown to be a build of the head.
                        variable = None if getattr(args, "graphhelm", None) else os.environ.get("GRAPHHELM_CLI")
                        at_hand = (_absolute(variable) if variable
                                   else selected_graphhelm or shutil.which("graphhelm"))
                        if getattr(args, "graphhelm", None):
                            head_cli = {"path": str(selected_graphhelm), "source": "named"}
                        elif at_hand:
                            source = _cli_at_hand(repo, Path(at_hand), child_env, remaining_budget)
                            if variable and source == "path":
                                source = "GRAPHHELM_CLI"
                            head_cli = {"path": str(at_hand), "source": source}
                            if source == "stale" or (variable and source != "GRAPHHELM_CLI"):
                                if variable:
                                    _progress(f"[reached-tests] GRAPHHELM_CLI passed over, not shown to be a build "
                                              f"of the head: {variable}", report)
                                selected_graphhelm = selected_graphhelm or _resolve_graphhelm(args)
                                log = logs / "head-cli-build.log"
                                _progress("[reached-tests] building graphhelm-cli from the head", report)
                                slot = [str(selected_graphhelm), "--json", "workspace", "slot", "--root", args.root,
                                        "--lane", args.lane, "--jobs", jobs, *stage_args, "--label",
                                        "reached-head-cli", "--max-wait", repr(remaining_budget / 60.0),
                                        *pr_target_args(args, before)]
                                head_cli = _build_head_cli(slot, repo, log, child_env,
                                                           max(0.001, args.budget_seconds - (time.monotonic() - started)))
                                q, h = _slot_telemetry(log, slot)
                                if q is None or h is None:
                                    queue = held = None
                                elif queue is not None and held is not None:
                                    queue += q
                                    held += h
                                if variable:
                                    head_cli["passedOver"] = str(at_hand)
                                if "status" in head_cli:
                                    report["error"] = head_cli["error"]
                                    if head_cli["status"] == "failed":
                                        report["completed"].append(
                                            {"index": entry["index"], "argv": HEAD_CLI_BUILD, "cwd": ".",
                                             "slot": True, "returncode": head_cli["returncode"],
                                             "proofKey": keys[entry["index"]], "log": str(log), "tail": _tail(log)})
                            remaining_budget = max(0.001, args.budget_seconds - (time.monotonic() - started))
                    cli = head_cli
                    if cli and "status" in cli:  # no head CLI: this step stays pending
                        if cli["status"] == "failed" and keep_going:
                            red = True
                            continue
                        report["status"] = cli["status"]
                        break
                group = [entry]
                if batch_mode and _batchable(entry):
                    while work and len(group) < 4 and _batchable(work[0]) and work[0]["cwd"] == entry["cwd"]:
                        group.append(work.pop(0))
                indices = [item["index"] for item in group]
                cwd = repo / entry["cwd"]
                logfile = logs / (f"batch-{indices[0]}.log" if len(group) > 1 else f"step-{indices[0]}.log")
                _progress(f"[reached-tests] steps {indices}: {' | '.join(' '.join(item['argv']) for item in group)}", report)
                commands = []
                for item in group:
                    if item["argv"][0] == "npx" and _needs_studio_preparation(repo, cwd) and item["index"] not in identities.get("preparationSteps", []):
                        identity_complete = False
                        identities["identityComplete"] = False
                        identities["identityReason"] = "Studio preparation appeared after identity capture; execution is not reusable"
                        identities.pop("identityCleanupOnly", None)
                        report["fingerprint"]["toolsSha256"] = _sha(identities)
                        reused = [result for result in report["completed"] if result.get("reused")]
                        report["pending"].extend(result["index"] for result in reused)
                        report["completed"] = [result for result in report["completed"] if not result.get("reused")]
                        keys = [None for _ in steps]
                    command = _resolve_argv(repo, cwd, list(item["argv"]))
                    if _vitest_step(item):
                        artifact = logs / f"vitest-{item['index']}.json"
                        artifact.unlink(missing_ok=True)
                        command.extend(["--reporter=default", "--reporter=json", f"--outputFile.json={artifact}"])
                    command = _with_test_threads(_effective_argv(repo, cwd, command, selected_graphhelm), threads)
                    programs = identities.get("stepPrograms", [])
                    if identity_complete and programs:
                        command[0] = _slot_program(programs[item["index"]])
                    if cli and cli["source"] == "head-build" and Path(item["argv"][0]).name.lower() in ("graphhelm", "graphhelm.exe"):
                        command[0] = cli["path"]
                    commands.append(command)
                # #1932: two or more plain cargo test steps in one batch are built there with
                # --no-run and their executables run side by side after it, when memory allows.
                side: dict[int, tuple[str, list[tuple[str, str]], list[str]]] = {}
                limit = _parallel_limit(_free_memory_gb(), reserve) if getattr(args, "parallel_steps", True) else 1
                if batch_mode and limit > 1 and len(group) > 1:
                    for local, item in enumerate(group):
                        split = None if item.get("serial") else _test_split(commands[local])
                        if split is not None:
                            side[local] = split
                    if len(side) + len(built) < 2:
                        side = {}
                    for local in side:
                        commands[local] = _no_run(commands[local])
                    if side:
                        _progress(f"[reached-tests] steps {[indices[local] for local in side]}: build with --no-run, "
                                  f"then run up to {limit} test executables side by side", report)
                is_batch = batch_mode and len(group) > 1 or batch_mode and _batchable(entry)
                if is_batch:
                    # The CLI receives original argv; its Rust worker selects the child cwd/target.
                    command = [str(selected_graphhelm), "--json", "workspace", "slot", "--root", args.root,
                               "--lane", args.lane, "--jobs", jobs, *stage_args, "--label", f"reached-batch-{indices[0]}",
                               "--max-wait", repr(remaining_budget / 60.0), *pr_target_args(args, before), "--", *commands[0]]
                    # Batch commands are carried by the opt-in environment, never by the CLI argv.
                    payload = {"schema": _BATCH_SCHEMA, "commands": commands,
                               "budgetSeconds": remaining_budget, "deadlineUnixMs": deadline_unix_ms,
                               "leaseSeconds": 30}
                elif entry["slot"]:
                    command = [str(selected_graphhelm), "--json", "workspace", "slot", "--root", args.root,
                               "--lane", args.lane, "--jobs", jobs, *stage_args, "--label", f"reached-step-{entry['index']}",
                               "--max-wait", repr(remaining_budget / 60.0), *pr_target_args(args, before), "--", *commands[0]]
                    payload = None
                else:
                    command = commands[0]
                    payload = None
                env = dict(child_env)
                env.pop("GRAPHHELM_SLOT_BATCH", None)
                if cli and cli["source"] in ("head-build", "GRAPHHELM_CLI"):
                    env["GRAPHHELM_CLI"] = cli["path"]  # absolute: the step may run from another folder
                if cli and cli["source"] == "head-build":
                    # Only this step: a PATH lookup is never exported to the others.
                    env["PATH"] = str(Path(cli["path"]).parent) + os.pathsep + env.get("PATH", "")
                if payload is not None:
                    env["GRAPHHELM_SLOT_BATCH"] = json.dumps(payload, separators=(",", ":"))
                step_started = time.monotonic()
                timed_out = False
                with logfile.open("w", encoding="utf-8") as stream:
                    try:
                        proc = subprocess.run(command, cwd=cwd, stdout=stream, stderr=subprocess.STDOUT,
                                              text=True, env=env, stdin=subprocess.DEVNULL,
                                              creationflags=NO_WINDOW, timeout=max(0.001, remaining_budget))
                    except subprocess.TimeoutExpired:
                        timed_out = True
                        proc = None
                step_seconds = round(time.monotonic() - step_started, 3)
                elapsed = time.monotonic() - started
                if timed_out:
                    index = entry["index"]
                    tail = _tail(logfile)
                    report["pending"].remove(index)
                    report["completed"].append({"index": index, "argv": entry["argv"], "cwd": entry["cwd"],
                                                 "slot": entry["slot"], "returncode": None, "timedOut": True,
                                                 "late": True, "stepSeconds": step_seconds, "proofKey": keys[index],
                                                 "log": str(logfile), "tail": tail,
                                                 "error": "step exceeded the remaining runner budget"})
                    report["status"] = "budgetExceeded"
                    report["error"] = f"step {index} exceeded the remaining runner budget"
                    break
                # #1892: name the slow step as it finishes, not only in the JSON report.
                _progress(f"[reached-tests] steps {indices}: {step_seconds:.1f}s (exit {proc.returncode}; "
                          f"total {elapsed:.1f}s)", report)
                if entry["slot"]:
                    if is_batch:
                        batch, q, h = _batch_envelope(logfile, proc.returncode)
                        parsed, error = _batch_result(batch, len(group), proc.returncode) if batch is not None else (None, _slot_refusal(logfile) or "missing or malformed batch telemetry")
                        if q is None or h is None:
                            queue = held = None
                        elif queue is not None and held is not None:
                            queue += q
                            held += h
                        if parsed is None:
                            report["error"] = error
                            report["status"] = "incomplete"
                            break
                        report.setdefault("batches", []).append({"indices": indices, **parsed,
                                                                  "log": str(logfile), "waitedSeconds": q,
                                                                  "heldSeconds": h})
                        completed_count = len(parsed["completed"])
                        deferred: list[dict[str, Any]] = []
                        for local, child in enumerate(parsed["completed"]):
                            index = indices[local]
                            _progress(f"[reached-tests]   step {index}: {child['elapsedSeconds']}s (exit {child['exitCode']})", report)
                            if local in side and child["exitCode"] == 0:
                                package, targets, tail = side[local]
                                deferred.append({"index": index, "local": local, "package": package,
                                                 "targets": targets, "args": tail,
                                                 "buildSeconds": child["elapsedSeconds"],
                                                 "log": logs / f"step-{index}.log"})
                                continue
                            report["pending"].remove(index)
                            report["completed"].append({"index": index, "batchLocalIndex": local,
                                                         "argv": steps[index]["argv"], "cwd": steps[index]["cwd"], "slot": True,
                                                         "returncode": child["exitCode"], "elapsedSeconds": child["elapsedSeconds"],
                                                         "stepSeconds": child["elapsedSeconds"], "proofKey": keys[index],
                                                         "late": elapsed > args.budget_seconds,
                                                         "log": str(logfile), "tail": _tail(logfile)})
                        if deferred:
                            envelope = _last_json(logfile)
                            target_dir = ((envelope or {}).get("data") or {}).get("targetDir")
                            for job in deferred:
                                job["executables"] = _test_executables(logfile, job["package"], job["targets"])
                                argv0 = steps[job["index"]]["argv"]
                                job["extraEnv"] = {"CARGO_TARGET_DIR": str(target_dir)} if target_dir else {}
                                if len(argv0) > 1 and argv0[1].startswith("+"):
                                    job["extraEnv"]["RUSTUP_TOOLCHAIN"] = argv0[1][1:]
                                job["extraEnv"].update(_cargo_config_env(repo / steps[job["index"]]["cwd"], child_env))
                            # A step whose executables the log does not name runs again the old way.
                            fallback = [job for job in deferred if job["executables"] is None]
                            built.extend(job for job in deferred if job["executables"] is not None)
                            if fallback:
                                _progress(f"[reached-tests] steps {[job['index'] for job in fallback]}: executables not "
                                          "found in the build log; running them through cargo", report)
                                work[0:0] = [{**group[job["local"]], "serial": True} for job in fallback]
                        # A lease boundary ends a batch after its first long build: keep the built
                        # executables until the rest are built too, so they still run side by side.
                        if built and not (parsed["stopReason"] == "leaseBoundary" and parsed["remaining"]):
                            ready, built = built, []
                            parallel_started = time.monotonic()
                            _run_parallel(ready, limit, child_env, reserve, report=report)
                            _progress(f"[reached-tests] steps {[job['index'] for job in ready]}: side by side "
                                      f"{time.monotonic() - parallel_started:.1f}s (total {time.monotonic() - started:.1f}s)", report)
                            side_red = False
                            for job in ready:
                                index = job["index"]
                                report["pending"].remove(index)
                                seconds = round(job["buildSeconds"] + job["seconds"], 3)
                                tail_text = _tail(job["log"])
                                result = {"index": index, "batchLocalIndex": job["local"],
                                          "argv": steps[index]["argv"], "cwd": steps[index]["cwd"], "slot": True,
                                          "returncode": job["returncode"], "elapsedSeconds": seconds,
                                          "stepSeconds": seconds, "buildSeconds": job["buildSeconds"],
                                          "testSeconds": job["seconds"], "sideBySide": True,
                                          "proofKey": keys[index],
                                          "late": time.monotonic() - started > args.budget_seconds,
                                          "log": str(job["log"]), "tail": tail_text}
                                side_red = side_red or result["returncode"] != 0
                                report["completed"].append(result)
                            if side_red and keep_going:
                                red = True
                            elif side_red:
                                report["status"] = "failed"
                                break
                        if parsed["stopReason"] == "childFailure" and keep_going:
                            red = True  # #1459: record the red, then run the batch's remaining steps
                            work[0:0] = group[completed_count:]
                            continue
                        if parsed["stopReason"] in {"childFailure", "spawnFailure"}:
                            report["status"] = "failed"
                            break
                        if parsed["remaining"]:
                            pending_entries = group[completed_count:]
                            work[0:0] = pending_entries
                            if parsed["stopReason"] == "deadline":
                                report["status"] = "budgetExceeded"
                                break
                            if completed_count == 0:
                                report["status"] = "incomplete"
                                report["error"] = "batch boundary made no progress"
                                break
                        continue
                    q, h = _slot_telemetry(logfile, command)
                    if q is None or h is None:
                        queue = held = None
                    elif queue is not None and held is not None:
                        queue += q
                        held += h
                index = entry["index"]
                tail = _tail(logfile)
                no_pytest_tests = command[1:3] == ["-m", "pytest"] and (proc.returncode == 5 or "no tests ran" in tail.lower())
                report["pending"].remove(index)
                result = {"index": index, "argv": entry["argv"], "cwd": entry["cwd"], "slot": entry["slot"],
                          "returncode": proc.returncode, "late": elapsed > args.budget_seconds,
                          "stepSeconds": step_seconds, "proofKey": keys[index], "log": str(logfile), "tail": tail}
                if cli:
                    result["cli"] = cli
                if proc.returncode == 0 and re.search(r"^UNOBSERVED:", tail, re.M):
                    # A step that could not run its observer is neither a pass nor a red.
                    result["error"] = (re.findall(r"^UNOBSERVED:.*$", tail, re.M) or ["UNOBSERVED"])[-1].strip()
                    result["unobserved"] = True
                if no_pytest_tests:
                    result["returncode"] = proc.returncode or 1
                    result["error"] = "pytest collected no tests"
                zero_tests = "-m" in entry["argv"] and "unittest" in entry["argv"] and bool(_UNITTEST_ZERO.search(tail))
                if zero_tests:
                    result["zeroTests"] = True
                if _vitest_step(entry):
                    evidence, evidence_error = _vitest_evidence(logs / f"vitest-{index}.json")
                    result["vitest"] = evidence
                    if evidence_error:
                        result["error"] = evidence_error
                    elif evidence["failed"] or evidence["errors"]:
                        result["error"] = "Vitest reported test or suite failures"
                    elif evidence["passed"] == 0 or not evidence["success"]:
                        result["error"] = "Vitest executed no passing tests or reported unsuccessful"
                report["completed"].append(result)
                if zero_tests:
                    report["status"] = "incomplete"
                    report["error"] = f"step {index} unittest discovered zero tests"
                    break
                vitest_red = bool(result.get("error") and result.get("vitest") and result["vitest"]["failed"])
                if keep_going and (result["returncode"] or vitest_red):
                    red = True  # #1459: a red is recorded and the next step still runs
                    if vitest_red:
                        report["error"] = f"step {index} {result['error']}"
                elif result["returncode"]:
                    report["status"] = "failed"
                    break
                elif result.get("error") and not result.get("unobserved"):
                    report["status"] = "failed" if vitest_red else "incomplete"
                    report["error"] = f"step {index} {result['error']}"
                    break
                if elapsed > args.budget_seconds:
                    report["status"] = "budgetExceeded"
                    break
            else:
                if report["status"] != "blocked":
                    unobserved = any(e.get("unobserved") for e in report["completed"]) or bool(report.get("skipped"))
                    report["status"] = ("failed" if red else "incomplete" if unobserved or report["pending"]
                                        else "passed")
            if red:
                report["status"] = "failed"  # a later stop never hides a red that already ran
            if not identity_complete:
                reason = identities.get("identityReason", "executable identity is not reusable")
                if report["status"] == "passed" and identities.get("identityCleanupOnly"):
                    # #2393: every step finished with a result; only the runner's helper cleanup
                    # failed. The steps stay the verdict, the hiccup is a named tool warning.
                    report["toolWarnings"] = [reason]
                else:
                    report["error"] = reason
                    if report["status"] == "passed":
                        report["status"] = "incomplete"
                for result in report["completed"]:
                    result.pop("proofKey", None)
                    result.pop("reusable", None)
            report["queueSeconds"] = queue
            report["heldSeconds"] = held
            if head_cli and head_cli.get("source") == "head-build":
                try:  # a debug binary per judged head would pile up beside the reports
                    Path(head_cli["path"]).unlink(missing_ok=True)
                except OSError as exc:
                    _progress(f"[reached-tests] could not remove {head_cli['path']}: {exc}", report)
        after = _git(repo, "rev-parse", "HEAD")
        final_status = _git(repo, "status", "--porcelain=v1")
        report["headAfter"] = after
        if before != after:
            report["status"] = "incomplete"
            report["error"] = "HEAD changed while running"
        elif final_status:
            report["status"] = "incomplete"
            report["error"] = "worktree became dirty while running"
        elif time.monotonic() - started > args.budget_seconds and report["status"] in ("passed", "planned"):
            report["status"] = "budgetExceeded"
        if before == after and not final_status and report.get("fingerprint", {}).get("tools", {}).get("identityComplete", True) and all(e.get("proofKey") for e in report["completed"]):
            # Only now, with HEAD unchanged and the worktree clean, may a pass be reused later.
            for entry in report["completed"]:
                if entry.get("returncode") == 0 and not entry.get("error") and not entry.get("zeroTests") and entry.get("proofKey"):
                    entry["reusable"] = True
    except Exception as exc:
        report["error"] = str(exc)
        report["errorTraceback"] = traceback.format_exc()
        report["status"] = "incomplete"
    report["elapsedSeconds"] = round(time.monotonic() - started, 3)
    # #1516: the receipt splits its wall time into waiting for the slot and working, so a reader of
    # the delivery durations can tell a queued run from a slow one. `slotWaitSeconds` is the time
    # spent queued for the build slot (null when the slot did not report it), `runSeconds` the rest.
    slot_wait = report.get("queueSeconds")
    report["slotWaitSeconds"] = None if slot_wait is None else round(slot_wait, 3)
    report["runSeconds"] = (None if slot_wait is None
                            else round(max(0.0, report["elapsedSeconds"] - slot_wait), 3))
    output.write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    if getattr(args, "json", False):
        print(json.dumps({"status": report["status"], "summary": _summary(report, output),
                          "report": str(output)}))
    else:
        print(_summary(report, output))
    return 0 if report["status"] in ("passed", "planned") else 1


def default_output(repo: Path, lane: str) -> Path:
    """Per-worktree, per-lane report path outside the repository, so `--output` is optional (#1538)."""
    safe = re.sub(r"[^A-Za-z0-9._-]", "_", f"{repo.resolve().name}-{lane}")
    return Path(tempfile.gettempdir()) / "graphhelm-reached" / f"{safe}.json"


def default_lane(repo: Path) -> str:
    """Lane for a run that names none: one per worktree, so lanes never share a build-directory cap (#1555)."""
    name = re.sub(r"[^A-Za-z0-9._-]", "_", repo.resolve().name)[:48] or "worktree"
    return f"reached-{name}"


def pr_target_args(args: argparse.Namespace, head: str) -> list[str]:
    """Carry one optional PR identity to every managed Cargo slot command."""
    pr = getattr(args, "pr", None)
    if pr is None:
        return []
    return ["--pr", str(pr), "--pr-head", head]


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.split("\n", 1)[0])
    ap.add_argument("--repo", default=".")
    ap.add_argument("--base", default="origin/main")
    ap.add_argument("--head", default="HEAD")
    ap.add_argument("--root", default="D:/gh")
    ap.add_argument("--lane", help="build-slot lane (default: reached-<worktree directory name>)")
    ap.add_argument("--pr", type=int, help="share a warm target for this pull request")
    ap.add_argument("--graphhelm", help="GraphHelm executable; overrides GRAPHHELM_CLI and PATH")
    ap.add_argument("--output", help="report path, outside the repository "
                    "(default: <system temp>/graphhelm-reached/<repo dir>-<lane>.json)")
    # #1459: 180 s ended almost every first run `budgetExceeded` after one step, because the budget
    # includes waiting for the shared slot; 900 s fits a warm plan plus an ordinary queue.
    ap.add_argument("--budget-seconds", type=float, default=900)
    ap.add_argument("--jobs", type=int, default=6,
                    help="cargo build jobs for every slot command (1..32; default 6; one root up to 16)")
    ap.add_argument("--test-threads", type=int,
                    help="libtest threads for every cargo test step (1..64; default: from free memory and cores, floor 2, ceiling 8)")
    ap.add_argument("--memory-reserve-gib", type=float,
                    help="free RAM kept for the Runtime and the owner: under it, tests run one thread and "
                         "one executable at a time (default 3, or GRAPHHELM_MEMORY_RESERVE_GIB)")
    ap.add_argument("--no-parallel-steps", dest="parallel_steps", action="store_false",
                    help="run the cargo test steps of a batch one after another, as before #1932")
    ap.add_argument("--allow-whole-package")
    # #1470: a review or merge run is admitted to the build slot before waiting implement plans.
    ap.add_argument("--stage", choices=("implement", "review", "merge"), default="implement",
                    help="delivery step this run serves; review and merge jobs are served first")
    ap.add_argument("--include-browser", action="store_true",
                    help="allow selector steps marked observer=browser when local Playwright is installed")
    batch = ap.add_mutually_exclusive_group()
    batch.add_argument("--batch-slot", dest="batch_slot", action="store_true",
                       help="use the versioned serial Cargo slot batch protocol (default)")
    batch.add_argument("--no-batch-slot", dest="batch_slot", action="store_false",
                       help="run each Cargo command in its own slot invocation")
    ap.set_defaults(batch_slot=True)
    ap.add_argument("--plan", action="store_true")
    ap.add_argument("--no-resume", dest="resume", action="store_false",
                    help="ignore passes recorded in --output and run every step")
    ap.add_argument("--min-free-gb", type=float,
                    help="free space required before any step runs (default 10 with Cargo steps, else 1)")
    ap.add_argument("--skip-preflight", action="store_true",
                    help="run even when preflight finds a problem; the problems stay in the report")
    ap.add_argument("--json", action="store_true", help="print the short summary as JSON; the full report is in --output")
    ap.add_argument("--keep-going", action="store_true",
                    help="run every step after a failed one and report every red in one pass (status stays failed)")
    args = ap.parse_args(argv)
    if not 1 <= args.jobs <= 32:
        ap.error("--jobs must be between 1 and 32")
    if args.pr is not None and args.pr <= 0:
        ap.error("--pr must be a positive integer")
    if args.test_threads is not None and not 1 <= args.test_threads <= 64:
        ap.error("--test-threads must be between 1 and 64")
    if args.memory_reserve_gib is not None and not 0 <= args.memory_reserve_gib <= 1024:
        ap.error("--memory-reserve-gib must be between 0 and 1024")
    if not args.lane:
        args.lane = default_lane(Path(args.repo))
    if not args.output:
        args.output = str(default_output(Path(args.repo), args.lane))
    return run(args)


if __name__ == "__main__":
    raise SystemExit(main())
