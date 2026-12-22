"""Source guard: every child a repository Python script (tools, plugin hooks, tests) starts runs hidden, never in a new console window.

Owner rule: on Windows each spawn passes ``creationflags=NO_WINDOW`` (``CREATE_NO_WINDOW`` there,
0 elsewhere), so agents running tools see no flashing consoles. A spawn site without it fails here.
"""
import ast
import sys
import unittest
import warnings
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
SKIP = {"node_modules", "target", ".git"}
SPAWN = {"Popen", "run", "call", "check_output", "check_call"}
# These cannot take creationflags, so they cannot hide a window: forbidden outright.
FORBIDDEN = {("subprocess", "getoutput"), ("subprocess", "getstatusoutput"), ("os", "system"),
             ("os", "popen"), ("os", "startfile"), ("asyncio", "create_subprocess_exec"),
             ("asyncio", "create_subprocess_shell")}
SPAWN_PREFIXES = {"os": ("spawn", "exec", "posix_spawn")}


def _aliases(tree: ast.AST) -> tuple[dict[str, str], dict[str, tuple[str, str]]]:
    """Module aliases (``import subprocess as sp``) and imported functions (``from subprocess
    import run as r``) for the modules the guard watches."""
    modules: dict[str, str] = {}
    functions: dict[str, tuple[str, str]] = {}
    for node in ast.walk(tree):
        if isinstance(node, ast.Import):
            for alias in node.names:
                if alias.name in {"subprocess", "os", "asyncio"}:
                    modules[alias.asname or alias.name] = alias.name
        elif isinstance(node, ast.ImportFrom) and node.module in {"subprocess", "os", "asyncio"}:
            for alias in node.names:
                functions[alias.asname or alias.name] = (node.module, alias.name)
    return modules, functions


def _target(node: ast.Call, modules, functions) -> tuple[str, str] | None:
    func = node.func
    if isinstance(func, ast.Attribute) and isinstance(func.value, ast.Name):
        module = modules.get(func.value.id, func.value.id if func.value.id in {"subprocess", "os", "asyncio"} else None)
        return (module, func.attr) if module else None
    if isinstance(func, ast.Name) and func.id in functions:
        return functions[func.id]
    return None


# A test file in these scopes may exempt itself with this marker (the same rule as #2585 in the Rust
# guard). Any other occurrence still fails: the marker never exempts a non-test file.
MARKER = "# graphhelm:intentional-visible-window \u2014".encode("utf-8")
EXEMPT_SCOPES = (("plugins", "graphhelm", "hooks"), ("tools", "no-window"))


def _exempt(parts: tuple, source: bytes) -> bool:
    name = parts[-1]
    scoped = any(parts[:len(scope)] == scope for scope in EXEMPT_SCOPES)
    return name.startswith("test_") and scoped and MARKER in source


def offenders(root: Path) -> list[str]:
    found = []
    for path in sorted(root.rglob("*.py")):
        parts = path.relative_to(root).parts
        if SKIP & set(parts) or parts[:2] == (".graphhelm", "observers"):
            continue
        source = path.read_bytes()
        if _exempt(parts, source):
            continue
        if source.startswith(b"\xef\xbb\xbf"):
            found.append(f"{path.relative_to(root)}:1 UTF-8 BOM is not allowed")
        with warnings.catch_warnings():
            warnings.simplefilter("ignore", SyntaxWarning)
            tree = ast.parse(source.decode("utf-8-sig"), filename=str(path))
        modules, functions = _aliases(tree)
        for node in ast.walk(tree):
            if not isinstance(node, ast.Call):
                continue
            target = _target(node, modules, functions)
            if target is None:
                continue
            module, name = target
            where = f"{path.relative_to(root)}:{node.lineno}"
            if target in FORBIDDEN or name.startswith(SPAWN_PREFIXES.get(module, ("\0",))):
                found.append(f"{where} {module}.{name} cannot hide its window")
            elif module == "subprocess" and name in SPAWN:
                flags = [keyword.value for keyword in node.keywords if keyword.arg == "creationflags"]
                if not flags:
                    found.append(f"{where} subprocess.{name} without creationflags=NO_WINDOW")
                elif any(isinstance(flag, ast.Constant) and flag.value == 0 for flag in flags):
                    found.append(f"{where} subprocess.{name} with creationflags=0 hides nothing")
    return found


class NoConsoleWindow(unittest.TestCase):
    def test_every_tool_spawn_site_hides_its_console_window(self):
        self.assertEqual(offenders(REPO), [])

    def test_the_marker_exempts_only_a_test_file_in_a_scoped_directory(self):
        import tempfile
        bare = "import subprocess\nsubprocess.run(['git'])\n"
        marked = "# graphhelm:intentional-visible-window \u2014 negative control\n" + bare
        with tempfile.TemporaryDirectory() as raw:
            root = Path(raw)
            scoped = root / "plugins" / "graphhelm" / "hooks"
            scoped.mkdir(parents=True)
            (scoped / "test_ok.py").write_text(marked, encoding="utf-8")
            (scoped / "helper.py").write_text(marked, encoding="utf-8")
            (scoped / "test_unmarked.py").write_text(bare, encoding="utf-8")
            (root / "tools" / "other").mkdir(parents=True)
            (root / "tools" / "other" / "test_elsewhere.py").write_text(marked, encoding="utf-8")
            (root / "app.py").write_text(marked, encoding="utf-8")
            self.assertEqual([o.replace("\\", "/") for o in offenders(root)], [
                "app.py:3 subprocess.run without creationflags=NO_WINDOW",
                "plugins/graphhelm/hooks/helper.py:3 subprocess.run without creationflags=NO_WINDOW",
                "plugins/graphhelm/hooks/test_unmarked.py:2 subprocess.run without creationflags=NO_WINDOW",
                "tools/other/test_elsewhere.py:3 subprocess.run without creationflags=NO_WINDOW",
            ])

    def test_the_guard_reports_a_utf8_bom_without_crashing(self):
        import tempfile
        with tempfile.TemporaryDirectory() as raw:
            root = Path(raw)
            (root / "bom.py").write_bytes(b"\xef\xbb\xbfprint('ok')\n")
            self.assertEqual(offenders(root), [
                "bom.py:1 UTF-8 BOM is not allowed",
            ])
    def test_the_guard_catches_a_bare_spawn(self):
        import tempfile
        with tempfile.TemporaryDirectory() as raw:
            root = Path(raw)
            (root / "bad.py").write_text(
                "import subprocess\nsubprocess.run(['git'])\n"
                "subprocess.run(['git'], creationflags=0)\n", encoding="utf-8")
            (root / "bom.py").write_text(
                "import subprocess\nsubprocess.run(['git'])\n", encoding="utf-8-sig")
            (root / "alias.py").write_text(
                "import subprocess as sp\nfrom subprocess import Popen as P, check_output\nimport os\n"
                "sp.run(['git'])\nP(['git'])\ncheck_output(['git'])\nos.spawnl(0, 'git')\n"
                "sp.getoutput('git')\nsp.run(['git'], creationflags=0)\n", encoding="utf-8")
            self.assertEqual(offenders(root), [
                "alias.py:4 subprocess.run without creationflags=NO_WINDOW",
                "alias.py:5 subprocess.Popen without creationflags=NO_WINDOW",
                "alias.py:6 subprocess.check_output without creationflags=NO_WINDOW",
                "alias.py:7 os.spawnl cannot hide its window",
                "alias.py:8 subprocess.getoutput cannot hide its window",
                "alias.py:9 subprocess.run with creationflags=0 hides nothing",
                "bad.py:2 subprocess.run without creationflags=NO_WINDOW",
                "bad.py:3 subprocess.run with creationflags=0 hides nothing",
                "bom.py:1 UTF-8 BOM is not allowed",
                "bom.py:2 subprocess.run without creationflags=NO_WINDOW",
            ])


if __name__ == "__main__":
    # The reached-tests runner judges another checkout with this copy of the guard.
    if sys.argv[1:2] == ["--repo"]:
        REPO = Path(sys.argv[2]).resolve()
        del sys.argv[1:3]
    unittest.main()
