"""The one-command installers, install/get.sh and install/get.ps1, run for real against 127.0.0.1.

Cost: tiny fake archives, a loopback server and one shell per case; no Cargo, no internet. Every
child gets a scratch home; on Windows the user Path is a scratch HKCU key, never HKCU\\Environment.
On Windows, get.sh runs under Git's `sh` with a fake `uname`: a proxy, not a Linux observation.
"""
import hashlib
import http.server
import io
import os
import shutil
import subprocess
import tarfile
import tempfile
import threading
import unittest
import uuid
import zipfile
from pathlib import Path

if os.name == "nt":
    import winreg

NO_WINDOW = subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0
INSTALL = Path(__file__).resolve().parents[2] / "install"
MARK = "extensions/releases/adoption.json"


class Releases:
    """A loopback release page: URL path -> bytes, (302, location) or "hang"."""

    def __init__(self):
        self.pages, self.requests = {}, []
        self.closed, self.released = threading.Event(), []
        owner = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                owner.requests.append(self.path)
                page = owner.pages.get(self.path)
                if page == "hang":  # says nothing until the case is over
                    owner.released.append(owner.closed.wait(120))
                    return
                if isinstance(page, tuple):
                    self.send_response(page[0])
                    self.send_header("Location", page[1])
                    self.end_headers()
                    return
                self.send_response(404 if page is None else 200)
                self.send_header("Content-Length", str(len(page or b"")))
                self.end_headers()
                self.wfile.write(page or b"")

            def log_message(self, *_):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.server.daemon_threads = True
        self.server.handle_error = lambda *_: None
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.url = f"http://127.0.0.1:{self.server.server_address[1]}"

    def publish(self, name, archive, sums=None, at="latest/download"):
        if sums is None:
            sums = f"{hashlib.sha256(archive).hexdigest()}  {name}\n"
        self.pages[f"/{at}/{name}"] = archive
        self.pages[f"/{at}/SHA256SUMS.txt"] = sums.encode()

    def close(self):
        self.closed.set()
        self.server.shutdown()
        self.server.server_close()


class Case(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name).resolve()
        self.home = self.root / "home"
        (self.home / "tmp").mkdir(parents=True)
        self.releases = Releases()
        self.addCleanup(self.releases.close)

    def environment(self, **extra):
        env = {k: v for k, v in os.environ.items()
               if not k.upper().startswith("GRAPHHELM_") and not k.lower().endswith("_proxy")}
        env.update(HOME=str(self.home), USERPROFILE=str(self.home), LOCALAPPDATA=str(self.home / "local"),
                   TEMP=str(self.home / "tmp"), TMP=str(self.home / "tmp"), ZDOTDIR=str(self.home),
                   GRAPHHELM_BASE_URL=self.releases.url, GRAPHHELM_DOWNLOAD_TIMEOUT="20")
        env.update(extra)
        return env


@unittest.skipUnless(shutil.which("sh"), "no POSIX sh on this host")
class GetSh(Case):
    NAME = "graphhelm-ubuntu-24.04-x86_64.tar.gz"
    STEM = "graphhelm-ubuntu-24.04-x86_64"
    SCRIPT = (INSTALL / "get.sh").read_bytes()

    def setUp(self):
        super().setUp()
        self.shims = self.root / "shims"
        self.shims.mkdir()
        self.shim("uname", '[ "$1" = -m ] && echo "${FAKE_MACHINE:-x86_64}" || echo "${FAKE_SYSTEM:-Linux}"')
        self.app = self.home / ".local" / "share" / "graphhelm"
        self.launcher = self.home / ".local" / "bin" / "graphhelm"

    def shim(self, name, body):
        path = self.shims / name
        path.write_bytes(f"#!/bin/sh\n{body}\n".encode())
        path.chmod(0o755)

    def archive(self, mark="one", status=0, extra=()):
        program = f"#!/bin/sh\necho 'graphhelm 1.2.3 {mark}'\nexit {status}\n"
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as tar:
            for name, text in ((f"{self.STEM}/graphhelm", program), (f"{self.STEM}/{MARK}", mark), *extra):
                member = tarfile.TarInfo(name)
                if text is None:
                    member.type, member.linkname = tarfile.SYMTYPE, "/etc"
                    tar.addfile(member)
                    continue
                member.size, member.mode = len(text.encode()), 0o755
                tar.addfile(member, io.BytesIO(text.encode()))
        return data.getvalue()

    def shell(self, command, script=b"", **env):
        env = self.environment(SHIMS=str(self.shims), **{"SHELL": "/bin/sh", **env})
        prefix = 'PATH="$(cygpath -u "$SHIMS" 2>/dev/null || echo "$SHIMS"):$PATH"; export PATH; '
        return subprocess.run([shutil.which("sh"), "-c", prefix + command], input=script, env=env,
                              capture_output=True, timeout=90, creationflags=NO_WINDOW)

    def install(self, script=None, **env):
        """As documented: the script arrives on the shell's standard input."""
        done = self.shell("sh", self.SCRIPT if script is None else script, **env)
        return done.returncode, (done.stdout + done.stderr).decode(errors="replace")

    def installed_mark(self):
        return (self.app / MARK).read_text()

    def leftovers(self):
        return [p.name for p in self.app.parent.glob(".graphhelm-get.*")]

    def test_install_works_from_the_profile_and_a_second_run_upgrades_without_a_second_line(self):
        self.releases.publish(self.NAME, self.archive("one"))
        code, out = self.install()
        self.assertEqual(code, 0, out)
        new_terminal = self.shell('. "$HOME/.profile"; graphhelm --version')
        self.assertIn(b"graphhelm 1.2.3 one", new_terminal.stdout, new_terminal.stderr)
        self.releases.publish(self.NAME, self.archive("two"))
        code, out = self.install()
        self.assertEqual((code, self.installed_mark()), (0, "two"), out)
        self.assertEqual((self.home / ".profile").read_text().count("added by the GraphHelm installer"), 1)
        self.assertEqual(self.leftovers(), [])

    def test_bash_gets_the_line_for_login_and_for_new_windows(self):
        self.releases.publish(self.NAME, self.archive())
        code, out = self.install(SHELL="/bin/bash")
        self.assertEqual(code, 0, out)
        for name in (".bashrc", ".profile"):
            self.assertIn("added by the GraphHelm installer", (self.home / name).read_text(), name)

    def test_a_folder_name_with_a_space_and_a_quote_still_launches(self):
        self.releases.publish(self.NAME, self.archive("odd"))
        done = self.shell('GRAPHHELM_INSTALL_DIR="$HOME/it\'s here"; export GRAPHHELM_INSTALL_DIR; sh', self.SCRIPT)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn(b"graphhelm 1.2.3 odd", self.shell('"$HOME/.local/bin/graphhelm"').stdout)

    def test_a_version_is_downloaded_from_its_tag_and_no_modify_path_edits_no_profile(self):
        self.releases.publish(self.NAME, self.archive("old"), at="download/v1.2.3")
        code, out = self.install(GRAPHHELM_VERSION="1.2.3", GRAPHHELM_NO_MODIFY_PATH="1")
        self.assertEqual((code, self.installed_mark()), (0, "old"), out)
        self.assertFalse((self.home / ".profile").exists())
        self.assertIn('export PATH="', out)

    def test_every_refused_download_keeps_the_working_install(self):
        self.releases.publish(self.NAME, self.archive("one"))
        self.assertEqual(self.install()[0], 0)
        good = self.archive("two")
        cases = {
            "does not match": (good, f"{'0' * 64}  {self.NAME}\n"),
            "exactly one hash": (good, f"{hashlib.sha256(good).hexdigest()}  other.tar.gz\n"),
            "does not run on this system": (self.archive("two", status=1), None),
            "outside its own folder": (self.archive("two", extra=[(f"{self.STEM}/../escaped", "x")]), None),
            "holds a link": (self.archive("two", extra=[(f"{self.STEM}/link", None)]), None),
        }
        for message, (archive, sums) in cases.items():
            with self.subTest(message):
                self.releases.publish(self.NAME, archive, sums)
                code, out = self.install()
                self.assertNotEqual(code, 0, out)
                self.assertIn(message, out)
                self.assertEqual(self.installed_mark(), "one")
                self.assertEqual(self.leftovers(), [])
                self.assertEqual(list(self.home.rglob("escaped")), [])

    def test_a_missing_release_and_a_silent_server_fail_and_install_nothing(self):
        code, out = self.install()
        self.assertNotEqual(code, 0, out)
        self.assertIn("no such release is published", out)
        self.releases.pages[f"/latest/download/{self.NAME}"] = "hang"
        code, out = self.install(GRAPHHELM_DOWNLOAD_TIMEOUT="2")
        self.assertNotEqual(code, 0, out)
        self.assertEqual(self.releases.released, [], "the script waited for the server instead of its deadline")
        self.assertFalse(self.app.exists() or self.launcher.exists())

    def test_plain_http_is_refused_off_this_machine_and_as_a_redirect(self):
        for base in ("http://example.invalid", "http://127.0.0.1:1@example.invalid", "ftp://127.0.0.1"):
            code, out = self.install(GRAPHHELM_BASE_URL=base)
            self.assertIn("must use https", out, base)
        self.releases.publish(self.NAME, self.archive(), at="elsewhere")
        self.releases.pages[f"/latest/download/{self.NAME}"] = (302, f"{self.releases.url}/elsewhere/{self.NAME}")
        code, out = self.install()
        self.assertNotEqual(code, 0, out)
        self.assertNotIn(f"/elsewhere/{self.NAME}", self.releases.requests)

    def test_wget_downloads_when_there_is_no_curl_and_follows_no_plain_redirect(self):
        tools = ("sh", "wget", "timeout", "mktemp", "mkdir", "mv", "rm", "ls", "grep", "awk", "sed", "tail",
                 "tr", "tar", "gzip", "sha256sum", "chmod", "cat", "dirname")
        for tool in tools:
            found = self.shell(f"command -v {tool}").stdout.decode().strip()
            if not found.startswith("/"):
                self.skipTest(f"{tool} is not on this host")
            self.shim(tool, f'exec "{found}" "$@"')
        only = 'PATH=${PATH%%:*}; export PATH; command -v curl && exit 9; sh'
        self.releases.publish(self.NAME, self.archive("wget"))
        done = self.shell(only, self.SCRIPT)
        self.assertEqual((done.returncode, self.installed_mark()), (0, "wget"), done.stderr)
        self.releases.pages[f"/latest/download/{self.NAME}"] = (302, f"{self.releases.url}/elsewhere")
        self.releases.requests.clear()
        done = self.shell(only, self.SCRIPT)
        self.assertNotEqual(done.returncode, 0)
        self.assertNotIn("/elsewhere", self.releases.requests)

    def test_another_graphhelm_earlier_on_path_is_named(self):
        self.shim("graphhelm", "echo other")
        self.releases.publish(self.NAME, self.archive())
        code, out = self.install()
        self.assertEqual(code, 0, out)
        self.assertIn("This terminal still runs", out)
        done = self.shell('PATH="$PATH:$HOME/.local/bin"; export PATH; sh', self.SCRIPT)
        self.assertIn(b"comes earlier on PATH", done.stdout, done.stderr)

    def test_with_profile_editing_off_no_new_terminal_is_promised(self):
        self.shim("graphhelm", "echo other")
        self.releases.publish(self.NAME, self.archive())
        code, out = self.install(GRAPHHELM_NO_MODIFY_PATH="1")
        self.assertEqual(code, 0, out)
        self.assertNotIn("a new one runs", out)
        self.assertIn('export PATH="', out)
        self.assertFalse((self.home / ".profile").exists())

    def test_only_our_own_leftovers_are_removed_and_never_the_only_copy(self):
        self.releases.publish(self.NAME, self.archive())
        parent = self.app.parent
        ours, only_copy = parent / ".graphhelm-get.a1B2c3", parent / ".graphhelm-get.d4E5f6"
        other = parent / ".graphhelm-get.not-ours"
        for folder in (ours / "new", only_copy / "old", other):
            folder.mkdir(parents=True)
        code, out = self.install()
        self.assertEqual(code, 0, out)
        self.assertEqual([ours.exists(), only_copy.exists()], [False, True])
        self.assertEqual(self.install()[0], 0)
        self.assertEqual([only_copy.exists(), other.exists()], [False, True])

    def test_files_this_installer_did_not_write_are_never_replaced(self):
        self.releases.publish(self.NAME, self.archive())
        for foreign, message in ((self.app / "notes.txt", "did not put there"),
                                 (self.launcher, "did not write it")):
            foreign.parent.mkdir(parents=True, exist_ok=True)
            foreign.write_text("mine")
            code, out = self.install()
            self.assertIn(message, out)
            self.assertNotEqual(code, 0)
            self.assertEqual(foreign.read_text(), "mine")
            foreign.unlink()

    def test_an_unsupported_system_changes_nothing(self):
        for fake in ({"FAKE_SYSTEM": "Darwin"}, {"FAKE_MACHINE": "aarch64"}):
            code, out = self.install(**fake)
            self.assertNotEqual(code, 0, out)
            self.assertIn("Ubuntu 24.04-compatible", out)
            self.assertIn("build from source", out)
        self.assertEqual((self.releases.requests, (self.home / ".local").exists()), ([], False))

    def test_a_script_cut_in_the_middle_does_nothing(self):
        self.releases.publish(self.NAME, self.archive())
        body = self.SCRIPT.rstrip()
        last = body.rindex(b'main "$@"')
        for cut in [*range(200, last, 397), last, last + 3]:
            self.install(body[:cut])
            self.assertEqual((self.releases.requests, (self.home / ".local").exists()), ([], False), cut)


def registry_values(key):
    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, key) as handle:
        try:
            return winreg.QueryValueEx(handle, "Path")
        except FileNotFoundError:
            return None


@unittest.skipUnless(os.name == "nt", "get.ps1 installs on Windows only")
class GetPs1(Case):
    NAME = "graphhelm-windows-x86_64.zip"
    STEM = "graphhelm-windows-x86_64"
    SCRIPT = INSTALL / "get.ps1"
    SHELL = "powershell"

    def setUp(self):
        super().setUp()
        self.real_path = registry_values("Environment")
        self.addCleanup(lambda: self.assertEqual(registry_values("Environment"), self.real_path))
        parent = f"Software\\GraphHelmInstallerTest-{uuid.uuid4().hex}"
        self.key = f"{parent}\\Environment"
        winreg.CreateKey(winreg.HKEY_CURRENT_USER, self.key).Close()
        for key in (parent, self.key):  # removed in reverse order: the child first
            self.addCleanup(winreg.DeleteKey, winreg.HKEY_CURRENT_USER, key)
        self.app = self.home / "local" / "Programs" / "GraphHelm"

    def set_user_path(self, value, kind):
        with winreg.OpenKey(winreg.HKEY_CURRENT_USER, self.key, 0, winreg.KEY_SET_VALUE) as handle:
            winreg.SetValueEx(handle, "Path", 0, kind, value)

    def archive(self, mark="one", program="curl.exe", extra=()):
        """A Windows program stands in for graphhelm.exe: curl answers --version, find refuses it."""
        data = io.BytesIO()
        with zipfile.ZipFile(data, "w") as zipped:
            zipped.write(Path(os.environ["SystemRoot"]) / "System32" / program, f"{self.STEM}/graphhelm.exe")
            zipped.writestr(f"{self.STEM}/{MARK}", mark)
            for name in extra:
                zipped.writestr(name, "x")
        return data.getvalue()

    def powershell(self, arguments, **env):
        env = self.environment(GRAPHHELM_PATH_KEY=self.key, GET_PS1=str(self.SCRIPT), **env)
        env.pop("PSModulePath", None)
        done = subprocess.run([shutil.which(self.SHELL), "-NoProfile", "-ExecutionPolicy", "Bypass", *arguments],
                              env=env, capture_output=True, text=True, errors="replace", timeout=120,
                              creationflags=NO_WINDOW)
        return done.returncode, " ".join((done.stdout + done.stderr).split()), done

    def install(self, *arguments, **env):
        code, _, done = self.powershell(["-File", str(self.SCRIPT), *arguments], **env)
        # Windows PowerShell wraps error text at the console width, in the middle of words.
        return code, (done.stdout + done.stderr).replace("\r", "").replace("\n", "")

    def piped(self, body="[IO.File]::ReadAllText($env:GET_PS1)", **env):
        """As documented, through `iex`; the line after it proves the window stays open."""
        command = f"try {{ Invoke-Expression ({body}) }} catch {{ \"CAUGHT $($_.Exception.Message)\" }}; 'STILL-HERE'"
        return self.powershell(["-Command", command], **env)

    def installed_mark(self):
        return (self.app / MARK).read_text()

    def leftovers(self):
        return [p.name for p in self.app.parent.glob(".gh-get-*")]

    def test_iex_installs_keeps_the_path_as_it_was_and_a_second_run_upgrades_without_a_duplicate(self):
        for kind in (winreg.REG_EXPAND_SZ, winreg.REG_SZ):
            with self.subTest(kind=kind):
                before = r"%SystemRoot%\nowhere;C:\other;;C:\last"
                self.set_user_path(before, kind)
                self.releases.publish(self.NAME, self.archive("one"))
                code, out, _ = self.piped()
                self.assertIn("STILL-HERE", out)
                self.assertNotIn("CAUGHT", out)
                self.releases.publish(self.NAME, self.archive("two"))
                code, out = self.install()
                self.assertEqual((code, self.installed_mark()), (0, "two"), out)
                self.assertEqual(registry_values(self.key), (f"{before};{self.app}", kind))
                self.assertEqual(self.leftovers(), [])
                found = shutil.which("graphhelm", path=registry_values(self.key)[0])
                self.assertEqual(Path(found).parent, self.app)
                done = subprocess.run([found, "--version"], capture_output=True, timeout=30, creationflags=NO_WINDOW)
                self.assertEqual(done.returncode, 0)

    def test_parameters_choose_the_version_and_folder_and_can_leave_the_path_alone(self):
        self.releases.publish(self.NAME, self.archive("old"), at="download/v1.2.3")
        target = self.root / "chosen folder"
        code, out = self.install("-Version", "1.2.3", "-InstallDir", str(target), "-NoModifyPath")
        self.assertEqual((code, (target / MARK).read_text()), (0, "old"), out)
        self.assertIsNone(registry_values(self.key))
        self.assertFalse(self.app.exists())

    def test_every_refused_download_keeps_the_working_install(self):
        self.releases.publish(self.NAME, self.archive("one"))
        self.assertEqual(self.install()[0], 0)
        good = self.archive("two")
        cases = {
            "does not match": (good, f"{'0' * 64}  {self.NAME}\n"),
            "exactly one hash": (good, f"{hashlib.sha256(good).hexdigest()}  other.zip\n"),
            "does not run on this system": (self.archive("two", program="find.exe"), None),
            "outside its own folder": (self.archive("two", extra=[f"{self.STEM}/../escaped"]), None),
        }
        for message, (archive, sums) in cases.items():
            with self.subTest(message):
                self.releases.publish(self.NAME, archive, sums)
                code, out = self.install()
                self.assertNotEqual(code, 0, out)
                self.assertIn(message, out)
                self.assertEqual(self.installed_mark(), "one")
                self.assertEqual(self.leftovers(), [])
                self.assertEqual(list(self.home.rglob("escaped")), [])

    def test_a_running_program_is_left_as_it_is(self):
        self.releases.publish(self.NAME, self.archive("one"))
        self.assertEqual(self.install()[0], 0)
        self.releases.publish(self.NAME, self.archive("two"))
        self.releases.pages["/running"] = "hang"
        # The stand-in is curl, so it keeps running for as long as the server says nothing.
        running = subprocess.Popen([str(self.app / "graphhelm.exe"), "-s", "--max-time", "100",
                                    f"{self.releases.url}/running"],
                                   env=self.environment(), creationflags=NO_WINDOW)
        self.addCleanup(running.wait, 30)
        self.addCleanup(running.kill)
        code, out = self.install()
        self.assertIsNone(running.poll(), "the program stopped, so this run proves nothing")
        self.assertNotEqual(code, 0, out)
        self.assertIn("is running or in use", out)
        self.assertEqual((self.installed_mark(), self.leftovers()), ("one", []))

    def test_a_held_file_elsewhere_in_the_install_also_refuses(self):
        self.releases.publish(self.NAME, self.archive("one"))
        self.assertEqual(self.install()[0], 0)
        self.releases.publish(self.NAME, self.archive("two"))
        with (self.app / MARK).open("rb"):
            code, out = self.install()
        self.assertNotEqual(code, 0, out)
        self.assertIn("is running or in use", out)
        self.assertEqual((self.installed_mark(), self.leftovers()), ("one", []))

    def test_only_our_own_leftovers_are_removed_and_never_the_only_copy(self):
        self.releases.publish(self.NAME, self.archive())
        parent = self.app.parent
        ours, only_copy = parent / ".gh-get-0a1b2c3d", parent / ".gh-get-4e5f6a7b"
        others = [parent / ".gh-get-notours", parent / ".gh-0a1b2c3d"]
        for folder in (ours / "new", only_copy / "old", *others):
            folder.mkdir(parents=True)
        code, out = self.install()
        self.assertEqual(code, 0, out)
        # There was no install when this run started, so `old` may be all that is left of one.
        self.assertEqual([ours.exists(), only_copy.exists()], [False, True])
        self.assertEqual(self.install()[0], 0)
        self.assertFalse(only_copy.exists())
        self.assertEqual([folder.exists() for folder in others], [True, True])

    def test_a_missing_release_and_a_silent_server_fail_and_install_nothing(self):
        code, out = self.install()
        self.assertNotEqual(code, 0, out)
        self.assertIn("no such release is published", out)
        self.releases.pages[f"/latest/download/{self.NAME}"] = "hang"
        code, out = self.install(GRAPHHELM_DOWNLOAD_TIMEOUT="2")
        self.assertNotEqual(code, 0, out)
        self.assertEqual(self.releases.released, [], "the script waited for the server instead of its deadline")
        self.assertFalse(self.app.exists())
        self.assertIsNone(registry_values(self.key))

    def test_plain_http_is_refused_off_this_machine_and_as_a_redirect(self):
        for base in ("http://example.invalid", "http://127.0.0.1:1@example.invalid", "ftp://127.0.0.1"):
            code, out = self.install(GRAPHHELM_BASE_URL=base)
            self.assertIn("must use https", out, base)
        self.releases.publish(self.NAME, self.archive(), at="elsewhere")
        self.releases.pages[f"/latest/download/{self.NAME}"] = (302, f"{self.releases.url}/elsewhere/{self.NAME}")
        code, out = self.install()
        self.assertNotEqual(code, 0, out)
        self.assertNotIn(f"/elsewhere/{self.NAME}", self.releases.requests)

    def test_another_graphhelm_earlier_on_path_is_named(self):
        other = self.root / "other"
        other.mkdir()
        (other / "graphhelm.exe").write_bytes(b"")
        self.set_user_path(str(other), winreg.REG_SZ)
        self.releases.publish(self.NAME, self.archive())
        code, out = self.install()
        self.assertEqual(code, 0, out)
        self.assertIn("comes earlier on PATH", out)

    def test_files_this_installer_did_not_write_are_never_replaced(self):
        self.releases.publish(self.NAME, self.archive())
        self.app.mkdir(parents=True)
        (self.app / "notes.txt").write_text("mine")
        code, out = self.install()
        self.assertNotEqual(code, 0, out)
        self.assertIn("did not put there", out)
        self.assertEqual([p.name for p in self.app.iterdir()], ["notes.txt"])

    def test_an_unsupported_processor_changes_nothing_and_leaves_the_window_open(self):
        code, out, _ = self.piped(PROCESSOR_ARCHITECTURE="ARM64", PROCESSOR_ARCHITEW6432="")
        self.assertIn("STILL-HERE", out)
        self.assertIn("CAUGHT GraphHelm was not installed: nothing was changed", out)
        self.assertIn("build from source", out)
        self.assertEqual((self.releases.requests, self.app.exists()), ([], False))

    def test_a_script_cut_in_the_middle_does_nothing(self):
        self.releases.publish(self.NAME, self.archive())
        text = self.SCRIPT.read_text(encoding="ascii").rstrip()
        last = text.rindex("Install-GraphHelm @args")
        cuts = [*range(400, last, len(text) // 7), last, last + 9]
        for cut in cuts:
            code, out, _ = self.piped(f"[IO.File]::ReadAllText($env:GET_PS1).Substring(0, {cut})")
            self.assertIn("STILL-HERE", out, cut)
            self.assertEqual((self.releases.requests, self.app.exists()), ([], False), cut)


@unittest.skipUnless(os.name == "nt" and shutil.which("pwsh"), "PowerShell 7 (pwsh) is not on this host")
class GetPs1OnPowerShell7(GetPs1):
    SHELL = "pwsh"


if __name__ == "__main__":
    unittest.main()
