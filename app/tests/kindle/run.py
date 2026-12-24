#!/usr/bin/env python3
"""Runs Spindle on a stand-in Kindle and checks what it promises to do when things go wrong.

usage: run.py <spindle program> [scenario...]
"""

import base64
import concurrent.futures
import fcntl
import hashlib
import http.server
import json
import os
import pathlib
import random
import re
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import traceback
import urllib.error
import urllib.parse
import urllib.request
import zipfile
import zlib

HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent.parent.parent / "kindle"))
import test_install  # noqa: E402
from panel import TITLE, TRANSIENT, Screen  # noqa: E402
from port import KERNEL, Port  # noqa: E402
PROGRAM = pathlib.Path(sys.argv[1]).resolve()
# Places are given for a Paperwhite 11. Other screens are SPINDLE_TEST_SIZE, such as 1072x1448.
SIZE = tuple(map(int, os.environ.get("SPINDLE_TEST_SIZE", "1236x1648").split("x")))
SCALE = SIZE[0] / 1236
TOOLS = ["lipc-get-prop", "lipc-set-prop", "lipc-wait-event", "iptables", "gst-launch-0.10",
         "aplay", "insmod", "rmmod"]
PLAY, NEXT, LOUDER, CLOSE = (618, 1528), (830, 1528), (1112, 1528), (1128, 84)
LIBRARY = (200, 84)
# The Kindle has about 90 MB left for everything that is not its own. The emulator adds about 25 MB.
MOST_MEMORY = 65 if PROGRAM.read_bytes()[:2] == b"#!" else 40
# How the kernel gives a time to a program, which is part of every press of a button.
LONG = "i" if PROGRAM.read_bytes()[:2] == b"#!" else "q"
SCRIPT, CODE = "Sign in to Spotify.command", "sign-in-code.txt"
PAIR, VERIFIER = "sign-in.txt", "v" * 43
REDIRECT = "http://127.0.0.1:8898/callback"


class Spotify(http.server.BaseHTTPRequestHandler):
    """Answers for every Spotify address."""

    def log_message(self, *_):
        pass

    def reply(self, status, body=b"", headers=()):
        data = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        for name, value in headers:
            self.send_header(name, value)
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def handle_any(self):
        kindle = self.server.kindle
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0)).decode()
        host, path = self.headers["Host"], urllib.parse.urlsplit(self.path)
        kindle.requests.append((self.command, host, self.path, body))
        if "/v1/playlists/" in path.path:
            time.sleep(kindle.library_delay)
        if kindle.api_status != 200 and host == "api.spotify.com":
            return self.reply(kindle.api_status)
        if host == "accounts.spotify.com":
            if kindle.accounts_status != 200:
                return self.reply(kindle.accounts_status)
            time.sleep(kindle.accounts_delay)
            form = dict(urllib.parse.parse_qsl(body))
            if form["grant_type"] == "authorization_code":
                digest = hashlib.sha256(form["code_verifier"].encode()).digest()
                proof = base64.urlsafe_b64encode(digest).decode().rstrip("=")
                answer = (form["code"], proof, form["redirect_uri"], form["client_id"])
                if answer != (kindle.code, kindle.challenge, REDIRECT, kindle.client):
                    return self.reply(400, {"error": "invalid_grant"})
                kindle.challenge = None
            elif form["refresh_token"] != "refresh-1":
                return self.reply(400, {"error": "invalid_grant"})
            return self.reply(200, {
                "access_token": "access-1", "refresh_token": "refresh-1", "expires_in": 3600,
            })
        if host == "i.scdn.co":
            return self.reply(200, (HERE.parent / "baseline.jpg").read_bytes())
        if host in ("github.com", "assets.githubusercontent.com"):
            return self.release(host, path.path)
        if host == "soloist-builds.spotifycdn.com":
            return self.reply(200, kindle.archive)
        if host != "api.spotify.com" or self.headers["Authorization"] != "Bearer access-1":
            return self.reply(401)
        if path.path == "/v1/me/playlists":
            names = ["Morning pages", "Reading", "Long drive", "Piano"]
            return self.reply(200, {"next": None, "items": [
                {"uri": f"spotify:playlist:{i}", "name": name, "items": {"total": 12 + i}}
                for i, name in enumerate(names)
            ]})
        if path.path.startswith("/v1/playlists/"):
            return self.reply(200, {"next": None, "items": [
                {"item": {
                    "uri": f"spotify:track:{i}", "name": f"Song {i}", "duration_ms": 200000,
                    "artists": [{"name": "Marlow"}],
                }} for i in range(kindle.songs)
            ]})
        if path.path == "/v1/me/player/devices":
            return self.reply(200, {"devices": kindle.devices})
        if path.path == "/v1/me/player/play" and kindle.free_account:
            return self.reply(403, {"error": {"status": 403, "reason": "PREMIUM_REQUIRED"}})
        if path.path == "/v1/me/player/play":
            return self.reply(204)
        self.reply(404)

    def release(self, host, path):
        """GitHub passes a download on twice: to the newest version, and to its storage."""
        kindle, name = self.server.kindle, path.split("/")[-1]
        latest = "/otmanesabir/spindle/releases/latest/download/"
        here = f"/otmanesabir/spindle/releases/download/v{kindle.version}/"
        file = {"update.txt": kindle.offer, "spindle-kindle.zip": kindle.archive}.get(name)
        if not file:
            return self.reply(404)
        if host == "assets.githubusercontent.com":
            kindle.while_sending()
            self.send_response(200)
            self.send_header("Content-Length", str(len(file)))
            self.end_headers()
            return self.wfile.write(file[:len(file) // 2] if kindle.cut and ".zip" in name else file)
        assert path in (latest + "update.txt", here + name), path
        onward = f"https://github.com{here}{name}" if path.startswith(latest) else kindle.storage + name
        self.reply(302, headers=[("Location", onward)])

    do_GET = do_POST = do_PUT = handle_any


class Kindle:
    def __init__(self, signed_in=True, **files):
        read, write = os.pipe()
        screen = f"{SIZE[0]}x{SIZE[1]}x8"
        # Two that start at the same moment can take each other's address.
        with open(pathlib.Path(tempfile.gettempdir()) / "spindle-screens", "w") as one_at_a_time:
            fcntl.flock(one_at_a_time, fcntl.LOCK_EX)
            self.screen = subprocess.Popen(
                # Like the Kindle's, it does not start afresh when a program ends.
                ["Xvfb", "-noreset", "-displayfd", str(write), "-screen", "0", screen, "-cc", "0",
                 "-nolisten", "tcp"], pass_fds=[write], stderr=subprocess.DEVNULL,
            )
            os.close(write)
            with os.fdopen(read) as number:
                self.display = ":" + number.readline().strip()
        self.root = pathlib.Path(tempfile.mkdtemp(prefix="spindle-"))
        self.state, self.home, self.drive = (self.root / n for n in ("state", "home", "drive"))
        self.player, bin_folder = self.home / "player", self.root / "bin"
        for folder in (self.state, self.home, self.drive, self.player, bin_folder):
            folder.mkdir(exist_ok=True)
        self.home.chmod(0o700)
        for tool in TOOLS:
            (bin_folder / tool).symlink_to(HERE / "device.py")
        shutil.copy(HERE / "soloist.py", self.player / "soloist")
        defaults = {
            "BTstate": "1", "audioOutputConnected": "1", "battLevel": "80", "isCharging": "0",
        }
        for name, value in {**defaults, **files}.items():
            self.set(name, value)
        if signed_in:
            self.save_account("refresh-1")
            (self.home / "key-stored").touch()
        self.requests, self.devices, self.api_status = [], [], 200
        self.free_account, self.accounts_status, self.accounts_delay = False, 200, 0
        self.archive, self.challenge, self.process, self.memory = b"", None, None, 0
        self.port, self.songs = None, 9
        self.version, self.offer, self.cut, self.while_sending = "9.0.0", b"", False, lambda: None
        self.storage = "https://assets.githubusercontent.com/"
        self.code, self.client, self.library_delay = "good-code", "client-1", 0
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Spotify)
        self.server.kindle = self
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.environment = {
            **os.environ, "PATH": f"{bin_folder}:{os.environ['PATH']}", "DISPLAY": self.display,
            "FAKE_KINDLE": str(self.state), "SPINDLE_HOME": str(self.home),
            "SPINDLE_DRIVE": str(self.drive), "SPINDLE_PROGRAM": str(self.player),
            "SPINDLE_TEST_SERVER": f"127.0.0.1:{self.server.server_port}",
            "SPINDLE_TEST_OFFLINE": str(self.state / "offline"),
            "SPINDLE_TEST_ROOT": str(self.root / "system"),
        }

    def save_account(self, refresh):
        account = {"client": "client-1", "refresh": refresh}
        (self.home / "account.json").write_text(json.dumps(account))

    def set(self, name, value=""):
        (self.state / name).write_text(value)

    def event(self, name):
        with open(self.state / f"event-{name}", "a") as events:
            events.write("1\n")

    def push(self, **message):
        with open(self.state / "push", "a") as pushes:
            pushes.write(json.dumps(message) + "\n")

    def connect(self):
        """Plugs the Kindle into a computer, which gets the drive."""
        self.event("userstoreIsLikelyToUnMount")
        time.sleep(0.5)

    def eject(self):
        self.event("userstoreAvailable")

    def output(self, number):
        """0 is nothing, 1 is Bluetooth and 2 is USB-C, as in the Kindle's own service."""
        self.set("audioOutputConnected", str(number))
        self.event("audioOutputChanged")

    def lines(self, name):
        path = self.state / name
        return path.read_text().splitlines() if path.exists() else []

    def commands(self):
        return [json.loads(line)["command"] for line in self.lines("commands")]

    def sound(self):
        path = self.state / "sound"
        return path.stat().st_size if path.exists() else 0

    def start(self):
        self.process = subprocess.Popen(
            [PROGRAM, "run"], env=self.environment, stderr=open(self.root / "errors", "a")
        )
        threading.Thread(target=self.watch_memory, args=[self.process.pid], daemon=True).start()
        return self

    def watch_memory(self, pid):
        """Keeps the most memory Spindle has used, in megabytes."""
        while True:
            try:
                status = pathlib.Path(f"/proc/{pid}/status").read_text()
            except (FileNotFoundError, ProcessLookupError):
                return
            if not (most := re.search(r"\nVmHWM:\s+(\d+)", status)):
                return
            self.memory = max(self.memory, int(most[1]) // 1024)
            time.sleep(0.2)

    def tap(self, place):
        x, y = on_screen(*place)
        subprocess.run(
            ["xdotool", "mousemove", str(x), str(y), "click", "1"],
            env=self.environment, check=True,
        )

    def picture(self, *area):
        """The screen, or a part of it, as grey values."""
        (left, top), (width, height) = (0, 0), SIZE
        if area:
            left, top = on_screen(*area[:2])
            width, height = (max(1, round(length * SCALE)) for length in area[2:])
        dump = subprocess.run(
            ["xwd", "-silent", "-root", "-display", self.display], capture_output=True, check=True
        ).stdout
        field = lambda index: int.from_bytes(dump[index * 4:index * 4 + 4], "big")
        assert (field(4), field(5), field(11)) == (*SIZE, 8), "an unexpected screen format"
        start, line = field(0) + field(19) * 12, field(12)
        rows = (start + y * line + left for y in range(top, top + height))
        return b"".join(dump[row:row + width] for row in rows)

    def press_button(self):
        """Presses the black button of a message, wherever the text above has pushed it."""
        def find():
            strip, wide = self.picture(95, 500, 60, 1100), round(60 * SCALE)
            rows = [strip[at:at + wide] for at in range(0, len(strip), wide)]
            return next((500 + y / SCALE for y, row in enumerate(rows) if not any(row)), None)

        x, y = round(200 * SCALE), round((wait(find, "a button") + 60) * SCALE)
        subprocess.run(["xdotool", "mousemove", str(x), str(y), "click", "1"],
                       env=self.environment, check=True)

    def screenshot(self, name):
        folder = pathlib.Path("target/screens")
        folder.mkdir(parents=True, exist_ok=True)
        (width, height), pixels = SIZE, self.picture()
        rows = b"".join(b"\0" + pixels[y * width:(y + 1) * width] for y in range(height))
        chunk = lambda kind, data: (
            struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
        )
        (folder / f"{name}.png").write_bytes(
            b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows, 6)) + chunk(b"IEND", b"")
        )

    def stop(self, how=signal.SIGTERM):
        self.process.send_signal(how)
        return self.process.wait(10)

    def restore(self):
        return subprocess.run([PROGRAM, "restore"], env=self.environment).returncode

    def close(self):
        if self.process and self.process.poll() is None:
            self.process.kill()
            self.process.wait()
        for pid in self.lines("starts"):
            try:
                os.kill(int(pid), signal.SIGKILL)
            except ProcessLookupError:
                pass
        if self.port:
            self.port.ended.set()
        self.server.shutdown()
        self.screen.terminate()
        self.screen.wait()


class Mac:
    """Opens the sign-in file from the drive, as macOS does: there, every file on such a drive may
    be run. The port is another one, because scenarios run at the same time."""

    def __init__(self, kindle, port=None):
        self.kindle, bin_folder = kindle, kindle.root / "mac"
        with socket.create_server(("127.0.0.1", 0)) as free:
            self.port = port or free.getsockname()[1]
        bin_folder.mkdir(exist_ok=True)
        opened = kindle.state / "opened"
        opened.unlink(missing_ok=True)
        (bin_folder / "open").write_text(f'#!/bin/sh\nprintf %s "$1" > "{opened}.new"\nmv "{opened}.new" "{opened}"\n')
        (bin_folder / "open").chmod(0o755)
        script = kindle.drive / SCRIPT
        text, changed = re.subn(r"LocalPort => \d+", f"LocalPort => {self.port}", script.read_text())
        assert "@LINK@" not in text and changed == 1
        script.write_text(text)
        script.chmod(0o755)
        self.process = subprocess.Popen(
            [script], env={"PATH": f"{bin_folder}:/usr/bin:/bin"}, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, text=True, cwd="/",
        )
        wait(lambda: opened.exists() or self.process.poll() is not None, "the browser")
        self.link = opened.read_text() if opened.exists() else None
        if self.link:
            page = urllib.parse.urlsplit(self.link)
            self.query = dict(urllib.parse.parse_qsl(page.query))
            assert (page.hostname, page.path) == ("accounts.spotify.com", "/authorize")
            assert (self.query["client_id"], self.query["redirect_uri"]) == ("client-1", REDIRECT)
            kindle.challenge = self.query["code_challenge"]

    def visit(self, path):
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{self.port}{path}", timeout=8) as reply:
                return reply.read().decode()
        except urllib.error.HTTPError as error:
            return error.code

    def comes_back(self, answer="code=good-code"):
        """What the browser does once the owner has pressed a button on Spotify's page."""
        return self.visit(f"/callback?{answer}&state={self.query['state']}")

    def ends(self):
        text, _ = self.process.communicate(timeout=10)
        return self.process.returncode, text


def wait(condition, what, limit=10.0):
    end = time.time() + limit
    while time.time() < end:
        if result := condition():
            return result
        time.sleep(0.02)
    raise AssertionError(f"never happened: {what}")


def alive(pid):
    try:
        return pathlib.Path(f"/proc/{pid}/stat").read_text().split(")")[1].split()[0] != "Z"
    except (FileNotFoundError, ProcessLookupError):
        return False


def offered_player(kindle):
    """What Spotify's server hands out."""
    folder = kindle.root / "new"
    folder.mkdir()
    shutil.copy(HERE / "soloist.py", folder / "soloist")
    subprocess.run(["tar", "-czf", kindle.root / "new.tgz", "-C", folder, "soloist"], check=True)
    return (kindle.root / "new.tgz").read_bytes()


def playing(kindle):
    """Starts Spindle and plays from the now-playing screen."""
    kindle.start()
    loads_a_song(kindle)
    kindle.tap(PLAY)
    wait(lambda: kindle.sound() > 100_000, "sound")
    return kindle


def loads_a_song(kindle):
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "library request")
    kindle.push(type="playback_state", is_active=True, status="paused", volume=30, item={
        "uri": "spotify:track:0", "decorations": {
            "identity": {"name": "Paper Lanterns"}, "playback": {"duration_ms": 214000},
            "creators": [{"entity": {"decorations": {"identity": {"name": "Marlow"}}}}]},
    }, position={"position_ms": 0, "timestamp_ms": 0, "speed": 0.0})
    time.sleep(0.4)
    kindle.tap((300, 1560))
    time.sleep(0.3)


def on_screen(x, y):
    """What is at the bottom of the window stays there, whatever its shape."""
    lower = SIZE[1] / SCALE - 1648 if y > 1200 else 0
    return round(x * SCALE), round((y + lower) * SCALE)


def steady(read, seconds=1.0):
    """Whether a value stays the same."""
    before = read()
    time.sleep(seconds)
    return read() == before


def package(folder, version):
    """What a release contains, with a program that says which version it is and then does the usual."""
    files = {
        "documents/Spindle.sh": (HERE.parents[2] / "kindle/Spindle.sh").read_text() + f"# {version}\n",
        "spindle/Uninstall Spindle.sh": "", "spindle/setup.txt": "soloist_key =\nclient_id =\n",
        "spindle/package/player/libversion.so": version,
        "spindle/package/spindle": f"""#!/bin/sh
[ "$1" = version ] && {{ echo {version}; exit; }}
echo {version} "$1" >> "$FAKE_KINDLE/opened"
exec "{PROGRAM}" "$@"
""",
    }
    names = sorted(n.removeprefix("spindle/package/") for n in files if "/package/" in n)
    files["spindle/package/SHA256SUMS"] = "".join(
        f"{hashlib.sha256(files['spindle/package/' + n].encode()).hexdigest()}  {n}\n" for n in names)
    for name, text in files.items():
        (folder / name).parent.mkdir(parents=True, exist_ok=True)
        (folder / name).write_text(text)


def installed(kindle, playing_there=True):
    """Spindle as its installer leaves it, opened with a tap, with a newer version on GitHub."""
    us = kindle.root / "us"
    package(us, "0.0.1")
    (us / "spindle/wifi-updates.txt").touch()
    kindle.drive, kindle.book = us / "spindle", us / "documents/Spindle.sh"
    kindle.environment |= {"SPINDLE_DRIVE": str(kindle.drive), "SPINDLE_USB": str(us)}
    with tempfile.TemporaryDirectory() as new:
        package(pathlib.Path(new), kindle.version)
        archive = kindle.root / "release.zip"
        with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
            for path in sorted(p for p in pathlib.Path(new).rglob("*") if p.is_file()):
                bundle.write(path, path.relative_to(new))
    kindle.archive = archive.read_bytes()
    kindle.offer = f"{kindle.version} {hashlib.sha256(kindle.archive).hexdigest()}\n".encode()
    kindle.tapped = tap_book(kindle)
    if playing_there:
        kindle.start = lambda: None
        playing(kindle)
        kindle.tap(LIBRARY)
        wait(lambda: steady(kindle.picture, 0.5), "the library")


def tap_book(kindle):
    environment = {k: v for k, v in kindle.environment.items() if k != "SPINDLE_PROGRAM"}
    return subprocess.Popen(["dash", "-l", kindle.book], env=environment, start_new_session=True)


def on_the_drive(kindle):
    return {str(p.relative_to(kindle.drive.parent)): p.read_bytes()
            for p in kindle.drive.parent.rglob("*") if p.is_file() and "/cache/" not in str(p)}


UPDATE = (1060, 246)


def ends(kindle):
    subprocess.run([PROGRAM, "stop"], env=kindle.environment, check=True)
    kindle.tapped.wait(15)


def updates_over_wifi(kindle):
    installed(kindle)
    first, kindle.tapped = kindle.tapped, tap_book(kindle)
    time.sleep(1)
    kindle.tap(UPDATE)
    wait(lambda: any("update.txt" in r[2] for r in kindle.requests), "a look for an update")
    time.sleep(0.6)
    kindle.screenshot("live-update")
    before = kindle.sound()
    wait(lambda: kindle.sound() > before + 100_000, "music before the update")
    kindle.press_button()
    wait(lambda: "9.0.0 open" in kindle.lines("opened"), "the new version", 40)
    wait(lambda: len(kindle.lines("starts")) == 2, "its player")
    wait(lambda: set(kindle.picture()) != {0}, "its window")
    assert first.wait(1) == 0, "two of them installed it"
    assert kindle.tapped.poll() is None, "the Kindle would think that Spindle has ended"
    assert kindle.book.read_text().endswith("# 9.0.0\n")
    assert (kindle.home / "player/libversion.so").read_text() == "9.0.0"
    assert not (kindle.drive / "update").exists() and not list(kindle.home.glob("*.zip"))
    assert kindle.lines("opened").count("9.0.0 open") == 1
    hosts = [r[1] for r in kindle.requests if "zip" in r[2]]
    assert hosts == ["github.com", "assets.githubusercontent.com"], hosts
    ends(kindle)


def an_update_that_goes_wrong_changes_nothing(kindle):
    installed(kindle)
    files, good = on_the_drive(kindle), (kindle.offer, kindle.storage)

    def tries(what, button=True):
        asked = len(kindle.requests)
        kindle.tap(UPDATE)
        wait(lambda: any("update.txt" in r[2] for r in kindle.requests[asked:]), "a look")
        time.sleep(0.5)
        if button:
            kindle.press_button()
            wait(lambda: any("zip" in r[2] for r in kindle.requests[asked:]), "a download")
        time.sleep(0.8)
        kindle.screenshot(f"live-update-{what}")
        if not button:
            kindle.tap((250, 735))  # where the button of an offer is
            time.sleep(0.5)
            assert not any("zip" in r[2] for r in kindle.requests[asked:]), f"{what}: it was offered"
        wait(lambda: not list(kindle.home.glob("*.zip")), f"{what}: the download to be deleted")
        wait(lambda: not (kindle.drive / "update").exists(), f"{what}: the staging folder to be deleted")
        assert on_the_drive(kindle) == files, f"{what}: the drive was changed"
        before = kindle.sound()
        wait(lambda: kindle.sound() > before, f"{what}: music")
        kindle.tap((100, 84))
        wait(lambda: steady(kindle.picture, 0.3), "the library")

    kindle.offer = b"9.0.0 " + b"0" * 64
    tries("damaged")
    kindle.offer, kindle.cut = good[0], True
    tries("cut-off")
    kindle.cut = False
    for storage in ("https://evil.example/", "http://assets.githubusercontent.com/"):
        kindle.storage = storage
        tries("elsewhere", button=False)
        assert not any(r[1] == "evil.example" for r in kindle.requests)
    kindle.storage = good[1]
    own = subprocess.run([PROGRAM, "version"], env=kindle.environment, capture_output=True).stdout.strip()
    assert own.count(b".") == 2, own
    for name, offer in (("same", own + b" " + b"0" * 64), ("older", b"0.0.9 " + b"0" * 64),
                        ("nonsense", b"<html>"), ("missing", b"")):
        kindle.offer = offer
        tries(name, button=False)
    kindle.offer = good[0]
    full = kindle.root / "bin/unzip"
    full.write_text('#!/bin/sh\nmkdir -p "$4/spindle/package"\nexit 1\n')
    full.chmod(0o755)
    tries("full")
    full.unlink()
    # It fits, but the new version does not start. The one that worked opens again.
    broken = kindle.root / "broken"
    package(broken, "9.0.0")
    program = broken / "spindle/package/spindle"
    was = hashlib.sha256(program.read_bytes()).hexdigest()
    program.write_text("#!/bin/sh\nexit 1\n")
    sums = broken / "spindle/package/SHA256SUMS"
    sums.write_text(sums.read_text().replace(was, hashlib.sha256(program.read_bytes()).hexdigest()))
    with zipfile.ZipFile(kindle.root / "broken.zip", "w") as bundle:
        for path in filter(pathlib.Path.is_file, broken.rglob("*")):
            bundle.write(path, path.relative_to(broken))
    kindle.archive = (kindle.root / "broken.zip").read_bytes()
    kindle.offer = f"9.0.0 {hashlib.sha256(kindle.archive).hexdigest()}".encode()
    kindle.tap(UPDATE)
    time.sleep(0.8)
    kindle.press_button()
    wait(lambda: kindle.lines("opened").count("0.0.1 open") == 2, "the old version again", 40)
    wait(lambda: len(kindle.lines("starts")) == 2, "its player")
    ends(kindle)


def updates_are_only_offered_to_who_wants_them(kindle):
    installed(kindle)
    switch = kindle.drive / "wifi-updates.txt"

    def asks():
        """Whether the place of the button does anything."""
        before, asked = kindle.picture(), len(kindle.requests)
        kindle.tap(UPDATE)
        time.sleep(1)
        kindle.tap((100, 84))
        wait(lambda: steady(kindle.picture, 0.3), "a quiet screen")
        if kindle.picture() != before:
            kindle.tap(LIBRARY)
            wait(lambda: steady(kindle.picture, 0.3), "the library")
        return any("update.txt" in r[2] for r in kindle.requests[asked:])

    assert asks()
    starts = 1
    for wanted in (False, True):
        kindle.connect()
        switch.touch() if wanted else switch.unlink()
        kindle.eject()
        starts += 1
        wait(lambda: len(kindle.lines("starts")) == starts, "the player again")
        wait(lambda: steady(kindle.picture, 0.5), "a quiet screen")
        kindle.screenshot(f"live-updates-{wanted}")
        assert asks() == wanted
    ends(kindle)


def opens_while_the_last_one_is_tidied_up_after(kindle):
    kindle.home.mkdir(exist_ok=True)
    with open(kindle.home / "lock", "w") as held:
        fcntl.flock(held, fcntl.LOCK_EX)
        opening = subprocess.Popen([PROGRAM, "open"], env=kindle.environment)
        time.sleep(1.5)
        assert opening.poll() is None and not kindle.lines("starts")
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library")
    subprocess.run([PROGRAM, "stop"], env=kindle.environment, check=True)
    assert opening.wait(10) == 0


def a_computer_comes_during_an_update(kindle):
    installed(kindle)
    files = on_the_drive(kindle)
    kindle.tap(UPDATE)
    time.sleep(0.8)

    def connect():
        kindle.while_sending = lambda: None
        kindle.connect()

    kindle.while_sending = connect
    kindle.press_button()
    wait(lambda: any(r[1].startswith("assets") and "zip" in r[2] for r in kindle.requests), "a download")
    wait(lambda: not list(kindle.home.glob("*.zip")) and steady(kindle.picture, 1), "the end of it")
    kindle.screenshot("live-update-computer")
    assert on_the_drive(kindle) == files, "the drive was used while a computer had it"
    assert kindle.lines("opened").count("0.0.1 open") == 1
    kindle.eject()
    wait(lambda: len(kindle.lines("starts")) == 2, "the player again")
    ends(kindle)


def silent(kindle):
    """A pause is heard only after what is already queued has played."""
    wait(lambda: steady(kindle.sound, 0.4), "silence")


# Scenarios


def library_to_music(kindle):
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "library request")
    time.sleep(0.3)
    kindle.screenshot("live-library")
    kindle.tap((600, 480))
    wait(lambda: any("/v1/playlists/" in r[2] for r in kindle.requests), "track request")
    time.sleep(0.3)
    kindle.screenshot("live-tracks")
    kindle.devices = [{"id": "abc", "name": "Spindle", "is_active": True}]
    kindle.tap((600, 570))
    asked = wait(lambda: [r for r in kindle.requests if "/player/play" in r[2]], "play request")[0]
    assert asked[0] == "PUT" and "device_id=abc" in asked[2], asked
    body = json.loads(asked[3])
    assert body["context_uri"].startswith("spotify:playlist:"), body
    assert body["offset"]["uri"].startswith("spotify:track:"), body


def the_library_opens_where_it_was_left(kindle):
    kindle.songs = 40
    kindle.start()
    asked = lambda what: sum(what in r[2] for r in kindle.requests)
    wait(lambda: asked("/me/playlists"), "library request")
    loads_a_song(kindle)
    kindle.tap(LIBRARY)
    kindle.tap((600, 480))
    wait(lambda: asked("/v1/playlists/"), "track request")
    heading, back = (88, 180, 700, 140), (100, 84)
    songs = lambda: kindle.picture(88, 380, 700, 960)
    still = lambda: steady(kindle.picture, 0.5)
    wait(still, "the songs")
    first, name = songs(), kindle.picture(*heading)
    kindle.tap((820, 1426))
    wait(lambda: songs() != first, "the second page")
    wait(still, "a still screen")
    second = songs()
    kindle.screenshot("live-second-page")
    kindle.tap((300, 1560))
    wait(lambda: kindle.picture(*heading) != name, "the song that plays")
    kindle.tap(back)
    wait(lambda: songs() == second, "the same songs again")
    kindle.tap(back)
    wait(lambda: kindle.picture(*heading) != name, "the playlists")
    kindle.tap((600, 480))
    wait(lambda: songs() == second, "the same songs from the list")
    assert asked("/v1/playlists/") == 1, "the songs were loaded again"
    kindle.tap((400, 1426))
    wait(lambda: songs() == first, "the first page")


def buttons_reach_the_player(kindle):
    playing(kindle)
    kindle.tap(NEXT)
    kindle.tap(LOUDER)
    wait(lambda: kindle.commands()[-2:] == ["skip_next", "set_volume"], "next and louder")
    assert json.loads(kindle.lines("commands")[-1])["volume"] == 35
    timeline = lambda: kindle.picture(88, 1370, 1060, 90)
    wait(lambda: steady(timeline, 0.5), "a still screen")
    kindle.screenshot("live-volume")
    shown = timeline()
    wait(lambda: timeline() != shown, "the song's progress again", 6)
    kindle.tap(PLAY)
    wait(lambda: kindle.commands()[-1] == "pause", "pause")
    silent(kindle)
    kindle.screenshot("live-playing")


def tapping_anywhere_is_harmless(kindle):
    playing(kindle)
    kindle.tap(LIBRARY)
    time.sleep(0.4)
    sent = len(kindle.commands())
    kindle.tap((1128, 1575))
    wait(lambda: len(kindle.commands()) > sent, "the bar at the bottom to answer")
    spots, edges = random.Random(7), [
        (x, y) for x in (0, SIZE[0] // 2, SIZE[0] - 1) for y in (0, 260, SIZE[1] - 1)]
    places = [(spots.randrange(SIZE[0]), spots.randrange(SIZE[1])) for _ in range(300)] + edges
    taps = [["mousemove", str(x), str(y), "mousedown", "1", "mouseup", "1",
             "sleep", "0.03"]
            for x, y in places if x < 1000 * SCALE or y > 200 * SCALE]
    subprocess.run(["xdotool", *sum(taps, [])], env=kindle.environment, check=True)
    time.sleep(0.5)
    assert kindle.process.poll() is None, "Spindle ended"


def a_tap_is_answered_quickly(kindle):
    playing(kindle)
    area = (544, 1454, 148, 148)
    before = kindle.picture(*area)
    subprocess.run(["xdotool", "mousemove", *map(str, on_screen(*PLAY)), "mousedown", "1"],
                   env=kindle.environment)
    began = time.time()
    wait(lambda: kindle.picture(*area) != before, "highlight", 2)
    took = time.time() - began
    subprocess.run(["xdotool", "mouseup", "1"], env=kindle.environment)
    assert took < 0.3, took


def headphones_disconnect(kindle):
    playing(kindle)
    kindle.output(0)
    wait(lambda: kindle.commands()[-1] == "pause", "pause")
    silent(kindle)
    kindle.screenshot("live-disconnected")
    sent = len(kindle.commands())
    kindle.output(1)
    assert steady(lambda: len(kindle.commands())), "music restarted by itself"
    kindle.tap(PLAY)
    wait(lambda: len(kindle.commands()) > sent, "play again")


def usb_headphones(kindle):
    """Plugged in from the start: Bluetooth stays off. Unplugging stops the sound service."""
    kindle.set("BTstate", "0")
    kindle.set("audioOutputConnected", "2")
    playing(kindle)
    assert kindle.lines("BTstate") == ["0"], "Bluetooth was switched on for nothing"
    (kindle.state / "audioOutputConnected").unlink()
    kindle.event("StateChanged")
    wait(lambda: kindle.commands()[-1] == "pause", "pause")
    silent(kindle)
    kindle.tap(PLAY)
    wait(lambda: kindle.lines("BTstate") == ["1"], "a way to connect other headphones")
    assert kindle.commands()[-1] == "pause", "music into nothing"
    kindle.output(2)
    assert steady(lambda: len(kindle.commands())), "music restarted by itself"
    kindle.tap(PLAY)
    wait(lambda: kindle.commands()[-1] == "play", "play again")


def with_port(kindle, **options):
    """A Kindle whose owner has turned USB-C headphones on, with nothing connected."""
    kindle.set("audioOutputConnected", "0")
    kindle.port = Port(kindle, long=LONG, **options)
    return kindle.port


def looks(port):
    wait(lambda: port.register("21") == 0x8B, "the port to look for headphones")


def rests(port):
    wait(port.usual, "the port as it was")
    assert steady(lambda: (port.usual(), port.loads), 1.5), "the port was changed again"


def on_the_port(kindle, plug="headphones"):
    port = with_port(kindle)
    port.plug = plug
    kindle.start()
    wait(lambda: "USB-Audio" in port.cards.read_text(), "the headphones")
    kindle.start = lambda: None
    time.sleep(1.2)
    playing(kindle)
    return port


def programs(kindle, name):
    return sum(call.split()[0] == name for call in kindle.lines("calls"))


def usb_c_headphones_play(kindle):
    port = with_port(kindle)
    kindle.start()
    looks(port)
    time.sleep(1.5)
    assert port.loads == 0 and (port.driver / "usb_swc").read_text() == "0b11\n", "changed too much"
    port.plug = "headphones"
    wait(lambda: "USB-Audio" in port.cards.read_text(), "the headphones", 5)
    time.sleep(1.2)
    kindle.start = lambda: None
    playing(kindle)
    call = next(call for call in kindle.lines("calls") if call.startswith("aplay"))
    assert call == "aplay -q -t raw -f S16_LE -D plughw:0,0 -r 44100 -c 2 -B 300000", call
    assert programs(kindle, "gst-launch-0.10") == 0
    kindle.screenshot("live-usb-c")
    kindle.tap(PLAY)
    silent(kindle)
    before = kindle.sound()
    kindle.tap(PLAY)
    wait(lambda: kindle.sound() > before + 50_000, "sound after a pause")
    kindle.stop()
    assert port.usual() and not port.wrong and not (kindle.home / "changes").exists(), port.wrong


def buttons_on_the_headphones(kindle):
    PLAY_PAUSE, UP, DOWN = 164, 115, 114
    port = on_the_port(kindle)
    count = lambda: len(kindle.commands())
    last = lambda: json.loads(kindle.lines("commands")[-1])
    port.button(PLAY_PAUSE, 1)
    wait(lambda: kindle.commands()[-1] == "pause", "pause")
    silent(kindle)
    paused = count()
    port.button(PLAY_PAUSE, 2, 2, 0)
    assert steady(count), "holding the button did more"
    assert count() == paused, "letting go did something"
    port.button(PLAY_PAUSE, 1, 0)
    wait(lambda: kindle.commands()[-1] == "play", "play")
    for code, volume in ((UP, 35), (UP, 40), (DOWN, 35)):
        port.button(code, 1, 0)
        wait(lambda: last().get("volume") == volume, f"volume {volume}")
    kindle.screenshot("live-cord")

    kindle.tap(CLOSE)
    wait(lambda: set(kindle.picture()) == {0}, "the window to go away")
    port.button(UP, 1, 0)
    wait(lambda: last().get("volume") == 40, "louder while reading")
    port.button(PLAY_PAUSE, 1, 0)
    wait(lambda: kindle.commands()[-1] == "pause", "pause while reading")
    port.button(PLAY_PAUSE, 1, 0)
    wait(lambda: kindle.commands()[-1] == "play", "play while reading")
    assert set(kindle.picture()) == {0}, "a button brought the window back"

    port.plug = None
    wait(lambda: kindle.commands()[-1] == "pause", "pause after pulling out")
    looks(port)
    port.plug = "headphones"
    appear(port)
    time.sleep(1.5)
    before = kindle.sound()
    port.button(PLAY_PAUSE, 1, 0)
    wait(lambda: kindle.sound() > before + 50_000, "sound from headphones plugged in again")
    log = (kindle.home / "log.txt").read_text()
    port.button(0x9A, 1, 0)
    wait(lambda: "button 154 is not known" in (kindle.home / "log.txt").read_text(), "a note")
    assert log.count("USB-C: buttons") == 2, log
    assert not port.others_read(), "another input is open"


def usb_c_headphones_are_pulled_out(kindle):
    """Bluetooth headphones connected meanwhile stay silent until the owner presses play."""
    port = on_the_port(kindle)
    kindle.output(1)
    assert not steady(kindle.sound, 0.5) and kindle.commands()[-1] != "pause", "Bluetooth took over"
    time.sleep(6)  # Headphones that go earlier count as some that do not work.
    port.plug = None
    wait(lambda: kindle.commands()[-1] == "pause", "pause", 3)
    silent(kindle)
    rests(port)
    assert programs(kindle, "gst-launch-0.10") == 0, "the sound moved by itself"
    kindle.screenshot("live-usb-c-moved")
    before = kindle.sound()
    kindle.tap(PLAY)
    wait(lambda: kindle.sound() > before + 50_000, "sound over Bluetooth")
    kindle.output(0)
    looks(port)
    port.plug = "headphones"
    wait(lambda: "USB-Audio" in port.cards.read_text(), "the headphones again")
    time.sleep(1.2)
    before, played = kindle.sound(), programs(kindle, "aplay")
    kindle.tap(PLAY)
    wait(lambda: kindle.sound() > before + 50_000, "sound on the port again")
    assert programs(kindle, "aplay") > played and not port.wrong


def appear(port):
    wait(lambda: "USB-Audio" in port.cards.read_text(), "the headphones")


def pulled_out(port, first=None):
    port.plug = first
    wait(lambda: not port.loaded(), "Spindle to notice")
    port.plug = None


def usb_c_headphones_are_pulled_out_at_once(kindle):
    """Nobody has to tap anything before they work again."""
    port = with_port(kindle)
    kindle.start()
    looks(port)
    loads_a_song(kindle)
    # The second time, the sound device is gone before the chip says so.
    for stays, first in ((0, None), (1.5, "silent")):
        port.plug = "headphones"
        appear(port)
        time.sleep(stays)
        pulled_out(port, first)
        looks(port)
    port.plug = "headphones"
    appear(port)
    time.sleep(1.2)
    before = kindle.sound()
    kindle.tap(PLAY)
    wait(lambda: kindle.sound() > before + 50_000, "sound on the port")
    log = (kindle.home / "log.txt").read_text()
    assert "USB-C headphones:" not in log and "USB-C: Powered [08, 05, 28] None, Attached(" in log, log
    assert not port.wrong


def usb_c_headphones_with_a_loose_plug(kindle):
    port = with_port(kindle)
    kindle.start()
    for _ in range(3):
        looks(port)
        port.plug = "headphones"
        appear(port)
        time.sleep(1.5)
        pulled_out(port)
    wait(lambda: "USB-C headphones: Silent" in (kindle.home / "log.txt").read_text(), "an explanation")
    rests(port)
    assert port.loads == 3 and not port.wrong


def a_charger_right_after_the_headphones(kindle):
    """Once it is unplugged, headphones work again without a tap."""
    port = on_the_port(kindle)
    time.sleep(6)
    port.plug = "charger"
    wait(lambda: kindle.commands()[-1] == "pause", "pause", 3)
    rests(port)
    # The Kindle may say so before its driver has noticed.
    kindle.event("notCharging")
    time.sleep(0.8)
    port.plug = None
    looks(port)
    port.plug = "headphones"
    appear(port)


def a_computer_or_charger_gets_the_port(kindle):
    port = with_port(kindle)
    kindle.start()
    for plug in ("computer", "charger", "sink"):
        looks(port)
        port.plug = plug
        rests(port)
        lines = "0b11\n" if plug == "charger" else "0b10\n"
        assert (port.driver / "usb_swc").read_text() == lines, "the computer's lines were cut"
        assert port.loads <= (plug == "sink"), "headphones were seen in it"
        port.plug = None
        wait(lambda: not port.online, "the end of it")
        kindle.event("notCharging")
    looks(port)


def a_computer_right_after_the_headphones(kindle):
    port = on_the_port(kindle)
    port.plug = "computer"
    wait(lambda: kindle.commands()[-1] == "pause", "pause", 3)
    rests(port)
    assert (port.driver / "usb_swc").read_text() == "0b10\n", "the computer's lines were cut"


def headphones_the_kindle_cannot_power(kindle):
    port = with_port(kindle)
    kindle.start()
    looks(port)
    loads_a_song(kindle)
    for number, plug in enumerate(("plain", "silent")):
        port.plug = plug
        wait(lambda: "USB-C headphones: " + ("Unpowered", "Silent")[number]
             in (kindle.home / "log.txt").read_text(), "an explanation", 20)
        rests(port)
        # The Kindle's own services notice that something has changed.
        kindle.output(0)
        kindle.event("notCharging")
        rests(port)
        assert port.loads == number, "tried more than once"
        kindle.screenshot(f"live-usb-c-{plug}")
        port.plug = None
        kindle.tap(PLAY)
        looks(port)


def a_port_that_is_not_as_expected_is_left_alone(kindle):
    port = with_port(kindle)
    port.register("28", 0x14)
    kindle.start()
    time.sleep(1)
    assert port.register("28") == 0x14 and port.register("21") == 0x89
    port.register("28", 0x18)
    (port.root / "chip/refuses").touch()
    kindle.event("outOfScreenSaver")
    time.sleep(1)
    assert port.usual()
    (port.root / "chip/refuses").unlink()
    kindle.event("outOfScreenSaver")
    looks(port)
    (kindle.home / "port.ko").write_bytes(b"\x7fELF another add-on")
    port.plug = "headphones"
    rests(port)
    assert port.loads == 0 and programs(kindle, "insmod") == 0, "an unknown add-on was loaded"


def a_chip_that_stays_awake_is_reported(kindle):
    port = with_port(kindle)
    kindle.start()
    looks(port)
    awake = port.root / "chip/stays awake"
    awake.touch()
    port.plug = "charger"
    wait(lambda: "Stuck" in (kindle.home / "log.txt").read_text(), "a note", 15)
    assert (kindle.home / "changes").read_text() == "looking\n"
    kindle.stop(signal.SIGKILL)
    assert kindle.restore() == 1
    awake.unlink()
    assert kindle.restore() == 0 and port.usual()


def another_kernel_is_never_touched(kindle):
    port = with_port(kindle, kernel=(KERNEL[0], KERNEL[1].replace("2026", "2027")))
    (kindle.home / "changes").write_text("looking\nhost\n")
    port.register("28", 0x14)
    port.plug = "headphones"
    kindle.start()
    time.sleep(2)
    assert port.register("28") == 0x14 and port.register("21") == 0x89 and port.loads == 0
    assert not (kindle.home / "changes").exists()
    kindle.stop()
    port.register("28", 0x18)
    kindle.start()
    time.sleep(2)
    assert port.register("28") == 0x18 and port.register("21") == 0x89 and port.loads == 0


def turned_off_the_port_is_never_touched(kindle):
    port = with_port(kindle, turned_on=False)
    port.plug = "headphones"
    kindle.start()
    time.sleep(2)
    assert port.usual() and port.loads == 0 and not (kindle.home / "changes").exists()
    kindle.stop()
    # Sound that stops makes Spindle look at the plug at once, but only if it uses the port.
    kindle.set("audioOutputConnected", "1")
    kindle.set("fail-gst-launch-0.10")
    bus = port.root / "dev/i2c/0"
    bus.unlink()
    os.mkfifo(bus)
    opened = threading.Event()
    def notices():
        with open(bus, "rb"):
            opened.set()
    threading.Thread(target=notices, daemon=True).start()
    kindle.requests.clear()
    kindle.start()
    loads_a_song(kindle)
    kindle.tap(PLAY)
    wait(lambda: programs(kindle, "gst-launch-0.10"), "sound that fails")
    time.sleep(2)
    assert not opened.is_set(), "the chip was read"
    with open(bus, "wb"):
        assert opened.wait(5), "nobody would have noticed"
    assert port.usual() and port.loads == 0 and not (kindle.home / "changes").exists()


def the_port_rests_while_the_kindle_sleeps(kindle):
    port = on_the_port(kindle)
    kindle.event("readyToSuspend")
    time.sleep(1.5)
    assert port.loaded(), "let go while music plays"
    kindle.stop()
    assert port.usual()
    kindle.environment["SPINDLE_TEST_QUIET"] = "1"
    del kindle.start
    kindle.start()
    wait(port.loaded, "the headphones")
    time.sleep(2.5)
    kindle.event("readyToSuspend")
    rests(port)
    loads = port.loads
    kindle.output(0)
    kindle.event("notCharging")
    rests(port)
    assert port.loads == loads, "woken up by its own changes"
    kindle.event("outOfScreenSaver")
    wait(port.loaded, "the headphones after sleeping")


def the_search_waits_for_other_headphones_and_chargers(kindle):
    port = with_port(kindle)
    kindle.set("audioOutputConnected", "1")
    kindle.start()
    rests(port)
    kindle.output(0)
    looks(port)
    kindle.output(1)
    rests(port)
    # Bluetooth ends by itself while the Kindle sleeps.
    kindle.environment["SPINDLE_TEST_QUIET"] = "1"
    kindle.stop()
    kindle.start()
    time.sleep(2)
    kindle.event("readyToSuspend")
    time.sleep(0.5)
    kindle.output(0)
    rests(port)
    kindle.event("outOfScreenSaver")
    looks(port)
    kindle.stop()
    port.plug = "charger"
    wait(lambda: port.online, "the charger")
    kindle.start()
    rests(port)
    port.plug = None
    wait(lambda: not port.online, "the end of it")
    kindle.event("notCharging")
    looks(port)


def an_add_on_that_loads_after_a_crash_is_removed(kindle):
    port = with_port(kindle)
    port.plug = "headphones"
    for late, removed in (("1.5", True), ("8", False)):
        kindle.set("late-insmod", late)
        kindle.start()
        wait((kindle.state / "in the kernel").exists, "insmod")
        kindle.stop(signal.SIGKILL)
        assert kindle.restore() == 0
        assert not removed or port.loads, "nobody waited for it"
        (kindle.state / "in the kernel").unlink()
        if not removed:
            loads = port.loads
            wait(lambda: port.loads > loads and port.loaded(), "the add-on, much too late")
            port.plug = None
            (kindle.state / "late-insmod").unlink()
            kindle.start()
            looks(port)
            wait(lambda: not port.loaded(), "the add-on to go")
            kindle.stop()
        rests(port)
        assert not (kindle.home / "changes").exists()


STEPS = ["look written down", "limit", "low power", "look", "host written down", "loaded", "joined",
         "roles back", "limit back", "low power back", "lines back", "unloaded"]


def killed_at_every_step_the_port_is_put_back(kindle):
    port = with_port(kindle)
    port.plug = "headphones"
    for step in STEPS:
        kindle.environment["SPINDLE_TEST_END"] = step
        kindle.start()
        if step in STEPS[7:]:
            wait(port.loaded, "the headphones")
            time.sleep(0.3)
            kindle.process.terminate()
        assert kindle.process.wait(15) == -signal.SIGKILL, step
        del kindle.environment["SPINDLE_TEST_END"]
        assert kindle.restore() == 0, step
        wait(port.usual, f"the port as it was after {step}")
        assert not (kindle.home / "changes").exists(), step


def a_port_that_cannot_be_put_back_is_reported(kindle):
    port = on_the_port(kindle)
    kindle.set("fail-rmmod")
    port.plug = None
    wait(lambda: "Stuck" in (kindle.home / "log.txt").read_text(), "a note", 15)
    kindle.screenshot("live-usb-c-stuck")
    assert port.register("21") == 0x89, "the rest was not put back"
    assert (kindle.home / "changes").read_text() == "host\n"
    kindle.stop(signal.SIGKILL)
    assert kindle.restore() == 1
    (kindle.state / "fail-rmmod").unlink()
    assert kindle.restore() == 0 and port.usual()


def sound_never_moves_by_surprise(kindle):
    kindle.set("audioOutputConnected", "2")
    playing(kindle)
    for number in (1, 2):
        kindle.output(number)
        wait(lambda: kindle.commands()[-1] == "pause", f"pause for output {number}")
        silent(kindle)
        time.sleep(0.2)
        kindle.screenshot(f"live-moved-{number}")
        before = kindle.sound()
        kindle.tap(PLAY)
        wait(lambda: kindle.sound() > before + 50_000, "sound on the new headphones")


def tone_tries_the_headphones(kindle):
    tone = lambda: subprocess.run([PROGRAM, "tone"], env=kindle.environment).returncode
    assert tone() == 0 and kindle.sound() == 44100 * 2 * 4
    kindle.set("audioOutputConnected", "0")
    assert tone() == 1, "missing sound was not reported"


def stuck_sound_system(kindle):
    playing(kindle)
    kindle.set("stuck")
    wait(lambda: kindle.commands()[-1] == "pause", "giving up on it", 25)
    (kindle.state / "stuck").unlink()
    before = kindle.sound()
    kindle.tap(PLAY)
    wait(lambda: kindle.sound() > before + 50_000, "sound again")


def computer_gets_the_drive(kindle):
    playing(kindle)
    engine = kindle.lines("starts")[-1]
    kindle.event("userstoreIsLikelyToUnMount")
    wait(lambda: not alive(engine), "the player to let go of the drive", 3)
    time.sleep(0.3)
    kindle.screenshot("live-computer")
    held = [link for link in pathlib.Path(f"/proc/{kindle.process.pid}/fd").iterdir()
            if str(kindle.drive) in os.readlink(link)]
    assert not held, held
    kindle.event("userstoreAvailable")
    wait(lambda: len(kindle.lines("starts")) == 2, "the player again")


def sound_system_fails(kindle):
    playing(kindle)
    kindle.set("fail-gst-launch-0.10")
    subprocess.run(["pkill", "-f", f"{kindle.root}/bin/gst-launch"], check=True)
    wait(lambda: kindle.commands()[-1] == "pause", "pause")
    kindle.push(type="playback_changed", status="paused")
    (kindle.state / "fail-gst-launch-0.10").unlink()
    before = kindle.sound()
    kindle.tap(PLAY)
    wait(lambda: kindle.sound() > before + 50_000, "sound again")


def newer_kindles_have_another_sound_program(kindle):
    (kindle.root / "bin/gst-launch-0.10").rename(kindle.root / "bin/gst-launch-1.0")
    playing(kindle)
    before = kindle.sound()
    wait(lambda: kindle.sound() > before + 50_000, "more sound")
    kindle.tap(PLAY)
    wait(lambda: kindle.commands()[-1] == "pause", "pause")


def work(pid):
    """Processor time in milliseconds, wake-ups, and bytes written to storage so far."""
    process = pathlib.Path(f"/proc/{pid}")
    times = (process / "stat").read_text().rsplit(")", 1)[1].split()[11:13]
    threads = [(thread / "status").read_text() for thread in (process / "task").iterdir()]
    wakes = sum(int(re.search(r"\nvoluntary_ctxt_switches:\s+(\d+)", text)[1]) for text in threads)
    written = int(re.search(r"\nwrite_bytes: (\d+)", (process / "io").read_text())[1])
    return sum(map(int, times)) * 1000 / os.sysconf("SC_CLK_TCK"), wakes, written


def spends(kindle, doing, cpu, wakes, calls=0, seconds=5):
    """Fails if Spindle works harder than the given amounts a second, or starts more programs."""
    # What led to this may still be starting a program.
    wait(lambda: steady(lambda: kindle.lines("calls"), 0.5), "quiet")
    before, asked = work(kindle.process.pid), len(kindle.lines("calls"))
    time.sleep(seconds)
    after, asked = work(kindle.process.pid), len(kindle.lines("calls")) - asked
    used = [(b - a) / seconds for a, b in zip(before, after)]
    note = f"{doing}: {used[0]:.1f} ms and {used[1]:.1f} wake-ups a second, {used[2]:.0f} bytes " \
        f"written a second, {asked} programs started"
    print(f"      {note}", flush=True)
    assert used[0] <= cpu and used[1] <= wakes and used[2] == 0 and asked <= calls, note


class Sheet:
    """A window of the Kindle's own, over whatever is on screen."""

    def __init__(self, kindle, room=318, title="L:D_N:quick_ID:system", area=None):
        x, y, width, height = area or (0, 0, SIZE[0], SIZE[1] - round(room * SCALE))
        self.height, self.said = height, []
        self.process = subprocess.Popen(
            [sys.executable, HERE / "panel.py", title, *map(str, (x, y, width, height))],
            env=kindle.environment, stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
        )
        self.window = int(self.process.stdout.readline().split()[1])
        threading.Thread(target=lambda: self.said.extend(self.process.stdout), daemon=True).start()

    def tell(self, order):
        self.process.stdin.write(order + "\n")
        self.process.stdin.flush()

    def end(self):
        self.process.kill()
        self.process.wait()


def rows(kindle):
    """The titles, places and owners of Spindle's controls below a panel."""
    os.environ["DISPLAY"] = kindle.display
    screen = Screen()
    found = []
    for window in screen.children():
        title = screen.property(window, TITLE)
        if title and b"N:spindle" in title and screen.shown(window):
            owner, place = screen.property(window, TRANSIENT), screen.place(window)
            # It may have gone in the meantime.
            if owner and place:
                found.append((title.decode(), place, struct.unpack("<I", owner)[0]))
    screen.socket.close()
    return found


def a_book(kindle):
    book = subprocess.Popen(["xlogo", "-geometry", "%dx%d+0+0" % SIZE], env=kindle.environment)
    wait(lambda: 200 < kindle.picture(600, 20, 1, 1)[0], "the book")
    time.sleep(1)
    return book


def controls_below_the_kindles_panel(kindle):
    playing(kindle)
    book = a_book(kindle)
    page = kindle.picture()
    sheet = Sheet(kindle)
    wait(lambda: rows(kindle), "the controls")
    time.sleep(0.5)
    kindle.screenshot("live-panel")
    [(title, place, owner)] = rows(kindle)
    # The Kindle's window manager goes by these. tests/kindle-windows.py shows why.
    assert title == "L:D_N:spindle_ID:system_NKF:true_LB:ON_HC:true_FS:S_FH:S", title
    assert owner == sheet.window, "it does not belong to the panel"
    assert place == (0, 0, SIZE[0], sheet.height + round(268 * SCALE)), place

    before = len(kindle.commands())
    for tap in ((1139, 1404), (863, 1404), (618, 1538), (1151, 1538), (85, 1538), (1001, 1404)):
        kindle.tap(tap)
        time.sleep(0.3)
    wait(lambda: len(kindle.commands()) - before >= 6, "every control to answer")
    sent = [json.loads(line) for line in kindle.lines("commands")[before:]]
    assert [each["command"] for each in sent] == [
        "skip_next", "skip_prev", "set_volume", "set_volume", "set_volume", "pause"], sent
    assert [each["volume"] for each in sent[2:5]] == [50, 55, 50], sent
    assert not sheet.said, "a tap on the controls reached the panel"
    silent(kindle)

    symbol = lambda: kindle.picture(963, 1364, 76, 80)
    paused = symbol()
    kindle.tap((1001, 1404))
    wait(lambda: kindle.commands()[-1] == "play" and symbol() != paused, "the music again")
    kindle.tap((600, 700))
    wait(lambda: sheet.said, "the panel to be tapped")
    assert len(kindle.commands()) - before == 7, "a tap on the panel reached Spindle"
    sheet.tell("unmap")
    wait(lambda: not rows(kindle), "the controls to go")
    wait(lambda: kindle.picture() == page, "the book")
    book.terminate()
    book.wait()


def the_controls_go_with_the_panel(kindle):
    playing(kindle)
    ways = {
        "hidden": lambda sheet: sheet.tell("title L:D_N:quick_ID:system_HIDE:true"),
        "unmapped": lambda sheet: sheet.tell("unmap"),
        "closed": lambda sheet: sheet.end(),
        "smaller": lambda sheet: sheet.tell(f"move 0 0 {SIZE[0]} 100"),
        "all of the screen": lambda sheet: sheet.tell("move 0 0 %d %d" % SIZE),
    }
    for how, go in ways.items():
        sheet = Sheet(kindle)
        wait(lambda: rows(kindle), f"the controls before the panel is {how}")
        go(sheet)
        wait(lambda: not rows(kindle), f"the controls to go when the panel is {how}", 1)
        sheet.end()
    sheet = Sheet(kindle, title="L:D_N:quick_ID:system_HIDE:true")
    time.sleep(0.5)
    assert not rows(kindle), "there are controls below a hidden panel"
    sheet.tell("title L:D_N:quick_ID:system_HIDE:false")
    wait(lambda: rows(kindle), "the controls when the panel is shown")
    sheet.tell(f"move 0 0 {SIZE[0]} {sheet.height - 40}")
    wait(lambda: rows(kindle) and rows(kindle)[0][1][3] == sheet.height - 40 + round(268 * SCALE),
         "the controls to move with the panel")
    assert kindle.sound() and kindle.process.poll() is None
    kindle.stop(signal.SIGKILL)
    wait(lambda: not rows(kindle), "the controls to go with Spindle", 1)
    sheet.end()


def windows_vanish_all_the_time(kindle):
    """The Kindle's own windows can go while Spindle is asking about them."""
    playing(kindle)
    os.environ["DISPLAY"] = kindle.display
    screen = Screen()
    for turn in range(1500):
        window = screen.window("L:D_N:brief_ID:system", 100, 300, 400, 400)
        screen.ask(8, 0, struct.pack("<I", window))
        # Spindle asks four things within half a millisecond. This ends the window at each of them.
        until = time.perf_counter() + turn % 50 / 100_000
        while time.perf_counter() < until:
            pass
        screen.ask(4, 0, struct.pack("<I", window))
        time.sleep(0.001)
    sheet = Sheet(kindle)
    wait(lambda: rows(kindle), "the controls", 3)
    sheet.end()
    wait(lambda: not rows(kindle), "the controls to go")
    # The panel opens at the moment another window goes.
    for turn in range(20):
        brief = screen.window("L:D_N:brief_ID:system", 100, 300, 400, 400)
        quick = screen.window("L:D_N:quick_ID:system", 0, 0, SIZE[0], sheet.height)
        ask = lambda request, window: struct.pack("<BxHI", request, 2, window)
        screen.socket.sendall(ask(8, brief) + ask(4, brief) + ask(8, quick))
        wait(lambda: rows(kindle), f"the controls at turn {turn}", 2)
        screen.ask(4, 0, struct.pack("<I", quick))
        wait(lambda: not rows(kindle), f"the controls to go at turn {turn}", 2)
    # A window may also get its title only when it is already there.
    late = Sheet(kindle, title="")
    time.sleep(0.3)
    late.tell("title L:D_N:quick_ID:system")
    wait(lambda: rows(kindle), "the controls below a panel with a late title", 2)
    late.end()


def the_controls_go_before_the_cleaning_up(kindle):
    kindle.set("BTstate", "0")
    playing(kindle)
    sheet = Sheet(kindle)
    wait(lambda: rows(kindle), "the controls")
    kindle.set("hang-lipc-set-prop")
    kindle.process.send_signal(signal.SIGTERM)
    wait(lambda: not rows(kindle), "the controls to go", 2)
    assert kindle.process.poll() is None, "there was nothing left to clean up"
    (kindle.state / "hang-lipc-set-prop").unlink()
    assert kindle.process.wait(10) == 0
    sheet.end()


def no_controls_without_a_player(kindle):
    playing(kindle)
    sheet = Sheet(kindle)
    wait(lambda: rows(kindle), "the controls")
    kindle.set("crash")
    for _ in range(8):
        for pid in kindle.lines("starts"):
            if alive(pid):
                os.kill(int(pid), signal.SIGKILL)
        time.sleep(0.4)
    wait(lambda: not rows(kindle), "the controls to go with Spotify's player", 20)
    assert kindle.process.poll() is None
    sheet.end()


def controls_only_where_they_belong(kindle):
    # The panel may have been open before Spindle.
    sheet = Sheet(kindle)
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "library request")
    time.sleep(1)
    assert not rows(kindle), "there are controls without any music"
    loads_a_song(kindle)
    wait(lambda: rows(kindle), "the controls when there is a song")
    kindle.push(type="device_changed", is_active=False, device_name="Spindle")
    wait(lambda: not rows(kindle), "the controls to go when another device plays")
    kindle.push(type="device_changed", is_active=True, device_name="Spindle")
    wait(lambda: rows(kindle), "the controls again")
    sheet.end()
    wait(lambda: not rows(kindle), "the controls to go")

    width, height = SIZE
    others = {
        "a panel without room": Sheet(kindle, room=140),
        "a dialog": Sheet(kindle, area=(100, 300, width - 200, height // 2 + 50)),
        "a sheet from below": Sheet(kindle, area=(0, 300, width, height - 300)),
        "a bar": Sheet(kindle, area=(0, 0, width, 150), title="L:C_N:topBar_ID:system"),
        "an app": Sheet(kindle, title="L:A_N:application_ID:book"),
        "no Kindle window": Sheet(kindle, title="anything"),
    }
    time.sleep(1)
    assert not rows(kindle), "there are controls below something else"
    for other in others.values():
        other.end()
    small = Sheet(kindle, room=200)
    wait(lambda: rows(kindle), "the short controls")
    time.sleep(0.4)
    kindle.screenshot("live-panel-short")
    assert rows(kindle)[0][1][3] == small.height + round(150 * SCALE)
    small.end()


def controls_below_the_panel_cost_little(kindle):
    playing(kindle)
    book, sheet = a_book(kindle), Sheet(kindle)
    wait(lambda: rows(kindle), "the controls")
    spends(kindle, "playing with the panel open", cpu=20, wakes=60)
    kindle.tap((1001, 1404))
    gst = lambda: subprocess.run(["pgrep", "-f", f"{kindle.root}/bin/gst"], capture_output=True).stdout
    wait(lambda: not gst(), "the Kindle's sound program to end", 25)
    spends(kindle, "paused with the panel open", cpu=1, wakes=1)
    before = work(kindle.process.pid)[0]
    for _ in range(20):
        sheet.tell("unmap")
        wait(lambda: not rows(kindle), "the controls to go")
        sheet.tell("map")
        wait(lambda: rows(kindle), "the controls")
    print(f"      {(work(kindle.process.pid)[0] - before) / 20:.0f} ms each time the panel opens")
    threads = lambda: len(list(pathlib.Path(f"/proc/{kindle.process.pid}/task").iterdir()))
    files = lambda: len(list(pathlib.Path(f"/proc/{kindle.process.pid}/fd").iterdir()))
    # 20 rows must not leave their threads or connections behind.
    assert threads() < 20 and files() < 40, (threads(), files())
    sheet.end()
    book.terminate()
    book.wait()


def reading_costs_little(kindle):
    """The battery cannot be measured here, but what drains it can."""
    playing(kindle)
    spends(kindle, "playing", cpu=20, wakes=60)
    book = a_book(kindle)
    page, sound = kindle.picture(), kindle.sound()
    spends(kindle, "playing behind a book", cpu=20, wakes=60)
    assert kindle.sound() > sound and kindle.picture() == page, "the book was disturbed"
    kindle.output(0)
    gst = lambda: subprocess.run(["pgrep", "-f", f"{kindle.root}/bin/gst"], capture_output=True).stdout
    wait(lambda: not gst(), "the Kindle's sound program to end", 25)
    spends(kindle, "paused behind a book", cpu=1, wakes=1)
    assert kindle.picture() == page, "the book was disturbed"
    book.terminate()
    book.wait()


def looking_for_usb_c_headphones_costs_little(kindle):
    port = with_port(kindle)
    kindle.start()
    looks(port)
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library")
    time.sleep(2)
    spends(kindle, "looking for USB-C headphones", cpu=3, wakes=3, seconds=15)
    port.plug = "headphones"
    wait(lambda: "USB-Audio" in port.cards.read_text(), "the headphones")
    time.sleep(2)
    spends(kindle, "USB-C headphones, no music", cpu=3, wakes=3, seconds=15)
    port.plug = "charger"
    rests(port)
    time.sleep(1)
    spends(kindle, "charging", cpu=1, wakes=0.5)


def sleep_is_put_off_only_for_music(kindle):
    playing(kindle)
    asked = lambda: sum("deferSuspend" in call for call in kindle.lines("calls"))
    before = asked()
    kindle.event("readyToSuspend")
    wait(lambda: asked() > before, "staying awake")


def battery_runs_out(kindle):
    """Also when it was empty before the music started."""
    kindle.set("battLevel", "4")
    kindle.start()
    loads_a_song(kindle)
    kindle.tap(PLAY)
    wait(lambda: kindle.commands()[-2:] == ["play", "pause"], "pause at 4%", 5)


def song(kindle, number):
    kindle.push(type="track_changed", item={"uri": f"spotify:track:{number}", "decorations": {
        "identity": {"name": f"Song {number}"}, "playback": {"duration_ms": 214000},
        "visual_identity": {"cover": [{"url": f"https://i.scdn.co/{number}", "size": "large"}]}}})


def artwork_is_shown(kindle):
    playing(kindle)
    place = lambda: kindle.picture(300, 400, 600, 400)
    wait(lambda: steady(place, 0.5), "a still screen")
    before = place()
    song(kindle, 7)
    wait(lambda: any(r[1] == "i.scdn.co" for r in kindle.requests), "the picture's download")
    wait(lambda: len(set(place())) >= 8 and place() != before, "the picture")


def another_device_takes_over(kindle):
    playing(kindle)
    kindle.devices = [{"id": "k", "name": "Kitchen", "is_active": True}]
    kindle.push(type="device_changed", is_active=False, device_name="Spindle")
    wait(lambda: any("/player/devices" in r[2] for r in kindle.requests), "asking who plays")
    time.sleep(0.4)
    kindle.screenshot("live-elsewhere")
    kindle.tap((618, 1500))
    wait(lambda: kindle.commands()[-2:] == ["activate", "play"], "taking over")


def killed_player_comes_back(kindle):
    playing(kindle)
    (kindle.state / "push").unlink()
    os.kill(int(kindle.lines("starts")[-1]), signal.SIGKILL)
    wait(lambda: len(kindle.lines("starts")) == 2, "a restart")
    wait(lambda: any("/me/player/devices" in r[2] for r in kindle.requests), "a look at who plays")
    time.sleep(0.5)
    kindle.screenshot("live-restarted")
    # "Play here" is where the controls were.
    kindle.tap(PLAY)
    wait(lambda: kindle.commands()[-2:] == ["activate", "play"], "music again")


def crashing_player_is_not_restarted_forever(kindle):
    kindle.set("crash")
    kindle.start()
    wait(lambda: len(kindle.lines("starts")) == 4, "four starts", 25)
    # A fifth start would come eight seconds after the fourth.
    assert steady(lambda: len(kindle.lines("starts")), 9.5), "still restarting"
    kindle.screenshot("live-broken")
    assert kindle.stop() == 0


def expired_player_waits_for_permission(kindle):
    kindle.set("expired")
    kindle.start()
    wait(lambda: kindle.lines("starts"), "a start")
    time.sleep(0.5)
    kindle.screenshot("live-expired")
    assert not any("soloist-builds" in r[1] for r in kindle.requests), "updated without asking"
    kindle.archive = offered_player(kindle)
    (kindle.state / "expired").unlink()
    kindle.press_button()
    wait(lambda: len(kindle.lines("starts")) == 2, "the new version")


def damaged_update_keeps_the_old_player(kindle):
    kindle.set("expired")
    kindle.archive = b"not an archive"
    before = (kindle.player / "soloist").read_bytes()
    kindle.start()
    wait(lambda: kindle.lines("starts"), "a start")
    time.sleep(0.5)
    kindle.press_button()
    wait(lambda: any("soloist-builds" in r[1] for r in kindle.requests), "a download")
    time.sleep(0.5)
    kindle.screenshot("live-failed")
    assert (kindle.player / "soloist").read_bytes() == before
    assert sorted(p.name for p in kindle.player.iterdir()) == ["soloist"]


def pairing_opens_and_closes_the_firewall(kindle):
    kindle.set("unpaired")
    kindle.set("rules", "-i lo -j ACCEPT")
    kindle.start()
    rules = wait(lambda: len(kindle.lines("rules")) == 3 and kindle.lines("rules"), "open ports")
    assert any("udp --dport 5353" in rule for rule in rules), rules
    kindle.screenshot("live-pairing")
    kindle.push(type="auth_state", logged_in=True, is_active=False, device_name="Spindle")
    wait(lambda: kindle.lines("rules") == ["-i lo -j ACCEPT"], "closed ports")


def a_port_that_does_not_close_is_tried_again(kindle):
    kindle.set("unpaired")
    kindle.start()
    wait(lambda: len(kindle.lines("rules")) == 2, "open ports")
    kindle.set("fail-iptables")
    kindle.push(type="auth_state", logged_in=True, is_active=False, device_name="Spindle")
    wait(lambda: "could not be closed" in (kindle.home / "log.txt").read_text(), "a note")
    assert len(kindle.lines("rules")) == 2
    (kindle.state / "fail-iptables").unlink()
    kindle.set("audioOutputConnected", "1")
    loads_a_song(kindle)
    kindle.tap(PLAY)
    wait(lambda: not kindle.lines("rules"), "closed ports", 20)


def pairing_survives_a_restart_of_the_player(kindle):
    kindle.set("unpaired")
    kindle.start()
    before = wait(lambda: len(kindle.lines("rules")) == 2 and kindle.lines("rules"), "open ports")
    os.kill(int(kindle.lines("starts")[-1]), signal.SIGKILL)
    after = wait(lambda: kindle.lines("rules") != before and len(kindle.lines("rules")) == 2
                 and kindle.lines("rules"), "the new port")
    assert len(set(before) & set(after)) == 1, (before, after)
    kindle.set("crash")
    os.kill(int(kindle.lines("starts")[-1]), signal.SIGKILL)
    wait(lambda: kindle.lines("rules") == [], "closed ports after giving up", 25)


def killed_spindle_leaves_nothing_behind(kindle):
    kindle.set("unpaired")
    kindle.set("BTstate", "0")
    kindle.start()
    wait(lambda: len(kindle.lines("rules")) == 2, "open ports")
    wait(lambda: kindle.lines("BTstate") == ["1"], "Bluetooth on")
    engine = kindle.lines("starts")[-1]
    helpers = lambda: subprocess.run(["pgrep", "-f", f"{kindle.root}/bin/"], capture_output=True).stdout
    assert helpers(), "no helper programs to look at"
    kindle.stop(signal.SIGKILL)
    wait(lambda: not alive(engine), "the player to end too")
    wait(lambda: not helpers(), "the helper programs to end too")
    kindle.set("fail-iptables")
    assert kindle.restore() == 1, "a failed clean-up was reported as done"
    (kindle.state / "fail-iptables").unlink()
    assert kindle.restore() == 0
    assert kindle.lines("rules") == [] and kindle.lines("BTstate") == ["0"]
    assert not (kindle.home / "changes").exists()


def environment(process):
    """Empty for a process that has ended or is none of ours."""
    try:
        return pathlib.Path(f"/proc/{process}/environ").read_bytes()
    except (FileNotFoundError, PermissionError):
        return b""


def music_goes_on_while_reading(kindle):
    """Taps the book, closes the window, and is force-closed by the Kindle as it does for books."""
    def tap_book():
        return subprocess.Popen([PROGRAM], env=kindle.environment, start_new_session=True)

    kindle.set("BTstate", "0")
    book = tap_book()
    kindle.start = lambda: None
    playing(kindle)
    os.killpg(book.pid, signal.SIGKILL)
    book.wait()
    before = kindle.sound()
    wait(lambda: kindle.sound() > before + 100_000, "music after the Kindle closed the book")

    book = tap_book()
    time.sleep(0.5)
    kindle.tap(CLOSE)
    assert book.wait(5) == 0
    assert set(kindle.picture()) == {0}, "the window is still shown"
    before = kindle.sound()
    wait(lambda: kindle.sound() > before + 100_000, "music while reading")
    assert len(kindle.lines("starts")) == 1, "a second player was started"

    book = tap_book()
    wait(lambda: set(kindle.picture()) != {0}, "the window again")
    run = subprocess.run(["pgrep", "-u", str(os.getuid()), "-f", " run$"], capture_output=True, text=True)
    ours = [p for p in run.stdout.split() if str(kindle.home).encode() in environment(p)]
    os.kill(int(ours[-1]), signal.SIGKILL)
    wait(lambda: kindle.lines("BTstate") == ["0"], "the guard to put Bluetooth back")
    book.wait(5)


def stop_ends_everything(kindle):
    kindle.set("BTstate", "0")
    playing(kindle)
    subprocess.run([PROGRAM, "stop"], env=kindle.environment, check=True, timeout=10)
    assert kindle.process.wait(2) == 0
    assert kindle.lines("BTstate") == ["0"]
    assert not list(kindle.home.glob("*.socket"))


def closing_puts_everything_back(kindle):
    kindle.set("BTstate", "0")
    playing(kindle)
    engine = kindle.lines("starts")[-1]
    kindle.tap(PLAY)
    wait(lambda: kindle.commands()[-1] == "pause", "pause")
    time.sleep(0.3)
    kindle.tap(CLOSE)
    assert kindle.process.wait(10) == 0
    assert not alive(engine), "the player still runs"
    assert kindle.lines("BTstate") == ["0"]
    left = subprocess.run(["pgrep", "-f", f"{kindle.root}/bin/"], capture_output=True)
    assert left.stdout == b"", "helper programs still run"


def computer_comes_during_setup(kindle):
    """The start that was under way must not bring its screen or its player back."""
    kindle.set("slow-version")
    kindle.start()
    time.sleep(1)
    kindle.connect()
    time.sleep(4)
    assert not kindle.lines("starts"), "a player uses the drive"
    (kindle.state / "slow-version").unlink()
    kindle.eject()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library", 15)


def computer_does_not_wait_for_the_library(kindle):
    playing(kindle)
    kindle.library_delay = 6
    kindle.tap(LIBRARY)
    time.sleep(0.4)
    kindle.tap((600, 480))
    wait(lambda: any("/v1/playlists/" in r[2] for r in kindle.requests), "the songs to be asked for")
    kindle.event("userstoreIsLikelyToUnMount")
    wait(lambda: not alive(kindle.lines("starts")[-1]), "the player to let go of the drive", 3)


def computer_leaves_at_once(kindle):
    """Two players must never share their data, however quickly the cable comes out again."""
    playing(kindle)
    first = kindle.lines("starts")[-1]
    kindle.event("userstoreIsLikelyToUnMount")
    time.sleep(0.1)
    kindle.event("userstoreNotUnMountingNevermind")
    wait(lambda: kindle.lines("starts")[-1] != first, "another player")
    assert not alive(first), "two players at once"


def battery_runs_out_while_messages_come(kindle):
    kindle.environment["SPINDLE_TEST_TEND"] = "2"
    playing(kindle)
    kindle.tap(CLOSE)
    kindle.set("battLevel", "4")
    end = time.time() + 8
    while kindle.commands()[-1] != "pause":
        assert time.time() < end, "the battery was never looked at"
        kindle.push(type="volume_changed", volume=30)
        time.sleep(0.3)


def a_tool_hangs(kindle):
    """Spindle gives up on it, plays on and can still end."""
    kindle.environment["SPINDLE_TEST_IMPATIENT"] = "1"
    kindle.set("BTstate", "0")
    kindle.set("hang-lipc-set-prop")
    playing(kindle)
    subprocess.run([PROGRAM, "stop"], env=kindle.environment, check=True, timeout=15)
    assert kindle.process.wait(2) == 0
    (kindle.state / "hang-lipc-set-prop").unlink()
    assert kindle.restore() == 0


def listening_programs_end(kindle):
    playing(kindle)
    listening = f"{kindle.root}/bin/lipc-wait-event"
    count = lambda: len(subprocess.run(["pgrep", "-f", listening], capture_output=True).stdout.split())
    before = count()
    subprocess.run(["pkill", "-f", listening])
    kindle.output(0)
    wait(lambda: kindle.commands()[-1] == "pause", "pause for headphones that left meanwhile", 8)
    wait(lambda: count() == before, "all of them again", 8)
    kindle.output(1)
    assert steady(lambda: len(kindle.commands())), "music restarted by itself"
    kindle.tap(PLAY)
    wait(lambda: kindle.commands()[-1] == "play", "play")
    kindle.output(0)
    wait(lambda: kindle.commands()[-1] == "pause", "pause")


def a_player_hangs_while_playing(kindle):
    kindle.environment["SPINDLE_TEST_QUIET"] = "3"
    playing(kindle)
    kindle.tap(CLOSE)
    os.kill(int(kindle.lines("starts")[-1]), signal.SIGSTOP)
    assert kindle.process.wait(12) == 0
    assert not alive(kindle.lines("starts")[-1])


def sound_runs_dry(kindle):
    """The Kindle's sound program does not stay open for a player that sends nothing."""
    playing(kindle)
    gst = lambda: subprocess.run(["pgrep", "-f", f"{kindle.root}/bin/gst"], capture_output=True).stdout
    kindle.set("dry")
    assert gst()
    wait(lambda: not gst(), "the sound program to end", 25)
    (kindle.state / "dry").unlink()
    before = kindle.sound()
    wait(lambda: kindle.sound() > before, "sound again")


def bluetooth_is_switched_on_again(kindle):
    kindle.set("BTstate", "0")
    kindle.set("audioOutputConnected", "0")
    kindle.set("fail-lipc-set-prop")
    kindle.start()
    loads_a_song(kindle)
    wait(lambda: any("BTenable" in call for call in kindle.lines("calls")), "a first try")
    (kindle.state / "fail-lipc-set-prop").unlink()
    for _ in range(2):
        kindle.tap(PLAY)
        wait(lambda: kindle.lines("BTstate") == ["1"], "Bluetooth")
        kindle.set("BTstate", "0")
    assert kindle.stop() == 0
    assert kindle.lines("BTstate") == ["0"]


def firewall_fails_once(kindle):
    kindle.set("unpaired")
    kindle.set("fail-iptables")
    kindle.start()
    wait(lambda: any("iptables" in call for call in kindle.lines("calls")), "a first try")
    (kindle.state / "fail-iptables").unlink()
    wait(lambda: len(kindle.lines("rules")) == 2, "both ports")
    kindle.stop()
    assert not kindle.lines("rules")


def many_taps_leave_nothing_open(kindle):
    playing(kindle)
    files = lambda: len(os.listdir(f"/proc/{kindle.process.pid}/fd"))
    before = files()
    for _ in range(20):
        book = subprocess.Popen([PROGRAM], env=kindle.environment)
        time.sleep(0.15)
        book.kill()
        book.wait()
    assert files() <= before + 4, f"{before} files became {files()}"


def nobody_pairs(kindle):
    """The ports let in everybody on the same Wi-Fi, so they are closed after a while."""
    kindle.set("unpaired")
    kindle.environment["SPINDLE_TEST_QUIET"] = "3"
    kindle.start()
    wait(lambda: len(kindle.lines("rules")) == 2, "open ports")
    wait(lambda: not kindle.lines("rules"), "closed ports")
    wait(lambda: not alive(kindle.lines("starts")[-1]), "the player to end")
    (kindle.state / "unpaired").unlink()
    kindle.press_button()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library")


def nobody_pairs_behind_a_book(kindle):
    kindle.set("unpaired")
    kindle.environment["SPINDLE_TEST_QUIET"] = "4"
    kindle.start()
    wait(lambda: len(kindle.lines("rules")) == 2, "open ports")
    book = subprocess.Popen(["xlogo", "-geometry", "%dx%d+0+0" % SIZE], env=kindle.environment)
    assert kindle.process.wait(12) == 0
    assert not kindle.lines("rules")
    book.kill()
    book.wait()


def a_download_was_cut_short(kindle):
    left = kindle.player / "download"
    left.mkdir()
    (left / "soloist.tar.gz").write_bytes(b"half")
    (kindle.drive / "setup.txt.new").write_text("soloist_key = secret")
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library")
    assert not left.exists() and not (kindle.drive / "setup.txt.new").exists()


def nobody_listens(kindle, limit=3):
    """Spindle ends by itself when the music has been quiet for a while and nobody is looking."""
    kindle.set("BTstate", "0")
    kindle.environment["SPINDLE_TEST_QUIET"] = str(limit)
    playing(kindle)
    kindle.tap(CLOSE)
    wait(lambda: set(kindle.picture()) == {0}, "the window to go away")
    kindle.output(0)
    wait(lambda: kindle.commands()[-1] == "pause", "pause")
    assert kindle.process.wait(limit + 5) == 0
    assert kindle.lines("BTstate") == ["0"]


def without_player(kindle):
    (kindle.player / "soloist").unlink()
    kindle.archive = offered_player(kindle)


def first_start(kindle):
    (kindle.player / "soloist").unlink()
    kindle.start()
    time.sleep(0.5)
    kindle.screenshot("live-keys")
    kindle.archive = offered_player(kindle)
    (kindle.drive / "setup.txt").write_text("client_id=client-1\r\nsoloist_key=key-1\r\n")
    kindle.press_button()
    wait(lambda: kindle.lines("starts"), "the player", 15)
    assert (kindle.state / "key").read_text() == "key-1"
    assert not (kindle.drive / "setup.txt").exists(), "the key is still on the USB drive"
    time.sleep(0.6)
    kindle.screenshot("live-sign-in")
    signs_in_on_a_mac(kindle)
    account = kindle.home / "account.json"
    assert json.loads(account.read_text())["refresh"] == "refresh-1"
    assert account.stat().st_mode & 0o777 == 0o600


def signs_in_on_a_mac(kindle):
    wait((kindle.drive / SCRIPT).exists, "the sign-in file")
    started = kindle.home / "sign-in.json"
    verifier = json.loads(started.read_text())["verifier"]
    assert started.stat().st_mode & 0o777 == 0o600
    on_drive = lambda: {p.name: p.read_bytes() for p in kindle.drive.iterdir() if p.is_file()}
    kindle.connect()
    mac = Mac(kindle)
    assert "Eject your Kindle now" in mac.comes_back()
    assert mac.ends()[0] == 0
    assert on_drive()[CODE] == b"good-code\n"
    assert not any(verifier.encode() in text for text in on_drive().values()), "the secret got out"
    kindle.requests.clear()
    kindle.eject()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library")
    assert not {SCRIPT, CODE} & set(on_drive()) and not started.exists()
    for name, text in on_drive().items():
        assert b"refresh-1" not in text and b"access-1" not in text, name


def expired_sign_in_asks_again(kindle):
    kindle.save_account("old")
    kindle.start()
    wait(lambda: any(r[1] == "accounts.spotify.com" for r in kindle.requests), "a refresh")
    signs_in_on_a_mac(kindle)


def asks_to_sign_in(kindle, refresh=None):
    kindle.save_account(refresh)
    kindle.start()
    wait((kindle.drive / SCRIPT).exists, "the sign-in file")
    wait(lambda: steady(kindle.picture), "a still screen")


def the_mac_explains_what_went_wrong(kindle):
    asks_to_sign_in(kindle)
    code = kindle.drive / CODE

    mac = Mac(kindle)
    silent = socket.create_connection(("127.0.0.1", mac.port))
    assert mac.visit("/favicon.ico") == 404, "a silent visitor blocked the page"
    assert mac.visit("/callback?code=stolen&state=wrong") == 404
    assert mac.visit("/callback?code=stolen") == 404
    assert mac.process.poll() is None and not code.exists()
    second = Mac(kindle, mac.port)
    assert second.link is None and second.ends()[0] == 1
    assert "not signed in" in mac.comes_back("error=access_denied")
    status, text = mac.ends()
    assert status == 1 and "not signed in" in text and not code.exists(), text
    silent.close()

    for odd in ("code=", "code=a%0Ab", f"code={'a' * 3000}"):
        mac = Mac(kindle)
        assert "not signed in" in mac.comes_back(odd) and mac.ends()[0] == 1 and not code.exists()

    mac = Mac(kindle)
    code.symlink_to("/dev/full")
    assert "could not be saved" in mac.comes_back()
    status, text = mac.ends()
    assert status == 1 and "No space left" in text and not code.exists(), text

    mac = Mac(kindle)
    away = kindle.drive.rename(kindle.root / "away")
    assert "could not be saved" in mac.comes_back() and mac.ends()[0] == 1
    away.rename(kindle.drive)


def a_late_sign_in_is_explained(kindle):
    asks_to_sign_in(kindle)
    kindle.connect()
    mac = Mac(kindle)
    mac.comes_back("code=late-code")
    asked, before = kindle.picture(), mac.query["state"]
    kindle.eject()
    wait(lambda: not (kindle.drive / CODE).exists(), "the old code to go")
    wait(lambda: (kindle.drive / SCRIPT).exists()
         and before not in (kindle.drive / SCRIPT).read_text(), "a new sign-in file")
    wait(lambda: steady(kindle.picture, 0.5), "a still screen")
    kindle.screenshot("live-sign-in-late")
    assert kindle.picture() != asked
    signs_in_on_a_mac(kindle)


def a_code_that_was_used_does_no_harm(kindle):
    """The Kindle loses power after the sign-in was saved and before the used code was deleted."""
    (kindle.home / "sign-in.json").write_text(
        json.dumps({"client": "client-1", "verifier": "v", "state": "s"}))
    (kindle.drive / CODE).write_text("used-code\n")
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library")
    assert any("used-code" in r[3] for r in kindle.requests)
    assert not (kindle.drive / CODE).exists() and not (kindle.home / "sign-in.json").exists()
    time.sleep(0.5)
    assert not (kindle.drive / SCRIPT).exists(), "asked to sign in for no reason"


def installed_with_a_sign_in(kindle, code="good-code"):
    """What the installer leaves on the drive."""
    digest = hashlib.sha256(VERIFIER.encode()).digest()
    kindle.challenge = base64.urlsafe_b64encode(digest).decode().rstrip("=")
    (kindle.drive / "setup.txt").write_text("client_id = client-1\nsoloist_key = key-1\n")
    (kindle.drive / PAIR).write_text(
        f"client_id = client-1\ncode = {code}\nverifier = {VERIFIER}\n")


def the_installers_sign_in_is_used_first(kindle):
    without_player(kindle)
    installed_with_a_sign_in(kindle)
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library", 15)
    asked = [r[1] for r in kindle.requests]
    assert asked.index("accounts.spotify.com") < asked.index("soloist-builds.spotifycdn.com")
    assert json.loads((kindle.home / "account.json").read_text())["refresh"] == "refresh-1"
    assert not (kindle.home / "sign-in.json").exists()
    assert not {"setup.txt", PAIR, SCRIPT} & {p.name for p in kindle.drive.iterdir()}


def a_new_spotify_app_takes_over(kindle):
    """The owner has made another app and signed in to it with the installer."""
    installed_with_a_sign_in(kindle)
    (kindle.drive / "setup.txt").unlink()
    pair = kindle.drive / PAIR
    pair.write_text(pair.read_text().replace("client-1", "client-2"))
    kindle.client = "client-2"
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library", 15)
    account = json.loads((kindle.home / "account.json").read_text())
    assert account["client"] == "client-2" and account["refresh"], account
    assert not pair.exists() and not (kindle.drive / SCRIPT).exists()


def a_huge_file_on_the_drive_is_replaced(kindle):
    kindle.save_account("bad")
    script = kindle.drive / SCRIPT
    kindle.start()
    wait(script.exists, "the sign-in file")
    kindle.stop()
    with open(script, "wb") as file:
        file.truncate(600 << 20)
    kindle.start()
    wait(lambda: script.stat().st_size < 1 << 20, "a new one")


def the_installers_sign_in_waits_for_wifi(kindle):
    without_player(kindle)
    installed_with_a_sign_in(kindle)
    kindle.set("offline")
    kindle.start()
    wait(lambda: not (kindle.drive / PAIR).exists(), "the pair to leave the drive")
    kept = kindle.home / "sign-in.json"
    assert VERIFIER in kept.read_text() and kept.stat().st_mode & 0o777 == 0o600
    time.sleep(1)
    assert not kindle.requests, "the code was wasted"
    kindle.stop(signal.SIGKILL)
    kindle.start()
    time.sleep(1)
    (kindle.state / "offline").unlink()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library by itself", 20)
    assert not kept.exists() and not (kindle.drive / SCRIPT).exists()


def a_new_key_keeps_the_sign_in(kindle):
    setup = kindle.drive / "setup.txt"
    setup.write_text("soloist_key = key-2\n")
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library", 15)
    assert (kindle.state / "key").read_text() == "key-2" and not setup.exists()
    assert json.loads((kindle.home / "account.json").read_text()) == {"client": "client-1", "refresh": "refresh-1"}


def a_wrong_key_keeps_the_sign_in(kindle):
    without_player(kindle)
    installed_with_a_sign_in(kindle)
    kindle.set("bad-key")
    kindle.start()
    wait((kindle.state / "key").exists, "the key to be tried", 15)
    wait(lambda: steady(kindle.picture, 0.5), "a still screen")
    kindle.screenshot("live-wrong-key")
    setup = kindle.drive / "setup.txt"
    assert setup.exists() and not (kindle.drive / PAIR).exists()
    (kindle.state / "bad-key").unlink()
    kindle.press_button()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library", 15)
    assert not setup.exists() and not (kindle.drive / SCRIPT).exists()


def an_installers_sign_in_that_is_refused_does_no_harm(kindle):
    installed_with_a_sign_in(kindle, "late-code")
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library")
    assert any("late-code" in r[3] for r in kindle.requests)
    assert not (kindle.drive / PAIR).exists() and not (kindle.drive / SCRIPT).exists()
    kindle.stop()
    kindle.save_account(None)
    installed_with_a_sign_in(kindle, "late-code")
    kindle.start()
    signs_in_on_a_mac(kindle)


def installed_from_a_computer(kindle):
    """The real installer, and then Spindle with what it left."""
    without_player(kindle)
    root = kindle.root / "computer"
    root.mkdir()
    computer = test_install.Computer(root)
    computer.plug()
    kindle.drive.rmdir()
    (computer.kindle / "spindle").mkdir()
    try:
        query = computer.start().installs()
        text = computer.ends()
    finally:
        computer.close()
    computer.ejected.joinpath("spindle").rename(kindle.drive)
    kindle.challenge, kindle.client, kindle.code = query["code_challenge"], test_install.CLIENT, "a/code"
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library", 15)
    assert (kindle.state / "key").read_text() == test_install.KEY
    left = {p.name for p in kindle.drive.iterdir() if p.is_file()}
    assert left - {"in use"} == {"Uninstall Spindle.sh"}, left
    assert "refresh-1" not in text


def another_spotify_app_from_the_computer(kindle):
    """Spindle asks for a sign-in to an app that is gone. The installer brings one for a new app."""
    asks_to_sign_in(kindle)
    kindle.stop()
    root = kindle.root / "computer"
    root.mkdir()
    computer = test_install.Computer(root)
    computer.plug()
    shutil.copytree(computer.package, computer.kindle, dirs_exist_ok=True,
                    ignore=shutil.ignore_patterns("setup.txt"))
    shutil.copytree(kindle.drive, computer.kindle / "spindle", dirs_exist_ok=True)
    shutil.rmtree(kindle.drive)
    try:
        computer.start().chooses("").sees("Client ID is client-1").sees("anyway").types("c\n")
        computer.pastes("Client ID:", "client-of-a-new-app\n")
        query = computer.page(2)
        computer.agrees(query)
        computer.ends()
    finally:
        computer.close()
    computer.ejected.joinpath("spindle").rename(kindle.drive)
    kindle.challenge, kindle.client, kindle.code = query["code_challenge"], "client-of-a-new-app", "a/code"
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library", 15)
    account = json.loads((kindle.home / "account.json").read_text())
    assert account == {"client": "client-of-a-new-app", "refresh": "refresh-1"}, account
    assert not {PAIR, CODE, SCRIPT} & {p.name for p in kindle.drive.iterdir()}


def a_cancelled_sign_in_can_be_done_later(kindle):
    """The file stays the same, so one that is still open on the computer works."""
    asks_to_sign_in(kindle)
    before = (kindle.drive / SCRIPT).read_text()
    kindle.connect()
    kindle.eject()
    wait(lambda: len(kindle.lines("starts")) == 2, "the player again")
    time.sleep(1)
    assert (kindle.drive / SCRIPT).read_text() == before
    signs_in_on_a_mac(kindle)


def a_slow_sign_in_reaches_the_library(kindle):
    """The player is ready long before Spotify has answered."""
    asks_to_sign_in(kindle)
    kindle.connect()
    Mac(kindle).comes_back()
    kindle.accounts_delay = 3
    kindle.requests.clear()
    kindle.eject()
    library = lambda: any("/me/playlists" in r[2] for r in kindle.requests)
    wait(library, "the library")
    wait(lambda: steady(kindle.picture), "a still screen")
    kindle.screenshot("live-sign-in-slow")
    shown = kindle.picture()
    kindle.process.terminate()
    kindle.process.wait(10)
    kindle.accounts_delay = 0
    kindle.requests.clear()
    kindle.start()
    wait(library, "the library again")
    wait(lambda: steady(kindle.picture), "a still screen")
    assert kindle.picture() == shown, "the library was not on screen after signing in"


def a_code_waits_for_the_connection(kindle):
    asks_to_sign_in(kindle)
    kindle.connect()
    Mac(kindle).comes_back()
    tries = lambda: sum("good-code" in r[3] for r in kindle.requests)
    kindle.set("offline")
    kindle.eject()
    time.sleep(3)
    assert tries() == 0 and (kindle.drive / CODE).exists(), "the code was wasted"
    kindle.accounts_status = 503
    (kindle.state / "offline").unlink()
    wait(tries, "trying the code", 15)
    assert (kindle.drive / CODE).exists()
    wait(lambda: steady(kindle.picture, 0.5), "a still screen")
    kindle.screenshot("live-sign-in-unreachable")
    kindle.accounts_status = 200
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library by itself", 15)
    wait(lambda: not (kindle.drive / CODE).exists(), "the used code to go")


def a_sign_in_file_that_cannot_be_saved(kindle):
    kindle.save_account(None)
    (kindle.drive / SCRIPT).mkdir()
    kindle.start()
    log = kindle.home / "log.txt"
    wait(lambda: log.exists() and "sign-in file could not" in log.read_text(), "a failure")
    wait(lambda: steady(kindle.picture, 0.5), "a still screen")
    kindle.screenshot("live-sign-in-file")
    (kindle.drive / SCRIPT).rmdir()
    kindle.press_button()
    wait((kindle.drive / SCRIPT).is_file, "the sign-in file")


def music_from_a_phone_needs_no_sign_in(kindle):
    asks_to_sign_in(kindle)
    asked = kindle.picture()
    middle = lambda: kindle.picture(0, 200, 1236, 1000)
    asks = middle()
    kindle.push(type="playback_state", is_active=True, status="playing", volume=30, item={
        "uri": "spotify:track:0", "decorations": {
            "identity": {"name": "Paper Lanterns"}, "playback": {"duration_ms": 214000},
            "creators": [{"entity": {"decorations": {"identity": {"name": "Marlow"}}}}]},
    }, position={"position_ms": 0, "timestamp_ms": 0, "speed": 1.0})
    wait(lambda: kindle.picture() != asked, "the song on screen")
    wait(lambda: steady(kindle.picture, 0.3), "a still screen")
    kindle.screenshot("live-signed-out")
    kindle.tap(PLAY)
    wait(lambda: kindle.commands()[-1:] == ["pause"], "pause")
    kindle.tap(LIBRARY)
    wait(lambda: steady(kindle.picture, 0.3), "a still screen")
    kindle.screenshot("live-sign-in-music")
    assert middle() == asks
    kindle.tap((1128, 1575))
    wait(lambda: kindle.commands()[-1] == "play", "play")
    # The next song leaves the instructions on screen, and a tap brings the music back.
    song(kindle, 8)
    time.sleep(0.5)
    assert middle() == asks
    kindle.tap((400, 1575))
    wait(lambda: middle() != asks, "the song")


def spotify_unreachable(kindle):
    kindle.api_status = 503
    kindle.start()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "library request")
    time.sleep(0.3)
    kindle.screenshot("live-unreachable")
    assert kindle.process.poll() is None


def wifi_drops_and_returns(kindle):
    playing(kindle)
    sent = len(kindle.commands())
    kindle.api_status = 503
    status = lambda: kindle.picture(780, 60, 280, 50)
    before = status()
    kindle.set("offline")
    wait(lambda: status() != before, "the word Offline", 25)
    kindle.screenshot("live-offline")
    heard = kindle.sound()
    wait(lambda: kindle.sound() > heard + 100_000, "music from the buffer")
    kindle.tap(LIBRARY)
    time.sleep(0.3)
    kindle.tap((600, 480))
    songs = lambda: sum("/v1/playlists/" in r[2] for r in kindle.requests)
    wait(lambda: songs() == 1, "a failed request")
    time.sleep(0.5)
    kindle.api_status = 200
    (kindle.state / "offline").unlink()
    wait(lambda: songs() == 2, "the songs again", 25)
    assert len(kindle.commands()) == sent, "the music was touched"


def waits_for_wifi_before_starting_the_player(kindle):
    """Spotify's player never logs in if it was started without a connection."""
    kindle.set("offline")
    kindle.start()
    waiting = wait(lambda: steady(kindle.picture, 1.5) and kindle.picture(), "a message")
    kindle.screenshot("live-waiting")
    assert not kindle.lines("starts"), "the player was started without a connection"
    (kindle.state / "offline").unlink()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library", 15)
    wait(lambda: kindle.picture() != waiting, "the library on screen")
    kindle.set("offline")
    os.kill(int(kindle.lines("starts")[-1]), signal.SIGKILL)
    time.sleep(4)
    assert len(kindle.lines("starts")) == 1, "the player was restarted without a connection"
    (kindle.state / "offline").unlink()
    wait(lambda: len(kindle.lines("starts")) == 2, "the player again", 15)


def the_download_waits_for_wifi(kindle):
    """The Kindle's Wi-Fi comes back only some time after the cable has been unplugged."""
    (kindle.player / "soloist").unlink()
    kindle.set("offline")
    kindle.start()
    wait(lambda: steady(kindle.picture, 1.5) and kindle.picture(), "a message")
    kindle.screenshot("live-download-waiting")
    downloads = lambda: sum("soloist-builds" in r[1] for r in kindle.requests)
    assert downloads() == 0
    kindle.archive = offered_player(kindle)
    (kindle.state / "offline").unlink()
    wait(lambda: any("/me/playlists" in r[2] for r in kindle.requests), "the library by itself", 20)
    assert downloads() == 1


def account_without_premium(kindle):
    kindle.free_account = True
    library_to_music(kindle)
    time.sleep(0.5)
    kindle.screenshot("live-not-premium")
    assert kindle.process.poll() is None


def report_holds_nothing_private(kindle):
    playing(kindle)
    subprocess.run([PROGRAM, "report"], env=kindle.environment, check=True)
    text = (kindle.drive / "report.txt").read_text()
    for secret in ("Paper Lanterns", "Marlow", "refresh-1", "access-1", "client-1", "spotify:"):
        assert secret not in text, secret
    assert "Sound goes to: Bluetooth" in text and "Playing" in text, text


FRESH = {
    first_start, installed_from_a_computer, the_installers_sign_in_is_used_first, the_installers_sign_in_waits_for_wifi,
    a_wrong_key_keeps_the_sign_in,
}
SCENARIOS = [
    value for name, value in list(globals().items())
    if callable(value) and getattr(value, "__code__", None)
    and value.__code__.co_varnames[:1] == ("kindle",) and name not in (
        "with_port", "on_the_port", "loads_a_song", "looks", "rests", "programs", "playing", "silent", "spends", "song", "signs_in_on_a_mac", "asks_to_sign_in", "installed", "tap_book", "on_the_drive", "ends",
        "rows", "a_book", "offered_player", "without_player", "installed_with_a_sign_in",
    )
]
ALONE = [a_tap_is_answered_quickly, reading_costs_little, looking_for_usb_c_headphones_costs_little,
         controls_below_the_panel_cost_little]


def check(scenario):
    kindle, began = Kindle(signed_in=scenario not in FRESH), time.time()
    try:
        scenario(kindle)
        assert kindle.memory <= MOST_MEMORY, f"used {kindle.memory} MB of memory"
        took = f"{time.time() - began:.1f} s, {kindle.memory} MB"
        print(f"ok    {scenario.__name__} ({took})", flush=True)
        kindle.close()
        shutil.rmtree(kindle.root)
        return True
    except Exception:
        report = [f"FAIL  {scenario.__name__}, files in {kindle.root}", traceback.format_exc()]
        errors = kindle.root / "errors"
        report.append(errors.read_text()[-600:] if errors.exists() else "")
        print("\n".join(report), flush=True)
        kindle.screenshot(f"failed-{scenario.__name__}")
        kindle.close()
        return False


def main():
    chosen = [s for s in SCENARIOS if not sys.argv[2:] or s.__name__ in sys.argv[2:]]
    # Speed and effort are measured alone, so the other scenarios cannot change them.
    alone = [scenario for scenario in chosen if scenario in ALONE]
    with concurrent.futures.ThreadPoolExecutor(min(12, os.cpu_count())) as pool:
        results = list(pool.map(check, [s for s in chosen if s not in alone]))
    results += map(check, alone)
    print(f"{sum(results)} of {len(results)} scenarios passed")
    sys.exit(0 if results and all(results) else 1)


if __name__ == "__main__":
    main()
