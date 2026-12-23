#!/usr/bin/env python3
"""Runs the installer the way an owner does, in a terminal, with stand-ins for the Kindle's drive,
the browser, Spotify's page and the programs of a Mac or a Linux computer.

usage: test_install.py [scenario...]
"""

import base64
import concurrent.futures
import hashlib
import json
import os
import pathlib
import pty
import re
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import urllib.error
import urllib.parse
import urllib.request

HERE = pathlib.Path(__file__).resolve().parent
KEY, CLIENT = "k3y-" + "A9_z" * 400, "0123456789abcdef" * 2
SERIAL = "G0021A" + "0" * 10
SCRIPT = "Sign in to Spotify.command"
TOOLS = {
    "xdg-open": 'printf "%s\\n" "$1" >> "$ROOT/opened"; [ ! -e "$ROOT/lasting" ] || sleep 60',
    "gio": '[ -e "$ROOT/stuck" ] || mv "$3" "$ROOT/ejected"',
    "diskutil": '[ -e "$ROOT/stuck" ] || mv "$2" "$ROOT/ejected"',
    "ioreg": 'cat "$ROOT/ioreg"',
    "df": 'echo Filesystem; echo "/dev/a disk 9 9 $(cat "$ROOT/free") 9% $3"',
    "curl": 'while [ "$1" != -o ]; do shift; done; cp "$ROOT/download.zip" "$2"',
    "sync": ":",
}


def wait(ready, what, seconds=20):
    end = time.time() + seconds
    while time.time() < end:
        found = ready()
        if found:
            return found
        time.sleep(0.02)
    raise AssertionError(f"waited {seconds} s for {what}")


def make_package(folder, release="1"):
    package = folder / "spindle/package"
    (package / "player").mkdir(parents=True)
    (folder / "documents").mkdir()
    files = {"licences.txt": "MIT", "player/libc.so.6": "library " + release, "port.ko": "add-on",
             "spindle": "program " + release}
    for name, text in files.items():
        (package / name).write_text(text * 1000)
    (package / "SHA256SUMS").write_text("".join(
        f"{hashlib.sha256((package / name).read_bytes()).hexdigest()}  {name}\n" for name in files))
    (folder / "documents/Spindle.sh").write_text(f"#!/bin/sh\n# {release}\n")
    (folder / "spindle/Uninstall Spindle.sh").write_text("#!/bin/sh\n# removes\n")
    (folder / "spindle/setup.txt").write_text("soloist_key =\nclient_id =\n")
    return folder


class Computer:
    """A computer with a Kindle connected. `edit` changes the installer's text before it runs."""

    def __init__(self, root, mac=False):
        self.root, self.mac = root, mac
        self.volumes, bin_folder = root / "media", root / "tools"
        self.kindle, self.ejected = self.volumes / "Kindle", root / "ejected"
        bin_folder.mkdir()
        for name, text in TOOLS.items():
            tool = bin_folder / ("open" if mac and name == "xdg-open" else name)
            tool.write_text(f"#!/bin/sh\nROOT='{root}'\n{text}\n")
            tool.chmod(0o755)
        (root / "free").write_text("400000")
        self.serial(SERIAL)
        self.package = make_package(root / "package")
        self.environment = {**os.environ, "PATH": f"{bin_folder}:/usr/bin:/bin", "LC_ALL": "C.UTF-8"}
        with socket.create_server(("127.0.0.1", 0)) as free:
            self.port = free.getsockname()[1]
        self.process, self.text, self.seen, self.changes = None, "", 0, {}
        self.limit = None

    def serial(self, *serials):
        shutil.rmtree(self.root / "usb", ignore_errors=True)
        blocks = ["+-o Root <class IORegistryEntry>\n", '+-o Mouse {\n "idVendor" = 1133\n "USB Serial Number" = "G0021A1"\n}\n']
        for at, serial in enumerate(serials):
            device = self.root / f"usb/1-{at}"
            device.mkdir(parents=True)
            (device / "idVendor").write_text("1949\n")
            (device / "serial").write_text(serial + "\n")
            blocks.append(f'+-o Kindle {{\n "USB Serial Number" = "{serial}"\n "idVendor" = 6473\n}}\n')
        (self.root / "ioreg").write_text("".join(blocks))

    def plug(self, jailbroken=True):
        for folder in ("documents", "system") + (("libkh",) if jailbroken else ()):
            (self.kindle / folder).mkdir(parents=True)
        (self.kindle / "system/version.txt").write_text("Kindle 5.19.2 (4410 030)\n")
        (self.kindle / "documents/A book.azw3").write_text("a book")
        return self

    def plug_again(self):
        self.ejected.rename(self.kindle)

    def program(self):
        text = (HERE / "install.pl").read_text()
        (self.root / "mounts").write_text(
            "/dev/a / ext4 rw 0 0\n" + "".join(f"/dev/b {str(p).replace(' ', chr(92) + '040')} vfat rw 0 0\n"
                                             for p in self.volumes.glob("*")))
        changes = {
            "my $volumes = '/Volumes';": f"my $volumes = '{self.volumes}';",
            "my $mounts = '/proc/self/mounts';": f"my $mounts = '{self.root}/mounts';",
            "my $usb = '/sys/bus/usb/devices';": f"my $usb = '{self.root}/usb';",
            "my $port = 8898;": f"my $port = {self.port};",
            "$^O eq 'darwin'": str(int(self.mac)),
            "m{^/(run/)?(media|mnt)/}": f"m{{^{self.volumes}/}}",
            **self.changes,
        }
        for old, new in changes.items():
            assert text.count(old) == 1, old
            text = text.replace(old, new)
        path = self.root / "install.pl"
        path.write_text(text)
        return path

    def command(self, *arguments, package=True):
        """The program comes out of a command, as it would from curl."""
        given = ("--package", str(self.package)) if package else ()
        limit = ["prlimit", f"--as={self.limit}"] if self.limit else []
        return [*limit, "sh", "-c", 'file=$1; shift; perl -e "$(cat "$file")" -- "$@"', "sh",
                str(self.program()), *arguments, *given]

    def check(self, **options):
        done = subprocess.run(self.command("--check", **options), env=self.environment, text=True,
                              capture_output=True, stdin=subprocess.DEVNULL, start_new_session=True)
        assert done.returncode == 0 and not done.stderr, done.stdout + done.stderr
        return json.loads(done.stdout)

    def start(self, *arguments, **options):
        (self.root / "opened").unlink(missing_ok=True)
        self.master, terminal = pty.openpty()
        self.terminal = os.ttyname(terminal)
        self.text, self.seen = "", 0
        self.process = subprocess.Popen(
            ["setsid", "-c", *self.command(*arguments, **options)], env=self.environment,
            stdin=terminal, stdout=terminal, stderr=terminal, cwd="/")
        self.held = terminal
        threading.Thread(target=self.read, args=(self.master,), daemon=True).start()
        return self

    def read(self, master):
        while True:
            try:
                self.text += os.read(master, 65536).decode(errors="replace").replace("\r\n", "\n")
            except OSError:
                return

    def sees(self, text, seconds=20):
        """Waits for a text after the last one that was seen."""
        def there():
            at = self.text.find(text, self.seen)
            if at >= 0:
                self.seen = at + len(text)
            return at >= 0
        try:
            wait(there, repr(text), seconds)
        except AssertionError as error:
            raise AssertionError(f"{error}, the terminal says:\n{self.text}") from None
        return self

    def types(self, text):
        os.write(self.master, text.encode())
        return self

    def pastes(self, prompt, text):
        """Pastes only once the prompt is ready, as a person would."""
        self.sees(prompt)
        if prompt == "Key:":
            wait(lambda: not self.echoes(), "a hidden prompt")
        return self.types(text)

    def echoes(self):
        flags = subprocess.run(["stty", "-a", "-F", self.terminal], capture_output=True, text=True).stdout
        return " echo " in flags.replace("\n", " ")

    def ends(self, code=0):
        got = self.process.wait(20)
        time.sleep(0.1)
        # The interrupt key also ends the shell the program was started from.
        assert got == (-signal.SIGINT if code == 130 else code), f"ended with {got}:\n{self.text}"
        assert self.echoes(), "typing stays invisible"
        assert KEY not in self.text and KEY[:40] not in self.text, "the key was shown"
        assert SERIAL not in self.text, "the serial number was shown"
        os.close(self.master)
        os.close(self.held)
        return self.text

    def opened(self, at):
        path = self.root / "opened"
        lines = wait(lambda: path.exists() and len(path.read_text().splitlines()) > at
                     and path.read_text().splitlines(), "the browser")
        return lines[at]

    def page(self, at=2):
        link = self.opened(at)
        parts = urllib.parse.urlsplit(link)
        assert (parts.scheme, parts.netloc, parts.path) == ("https", "accounts.spotify.com", "/authorize"), link
        return dict(urllib.parse.parse_qsl(parts.query, strict_parsing=True))

    def visit(self, path):
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{self.port}{path}", timeout=8) as reply:
                return reply.read().decode()
        except urllib.error.HTTPError as error:
            return error.code

    def agrees(self, query, answer="code=a%2Fcode"):
        return self.visit(f"/callback?{answer}&state={query['state']}")

    def to_the_key(self, usb_c="\n", updates="\n"):
        """Answers what is asked before a first install."""
        self.sees("This copies Spindle")
        if usb_c:
            self.sees("experiment").sees("Turn on USB-C headphones?").types(usb_c)
        if updates:
            self.sees("recommended setup").sees("Turn on updates over Wi-Fi?").types(updates)
        self.sees("Press Return to go on").types("\n")
        return self

    def chooses(self, typed, state="already on it and complete"):
        """Answers what is asked on a Kindle that has Spindle."""
        self.sees(state).sees("Remove Spindle").sees("Return alone is 1").types(typed + "\n")
        return self

    def installs(self, usb_c="\n"):
        """Everything from the first question to the end."""
        self.to_the_key(usb_c).pastes("Key:", KEY + "\n")
        self.pastes("Client ID:", CLIENT + "\n")
        query = self.page()
        assert "Go back to the Terminal" in self.agrees(query)
        self.sees("What is left to do")
        return query

    def files(self, where=None):
        where = where or self.ejected
        return {str(p.relative_to(where)): p.read_text() for p in where.rglob("*") if p.is_file()}

    def is_installed(self, where=None):
        files = self.files(where)
        for name, text in self.files(self.package).items():
            if name != "spindle/setup.txt":
                assert files[name] == text, name
        assert files["documents/A book.azw3"] == "a book"
        assert not [name for name in files if name.endswith(".new") or "/._" in name], files.keys()
        return files

    def close(self):
        if self.process and self.process.poll() is None:
            self.process.kill()
            self.process.wait()


def pair(files):
    return dict(line.split(" = ") for line in files["spindle/sign-in.txt"].splitlines())


def challenge(verifier):
    return base64.urlsafe_b64encode(hashlib.sha256(verifier.encode()).digest()).decode().rstrip("=")


def installs_in_one_go(computer):
    query = computer.plug().start().installs()
    text = computer.ends()
    files = computer.is_installed()
    assert files["spindle/setup.txt"] == f"soloist_key = {KEY}\nclient_id = {CLIENT}\n"
    left = pair(files)
    assert (left["client_id"], left["code"]) == (CLIENT, "a/code")
    assert re.fullmatch(r"[\w-]{43}", left["verifier"]) and left["verifier"] not in text
    assert query["code_challenge"] == challenge(left["verifier"]) and query["client_id"] == CLIENT
    assert query["code_challenge_method"] == "S256" and query["response_type"] == "code"
    assert query["redirect_uri"] == "http://127.0.0.1:8898/callback"
    app = (HERE.parent / "app/src/oauth.rs").read_text()
    scopes = re.search(r'SCOPES: &str = "(.*?)";', app, re.S).group(1)
    assert query["scope"] == re.sub(r"\\\s+", "", scopes)
    opened = (computer.root / "opened").read_text()
    assert opened.startswith("https://developer.spotify.com/dashboard/soloist\nhttps://developer.spotify.com/dashboard/create\n")
    assert left["verifier"] not in opened and KEY not in opened
    assert "tap Spindle in its library now" in text and "On your phone" in text


def installs_on_a_mac(computer):
    computer.mac = True
    computer.start().sees("Connect your Kindle")
    computer.plug().installs()
    computer.ends()
    computer.is_installed()


def a_check_changes_nothing(computer):
    assert computer.check()["next"] == "connect"
    computer.plug()
    before = computer.files(computer.kindle)
    found = computer.check()
    assert found == {
        "package": "ok", "kindle": "connected", "model": "paperwhite 11", "model_tried": True, "firmware": "5.19.2",
        "firmware_tried": True, "jailbreak": "signs found", "free_mb": 390, "missing_mb": 0,
        "spindle": "not installed", "key": "missing", "sign_in": "unknown", "usb_c": "off",
        "wifi_updates": "off", "next": "install",
        "say": "Run the installer in a Terminal.",
    }, found
    assert computer.check(package=False)["package"] == "none"
    (computer.root / "free").write_text("100000")
    found = computer.check()
    assert found["next"] == "free space" and 30 <= found["missing_mb"] <= 33, found
    (computer.root / "free").write_text("400000")
    computer.serial("G0922D" + "0" * 10)
    assert computer.check()["next"] == "stop"
    computer.serial()
    assert computer.check()["model"] == "unknown"
    computer.serial(SERIAL)
    (computer.kindle / "libkh").rmdir()
    assert computer.check()["next"] == "jailbreak"
    assert computer.files(computer.kindle) == before and not (computer.root / "opened").exists()

    (computer.kindle / "libkh").mkdir()
    computer.start().installs()
    computer.ends()
    computer.plug_again()
    found = computer.check()
    assert (found["spindle"], found["key"], found["sign_in"], found["next"]) == \
        ("installed", "waiting", "waiting for the kindle", "open"), found
    folder = computer.kindle / "spindle"
    (folder / "setup.txt").unlink()
    (folder / "sign-in.txt").unlink()
    (folder / SCRIPT).write_text("my $link")
    found = computer.check()
    assert (found["key"], found["sign_in"], found["next"]) == ("used", "asked for", "sign in"), found
    (folder / "package/spindle").write_text("damaged")
    assert computer.check()["spindle"] == "incomplete"
    (computer.volumes / "Kindle 1/documents").mkdir(parents=True)
    (computer.volumes / "Kindle 1/system").mkdir()
    assert computer.check()["next"] == "connect one"


def usb_c_headphones_are_a_choice(computer):
    """Off by default, and only offered where the add-on fits."""
    marker = "spindle/usb-c.txt"
    computer.plug().start().installs()
    text = computer.ends()
    assert marker not in computer.is_installed() and "tried on one Paperwhite" in text
    computer.plug_again()
    computer.start().to_the_key("y\n").sees("still has the key").pastes("Key:", "\n")
    computer.agrees(computer.page(0))
    assert "Plug in your USB-C headphones" in computer.ends()
    assert "delete this file" in computer.is_installed()[marker]
    computer.plug_again()
    assert computer.check()["usb_c"] == "on"
    for name in ("setup.txt", "sign-in.txt"):
        (computer.kindle / "spindle" / name).unlink()
    computer.start().sees("Turn off USB-C headphones").types("3\n")
    computer.ends()
    assert marker not in computer.is_installed()
    computer.plug_again()
    assert computer.check()["usb_c"] == "off"
    computer.start().sees("Turn on USB-C headphones (exp").types("3\n").sees("Turn on USB-C headphones?").types("n\n")
    computer.sees("Return alone is 1").types("3\n").sees("Turn on USB-C headphones?").types("y\n")
    computer.ends()
    assert marker in computer.is_installed()
    computer.plug_again()
    computer.start().chooses("1")
    computer.ends()
    assert marker in computer.is_installed(), "an update turned them off"
    computer.plug_again()
    (computer.kindle / marker).unlink()
    for version in ("5.19.3", "5.19"):
        (computer.kindle / "system/version.txt").write_text(f"Kindle {version} (4410 030)\n")
        assert computer.check()["usb_c"] == "not possible"
        computer.start().sees("only possible on a Paperwhite 11 with software 5.19.2").sees("Return alone is 1").types("3\n")
        computer.sees("Return alone is 1").types("\n")
        assert "experiment" not in computer.ends()
        assert marker not in computer.is_installed()
        computer.plug_again()
    shutil.rmtree(computer.kindle / "spindle")
    computer.start().installs(usb_c="")
    assert "USB-C" not in computer.ends()


def updates_over_wifi_are_a_choice(computer):
    """Off unless the owner says yes, and an update leaves the choice alone."""
    marker = "spindle/wifi-updates.txt"
    computer.plug().start().installs()
    computer.ends()
    assert marker not in computer.is_installed()
    computer.plug_again()
    for name in ("setup.txt", "sign-in.txt"):
        (computer.kindle / "spindle" / name).unlink()
    computer.start().sees("Turn on updates over Wi-Fi").sees("Return alone is 1").types("5\n").sees("Turn on updates over Wi-Fi?").types("\n")
    computer.sees("Return alone is 1").types("5\n").sees("Turn on updates over Wi-Fi?").types("y\n")
    computer.ends()
    assert "delete this file" in computer.is_installed()[marker]
    computer.plug_again()
    assert computer.check()["wifi_updates"] == "on"
    computer.start().chooses("1")
    computer.ends()
    assert marker in computer.is_installed(), "an update turned them off"
    computer.plug_again()
    computer.start().sees("Turn off updates over Wi-Fi").sees("Return alone is 1").types("5\n")
    computer.ends()
    assert marker not in computer.is_installed()
    computer.plug_again()
    shutil.rmtree(computer.kindle / "spindle")
    computer.start().to_the_key(updates="y\n").pastes("Key:", KEY + "\n").pastes("Client ID:", CLIENT + "\n")
    computer.agrees(computer.page())
    computer.ends()
    assert marker in computer.is_installed()


def the_wrong_kindle_is_left_alone(computer):
    computer.plug(jailbroken=False)
    before = computer.files(computer.kindle)
    computer.serial("G0922D" + "0" * 10)
    computer.start().sees("does not support this Kindle model")
    computer.ends(1)
    computer.serial()
    computer.start().sees("Is it a Paperwhite").types("n\n")
    computer.ends(1)
    computer.start().sees("Is it a Paperwhite").types("y\n").sees("SpiderCat").sees("already jailbroken?").types("\n")
    computer.ends(1)
    assert computer.files(computer.kindle) == before
    computer.start().sees("Is it a Paperwhite").types("y\n").sees("already jailbroken?").types("y\n")
    computer.installs()
    computer.ends()
    computer.is_installed()


def an_untried_kindle_needs_a_yes(computer):
    """The same software version as on the Paperwhite 11 must not offer the add-on made for that one."""
    for code, model in (("0T6", "paperwhite 10"), ("3H8", "paperwhite 12")):
        computer.plug()
        before = computer.files(computer.kindle)
        computer.serial("G00" + code + "0" * 10)
        found = computer.check()
        assert (found["model"], found["model_tried"], found["usb_c"], found["next"]) == \
            (model, False, "not possible", "install"), found
        for no in ("\n", "n\n"):
            computer.start().sees(f"This is a {model.capitalize()}").sees("Install it anyway?").types(no)
            computer.ends(1)
        assert computer.files(computer.kindle) == before
        computer.start().sees("Install it anyway?").types("y\n").installs(usb_c="")
        assert "USB-C" not in computer.ends()
        assert "spindle/usb-c.txt" not in computer.is_installed()
        computer.plug_again()
        for name in ("setup.txt", "sign-in.txt"):
            (computer.kindle / "spindle" / name).unlink()
        computer.start().chooses("1")
        assert "Install it anyway?" not in computer.ends(), "an update asked again"
        shutil.rmtree(computer.volumes)
        shutil.rmtree(computer.ejected, ignore_errors=True)
        (computer.root / "opened").unlink(missing_ok=True)


def missing_space_is_named(computer):
    computer.plug()
    (computer.kindle / "filler").write_text("mine")
    before = computer.files(computer.kindle)
    (computer.root / "free").write_text("100000")
    computer.start().sees("MB short of free space").sees("Press Return to check again").types("\n")
    computer.sees("MB short of free space").sees("Press Return to check again")
    assert computer.files(computer.kindle) == before
    (computer.root / "free").write_text("200000")
    computer.types("\n").installs()
    computer.ends()
    assert computer.is_installed()["filler"] == "mine"


FRESH = "sysopen(my $out, $new, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0600);"


def a_kindle_that_fills_up_can_be_finished_later(computer):
    computer.plug()
    (computer.kindle / "spindle/package").mkdir(parents=True)
    computer.changes = {FRESH: FRESH + " open($out, '>', '/dev/full') if $path =~ m{/package/spindle\\z};"}
    computer.start().to_the_key().pastes("Key:", KEY + "\n").pastes("Client ID:", CLIENT + "\n")
    computer.sees("The Kindle is full.")
    computer.ends(1)
    computer.changes = {}
    assert not list(computer.kindle.rglob("*.new")) and not (computer.kindle / "documents/Spindle.sh").exists()
    assert computer.check()["next"] == "install"
    computer.start().to_the_key().sees("still has the key").pastes("Key:", "\n")
    computer.agrees(computer.page(0))
    computer.ends()
    assert KEY in computer.is_installed()["spindle/setup.txt"]


def a_wrong_key_is_noticed(computer):
    computer.plug().start().to_the_key()
    for odd in ("", "short", "https://developer.spotify.com/dashboard/soloist", "curl -fsSL https://example.com/x",
                "schl\u00fcssel" * 5, "a" * 5000):
        computer.pastes("Key:", odd + "\n").sees("does not look like the key")
    computer.pastes("Key:", f"\x1b[200~ {KEY} \x1b[201~\n").sees(f"received {len(KEY)} characters")
    for odd in ("", "no", "a b c d e f g h i", "https://developer.spotify.com/dashboard"):
        computer.pastes("Client ID:", odd + "\n").sees("does not look like a Client ID")
    computer.pastes("Client ID:", CLIENT + "\n")
    computer.agrees(computer.page())
    computer.ends()
    computer.is_installed()

    # Spotify's player on the Kindle did not accept it.
    computer.plug_again()
    computer.start().to_the_key().sees("not accepted").pastes("Key:", KEY[::-1] + "\n")
    computer.agrees(computer.page(0))
    computer.ends()
    assert f"soloist_key = {KEY[::-1]}\nclient_id = {CLIENT}\n" == computer.is_installed()["spindle/setup.txt"]


def signing_in_is_optional(computer):
    computer.plug().start().to_the_key().pastes("Key:", KEY + "\n").pastes("Client ID:", CLIENT + "\n")
    assert "not signed in" in computer.agrees(computer.page(), "error=access_denied")
    computer.sees("You are not signed in").types("\n")
    assert "not signed in" in computer.agrees(computer.page(3), "code=a%0Ab")
    computer.sees("You are not signed in").types("s\n")
    computer.ends()
    files = computer.is_installed()
    assert "spindle/sign-in.txt" not in files and KEY in files["spindle/setup.txt"]


def only_spotifys_answer_counts(computer):
    computer.plug().start().to_the_key().pastes("Key:", KEY + "\n").pastes("Client ID:", CLIENT + "\n")
    computer.page()
    silent = wait(lambda: connected(computer.port), "the installer")
    assert computer.visit("/favicon.ico") == 404
    assert computer.visit("/callback?code=stolen&state=wrong") == 404
    assert computer.visit("/callback?code=stolen") == 404
    computer.types("\n")
    again = computer.page(3)
    assert again["state"] != computer.page()["state"]
    assert computer.agrees(computer.page()) == 404, "the answer to an old page was taken"
    computer.types("c\n").pastes("Client ID:", CLIENT[::-1] + "\n")
    query = computer.page(5)
    assert query["client_id"] == CLIENT[::-1]
    computer.agrees(query)
    computer.ends()
    silent.close()
    files = computer.is_installed()
    assert pair(files)["client_id"] == CLIENT[::-1] and CLIENT[::-1] in files["spindle/setup.txt"]


def connected(port):
    try:
        return socket.create_connection(("127.0.0.1", port))
    except OSError:
        return None


def a_port_in_use_is_explained(computer):
    with socket.create_server(("127.0.0.1", computer.port)):
        computer.plug().start().to_the_key().pastes("Key:", KEY + "\n").pastes("Client ID:", CLIENT + "\n")
        computer.sees("Another program on this computer uses port").sees("Press Return to try again")
    computer.types("\n")
    computer.agrees(computer.page())
    computer.ends()
    computer.is_installed()


def used_by_the_kindle(computer):
    """What the drive looks like once Spindle has taken the key and the sign-in."""
    computer.plug().start().installs()
    computer.ends()
    computer.plug_again()
    for name in ("setup.txt", "sign-in.txt"):
        (computer.kindle / "spindle" / name).unlink()


def a_second_run_updates_and_repairs(computer):
    used_by_the_kindle(computer)
    (computer.root / "free").write_text("9000")
    kept = computer.kindle / "spindle/package/licences.txt"
    before = kept.stat().st_ino
    computer.start().chooses("").sees("What is left to do")
    text = computer.ends()
    assert "Copying" not in text and "Key:" not in text and "On your phone" not in text, text
    computer.plug_again()
    shutil.rmtree(computer.package)
    make_package(computer.package, "2")
    assert computer.check()["spindle"] == "another version"
    computer.start().chooses("1", "Another version").sees("What is left to do")
    computer.ends()
    files = computer.is_installed()
    assert (computer.ejected / "spindle/package/licences.txt").stat().st_ino == before
    assert not {"spindle/setup.txt", "spindle/sign-in.txt"} & set(files)
    computer.plug_again()
    (computer.kindle / "spindle/package/player/libc.so.6").write_text("damaged")
    (computer.kindle / "documents/Spindle.sh").unlink()
    assert computer.check()["next"] == "install"
    computer.start().chooses("1", "is incomplete")
    computer.ends()
    computer.is_installed()


def an_empty_setup_file_is_asked_about(computer):
    """Copying the folders by hand brings the empty setup file back."""
    used_by_the_kindle(computer)
    empty = computer.kindle / "spindle/setup.txt"
    empty.write_text((computer.package / "spindle/setup.txt").read_text())
    (computer.root / "free").write_text("9000")
    found = computer.check()
    assert (found["key"], found["missing_mb"], found["next"]) == ("unclear", 0, "open"), found
    computer.start().sees("Has it played music").types("n\n").sees("short of free space")
    computer.types("\x03").ends(130)
    computer.start().sees("Has it played music").types("y\n").chooses("")
    text = computer.ends()
    assert "Key:" not in text and not (computer.ejected / "spindle/setup.txt").exists(), text
    computer.plug_again()
    empty.write_text("soloist_key =\n")
    (computer.kindle / "spindle" / SCRIPT).write_text("my $link")
    assert computer.check()["key"] == "used", "Spindle only asks to sign in once it has the key"
    (computer.kindle / "spindle" / SCRIPT).unlink()
    (computer.root / "free").write_text("400000")
    computer.start().sees("Has it played music").types("n\n").installs()
    computer.ends()
    assert KEY in computer.is_installed()["spindle/setup.txt"]


def a_browser_that_keeps_its_program_running(computer):
    (computer.root / "lasting").touch()
    computer.plug().start().installs()
    computer.ends()
    computer.is_installed()


def kindles_link():
    """As app/src/oauth.rs makes it."""
    scopes = re.search(r'SCOPES: &str = "(.*?)";', (HERE.parent / "app/src/oauth.rs").read_text(), re.S)[1]
    values = {"client_id": CLIENT, "scope": re.sub(r"\\\s+", "", scopes), "response_type": "code",
              "redirect_uri": "http://127.0.0.1:8898/callback", "state": "from-the-Kindle",
              "code_challenge_method": "S256", "code_challenge": "c" * 43}
    return "https://accounts.spotify.com/authorize?" + urllib.parse.urlencode(values, quote_via=urllib.parse.quote)


def the_kindles_own_link_is_used(computer):
    used_by_the_kindle(computer)
    template = (HERE / SCRIPT).read_text()
    link = kindles_link()
    asks = computer.kindle / "spindle" / SCRIPT
    asks.write_text(template.replace("@LINK@", link))
    computer.start().sees(", and sign in").types("\n").sees(f"Client ID is {CLIENT}")
    query = computer.page(0)
    assert query["state"] == "from-the-Kindle"
    computer.agrees(query)
    computer.ends()
    files = computer.is_installed()
    assert files["spindle/sign-in-code.txt"] == "a/code\n" and "spindle/sign-in.txt" not in files

    computer.plug_again()
    for old, new in (
        ("accounts.spotify.com", "evil.example"), ("127.0.0.1%3A8898%2Fcallback", "evil.example"),
        ("user-library-read", "user-library-modify"), ("&response_type=code", "&response_type=token"),
        ("&code_challenge_method=S256", ""), ("&code_challenge=", "&code_challenge=x"),
        ("&state=", "&show_dialog=true&state="), ("&state=", "&client_id=attackers-app&state="),
        ("&state=from-the-Kindle", ""),
    ):
        assert link.count(old) == 1, old
        asks.write_text(template.replace("@LINK@", link.replace(old, new)))
        computer.start().chooses("")
        computer.ends()
        assert not (computer.root / "opened").exists(), f"a page of someone else was opened: {new}"
        computer.plug_again()


def a_new_key_can_be_entered(computer):
    used_by_the_kindle(computer)
    computer.start().chooses("4").pastes("Key:", KEY + "\n").sees("What is left to do")
    text = computer.ends()
    assert "Client ID" not in text and not [page for page in
        (computer.root / "opened").read_text().splitlines() if "authorize" in page], text
    files = computer.is_installed()
    assert files["spindle/setup.txt"] == f"soloist_key = {KEY}\n"


def the_app_behind_the_kindles_link_can_be_replaced(computer):
    """The owner has deleted the Spotify app that Spindle knows. The cable comes out on the way,
    and stays out until the code is too old."""
    used_by_the_kindle(computer)
    computer.changes = {"my $code_lasts = 8 * 60;": "my $code_lasts = -1;"}
    asks = computer.kindle / "spindle" / SCRIPT
    asks.write_text((HERE / SCRIPT).read_text().replace("@LINK@", kindles_link()))
    computer.start().chooses("").sees(f"Client ID is {CLIENT}").sees("anyway")
    computer.page(0)
    computer.types("c\n").sees("deleted the app").pastes("Client ID:", CLIENT[::-1] + "\n")
    query = computer.page(2)
    assert query["client_id"] == CLIENT[::-1] and query["code_challenge"] != "c" * 43
    away = computer.root / "away"
    computer.kindle.rename(away)
    computer.agrees(query)
    computer.sees("disconnected")
    away.rename(computer.kindle)
    query = computer.page(3)
    assert query["client_id"] == CLIENT[::-1], "the old app came back"
    computer.agrees(query)
    computer.ends()
    files = computer.is_installed()
    made = pair(files)
    assert made["client_id"] == CLIENT[::-1] and challenge(made["verifier"]) == query["code_challenge"]
    assert "spindle/sign-in-code.txt" not in files and "spindle/setup.txt" not in files


STEP = """
my $steps = 0;
sub step {
    return if ++$steps != %d;
    rename '%s', '%s' or die "cannot unplug";
}
"""


def the_cable_may_come_out_at_any_step(computer):
    computer.changes = {
        "    my $new = \"$path.new\";\n": "    step();\n    my $new = \"$path.new\";\n",
        "    $done &&= rename($new, $path)": "    step();\n    $done &&= rename($new, $path)",
        "    whole(\"$seen->{drive}/spindle/package\") &&": "    step();\n    whole(\"$seen->{drive}/spindle/package\") &&",
        "    system('sync');\n": "    step();\n    system('sync');\n",
        "my %paperwhite_11": "",
    }
    at = 1
    while True:
        shutil.rmtree(computer.volumes, ignore_errors=True)
        shutil.rmtree(computer.ejected, ignore_errors=True)
        away = computer.root / "away"
        computer.changes["my %paperwhite_11"] = STEP % (at, computer.kindle, away) + "my %paperwhite_11"
        computer.plug().start().to_the_key().pastes("Key:", KEY + "\n").pastes("Client ID:", CLIENT + "\n")
        agreed = False
        while computer.process.poll() is None:
            if away.exists():
                torn = [p for p in away.rglob("*.new")]
                for path in torn:
                    os.truncate(path, path.stat().st_size // 2)
                computer.sees("disconnected")
                away.rename(computer.kindle)
            opened = computer.root / "opened"
            if not agreed and opened.exists() and len(opened.read_text().splitlines()) == 3:
                agreed = "Go back" in computer.agrees(computer.page())
            time.sleep(0.02)
        text = computer.ends()
        assert text.count("Key:") == text.count("Client ID:") == 1, f"step {at}: asked again\n{text}"
        files = computer.is_installed()
        assert KEY in files["spindle/setup.txt"] and pair(files)["code"] == "a/code", f"step {at}"
        if "disconnected" not in text and at > 15:
            break
        at += 1


def a_download_is_checked(computer):
    computer.start(package=False).sees("no public download")
    computer.ends(1)
    computer.plug()
    archive = shutil.make_archive(str(computer.root / "download"), "zip", computer.package)
    sum_of = hashlib.sha256(pathlib.Path(archive).read_bytes()).hexdigest()
    computer.changes = {"my $address = '';": "my $address = 'https://example.com/spindle-kindle.zip';",
                        "my $checksum = '';": f"my $checksum = '{sum_of}';"}
    assert computer.check(package=False)["package"] == "ok"
    computer.start(package=False).installs()
    computer.ends()
    computer.is_installed()
    with open(archive, "ab") as file:
        file.write(b"x")
    computer.start(package=False).sees("not the file it should be")
    computer.ends(1)
    computer.changes = {}
    (computer.package / "spindle/package/spindle").write_text("damaged")
    computer.start().sees("is damaged")
    computer.ends(1)


def signing_in_again(computer):
    used_by_the_kindle(computer)
    computer.start().chooses("2").sees("not of another one").pastes("Client ID:", CLIENT + "\n")
    query = computer.page(1)
    assert query["client_id"] == CLIENT
    computer.types("c\n").pastes("Client ID:", CLIENT[::-1] + "\n")
    query = computer.page(3)
    computer.agrees(query)
    text = computer.ends()
    files = computer.is_installed()
    assert "Key:" not in text and "spindle/setup.txt" not in files, text
    assert pair(files)["client_id"] == query["client_id"] == CLIENT[::-1]
    assert (computer.root / "opened").read_text().startswith("https://developer.spotify.com/dashboard\n")


def links_on_the_drive_are_not_followed(computer):
    """A drive that only looks like a Kindle must not reach the owner's own files."""
    mine = computer.root / "mine"
    mine.mkdir()
    for name in ("config", "notes", "private"):
        (mine / name).write_text(f"my {name}")
    spindle = computer.kindle / "spindle"
    for link, target in {
        "spindle": mine, "documents/Spindle.sh": mine / "notes", "spindle/setup.txt": mine / "config",
        "spindle/package": mine, "spindle/usb-c.txt": mine / "new", "spindle/sign-in.txt": mine / "private",
        "spindle/Uninstall Spindle.sh": mine / "private",
    }.items():
        shutil.rmtree(computer.volumes, ignore_errors=True)
        computer.plug()
        if link != "spindle":
            spindle.mkdir()
        (computer.kindle / link).symlink_to(target)
        if link not in ("spindle/usb-c.txt", "spindle/sign-in.txt"):
            computer.start(*["--remove"] if "Uninstall" in link else [])
        else:
            computer.start().to_the_key("y\n").pastes("Key:", KEY + "\n").pastes("Client ID:", CLIENT + "\n")
            if "sign-in" in link:
                computer.agrees(computer.page())
        computer.sees("is a link to another place")
        computer.ends(1)
    # What is left of a copy that was interrupted is replaced, not followed.
    shutil.rmtree(computer.volumes)
    computer.plug()
    spindle.mkdir()
    (spindle / "sign-in.txt.new").symlink_to(mine / "config")
    (computer.kindle / "documents/Spindle.sh.new").symlink_to(mine / "notes")
    computer.start().to_the_key().sees("sign-in.txt.new is a link")
    computer.ends(1)
    (spindle / "sign-in.txt.new").unlink()
    computer.start().installs()
    computer.ends()
    computer.is_installed()
    assert computer.files(mine) == {name: f"my {name}" for name in ("config", "notes", "private")}


def silent_visitors_do_not_hold_up_the_sign_in(computer):
    computer.plug().start().to_the_key().pastes("Key:", KEY + "\n").pastes("Client ID:", CLIENT + "\n")
    query = computer.page()
    silent = [wait(lambda: connected(computer.port), "the installer") for _ in range(60)]
    began = time.time()
    assert "Go back" in computer.agrees(query)
    assert time.time() - began < 1, "silent visitors were waited for"
    computer.ends()
    for visitor in silent:
        visitor.close()


def another_kindle_is_never_written_to(computer):
    """The owner has agreed to one Kindle, and then connects another one."""
    away, other = computer.root / "away", "G00999" + "0" * 10

    def swaps(prompt, serial=other):
        computer.sees(prompt)
        if prompt == "Key:":
            wait(lambda: not computer.echoes(), "a hidden prompt")
        computer.kindle.rename(away)
        computer.serial(serial) if serial else computer.serial()
        computer.plug()
        return computer.files(computer.kindle)

    def refuses(before):
        computer.sees("another Kindle than before")
        computer.ends(1)
        assert computer.files(computer.kindle) == before, "it was written to"
        shutil.rmtree(computer.kindle)
        away.rename(computer.kindle)
        computer.serial(SERIAL)

    computer.plug().start().to_the_key()
    before = swaps("Key:")
    computer.types(KEY + "\n").pastes("Client ID:", CLIENT + "\n")
    refuses(before)
    computer.start().sees("This copies").types("\n").sees("recommended setup").types("\n")
    before = swaps("Press Return to go on")
    computer.types("\n")
    refuses(before)
    computer.start().to_the_key().pastes("Key:", KEY + "\n").pastes("Client ID:", CLIENT + "\n")
    query = computer.page()
    before = swaps("Sign in later", None)
    computer.agrees(query)
    refuses(before)
    computer.start().to_the_key().sees("press Return")
    before = swaps("Key:")
    computer.types("\n")
    refuses(before)
    computer.start("--remove", package=False)
    before = swaps("Go on?")
    computer.types("y\n")
    refuses(before)


def huge_files_on_the_drive_do_no_harm(computer):
    computer.plug()
    (computer.kindle / "spindle").mkdir()
    for name in ("setup.txt", "setup.txt.new", SCRIPT):
        with open(computer.kindle / "spindle" / name, "wb") as file:
            file.truncate(1 << 30)
    computer.limit = 400 << 20
    assert computer.check()["next"] == "install"
    computer.start().installs()
    computer.ends()


def removing_is_prepared(computer):
    computer.plug().start().installs()
    computer.ends()
    computer.plug_again()
    (computer.kindle / "spindle/sign-in.txt.new").write_text("half")
    before = computer.files(computer.kindle)
    computer.start("--remove", package=False).sees("Go on?").types("\n")
    computer.ends(1)
    assert computer.files(computer.kindle) == before
    computer.start("--remove", package=False).sees("Go on?").types("y\n").sees("tap Uninstall Spindle")
    computer.ends()
    files = computer.files()
    assert files["documents/Uninstall Spindle.sh"] == files["spindle/Uninstall Spindle.sh"]
    assert not {"spindle/setup.txt", "spindle/sign-in.txt", "spindle/sign-in.txt.new"} & set(files)
    computer.plug_again()
    (computer.kindle / "documents/Uninstall Spindle.sh").unlink()
    (computer.root / "free").write_text("0")
    computer.start().chooses("6").sees("Go on?").types("y\n").sees("tap Uninstall Spindle")
    computer.ends()
    assert "documents/Uninstall Spindle.sh" in computer.files()


def stopping_leaves_a_usable_terminal(computer):
    computer.plug().start().to_the_key().sees("Key:")
    wait(lambda: not computer.echoes(), "a hidden prompt")
    computer.types("half a key\x03").sees("Stopped.")
    computer.ends(130)
    assert "spindle" not in [p.name for p in computer.kindle.iterdir()]


def without_a_terminal_it_says_so(computer):
    computer.plug()
    done = subprocess.run(computer.command(), env=computer.environment, capture_output=True, text=True,
                          stdin=subprocess.DEVNULL, start_new_session=True, timeout=10)
    assert done.returncode == 2 and "--check" in done.stdout, done
    done = subprocess.run(computer.command("--nonsense"), env=computer.environment, capture_output=True)
    assert done.returncode == 2 and b"usage" in done.stdout


def a_drive_that_may_not_be_read_is_explained(computer):
    computer.mac = True
    computer.plug()
    for folder in (computer.kindle / "documents", computer.kindle):
        folder.chmod(0)
        try:
            assert computer.check()["next"] == "allow access"
            computer.start().sees("Removable Volumes")
            computer.ends(1)
        finally:
            folder.chmod(0o755)


def a_busy_kindle_is_ejected_by_hand(computer):
    (computer.root / "stuck").touch()
    computer.plug().start().to_the_key().pastes("Key:", KEY + "\n").pastes("Client ID:", CLIENT + "\n")
    computer.agrees(computer.page())
    computer.sees("Eject the Kindle yourself")
    computer.kindle.rename(computer.ejected)
    computer.sees("What is left to do")
    computer.ends()


def both_sign_ins_listen_the_same_way(computer):
    texts = [(HERE / name).read_text() for name in ("install.pl", SCRIPT)]
    for name in ("request", "answer", "reply"):
        first, second = (re.search(rf"^sub {name} {{.*?^}}", text, re.S | re.M).group() for text in texts)
        assert first == second, name


def main():
    # A shell that starts this in the background has Control-C ignored, also for the installer.
    signal.signal(signal.SIGINT, signal.default_int_handler)
    scenarios = [
        value for value in list(globals().values())
        if getattr(value, "__code__", None) and value.__code__.co_varnames[:1] == ("computer",)
        and value is not used_by_the_kindle and (not sys.argv[1:] or value.__name__ in sys.argv[1:])
    ]

    def run(scenario):
        root = pathlib.Path(tempfile.mkdtemp(prefix="spindle-install-"))
        computer = Computer(root, mac="mac" in scenario.__name__)
        try:
            scenario(computer)
            print(f"ok    {scenario.__name__}", flush=True)
            shutil.rmtree(root)
            return True
        except Exception:
            print(f"FAIL  {scenario.__name__}, files in {root}\n{traceback.format_exc()}", flush=True)
            return False
        finally:
            computer.close()

    with concurrent.futures.ThreadPoolExecutor(12) as pool:
        results = list(pool.map(run, scenarios))
    print(f"{sum(results)} of {len(results)} scenarios passed")
    sys.exit(0 if results and all(results) else 1)


if __name__ == "__main__":
    main()
