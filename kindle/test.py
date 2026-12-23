#!/usr/bin/env python3
"""Installs, updates, repairs and removes Spindle on a pretend Kindle drive.

usage: test.py <package folder> <spindle program for this computer> [shell command...]
"""

import hashlib
import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

PACKAGE, PROGRAM = (pathlib.Path(p).resolve() for p in sys.argv[1:3])
SHELL = sys.argv[3:] or ["dash"]

# Says which release opened, and which libraries it was given.
STAND_IN = """#!/bin/sh
case $1 in
    version) echo {release} ;;
    open) echo "opened {release} with" $(cat "$SPINDLE_PROGRAM"/l*.[36] | sort -u) ;;
esac
"""
# The scripts run after these lines. The Kindle's shell prefers functions to its own commands too.
FREE = """
df() {{
    case $3 in
        */us*) free={usb} ;;
        *) free={private} ;;
    esac
    printf 'header\\ndisk 1 1 %s 1%% /\\n' $free
}}
"""
# Everything written after the last sync may be lost, so sync notes the time.
LOSE_POWER = """
step() {{
    echo step >> "{root}/steps"
    [ "$(wc -l < "{root}/steps")" -ne {at} ] || kill -9 0
}}
cp() {{ step; command cp "$@"; }}
mv() {{ step; command mv "$@"; }}
rm() {{ step; command rm "$@"; }}
cat() {{ step; command cat "$@"; }}
mkdir() {{ step; command mkdir "$@"; }}
rmdir() {{ step; command rmdir "$@"; }}
sync() {{ step; sleep 0.02; touch "{root}/synced"; sleep 0.02; }}
"""


class Drive:
    def __init__(self, release=1):
        self.root = pathlib.Path(tempfile.mkdtemp(prefix="spindle-install-"))
        self.usb, self.home = self.root / "us", self.root / "local/spindle"
        self.folder, self.package = self.usb / "spindle", self.usb / "spindle/package"
        self.book, self.setup = self.usb / "documents/Spindle.sh", self.folder / "setup.txt"
        self.home.parent.mkdir()
        (self.usb / "documents").mkdir(parents=True)
        (self.usb / "documents/A book.azw3").write_text("a book")
        self.copy(release)

    def copy(self, release):
        """What the owner does: copies both folders. Without a release it is the real package,
        with a program that this computer can run."""
        shutil.copytree(PACKAGE, self.usb, dirs_exist_ok=True)
        if release:
            (self.package / "spindle").write_text(STAND_IN.format(release=release))
            for library in (self.package / "player").iterdir():
                library.write_text(f"libraries {release}\n")
                if library.name not in ("ld-linux-armhf.so.3", "libc.so.6"):
                    library.unlink()
        else:
            shutil.copyfile(PROGRAM, self.package / "spindle")
        self.sums()

    def sums(self):
        listed = (self.package / "SHA256SUMS").read_text().splitlines()
        names = [line.split("  ")[1] for line in listed]
        names = [name for name in names if (self.package / name).exists()]
        sums = subprocess.run(["sha256sum", *names], cwd=self.package, capture_output=True,
                              check=True)
        (self.package / "SHA256SUMS").write_bytes(sums.stdout)

    def run(self, script, *arguments, before=""):
        start = ["-c", before + '\n. "$0"'] if before else []
        environment = {**os.environ, "SPINDLE_USB": str(self.usb), "SPINDLE_HOME": str(self.home)}
        done = subprocess.run(
            [*SHELL, *start, script, *arguments], env=environment, capture_output=True, text=True,
            timeout=60, start_new_session=True,
        )
        return done.returncode, done.stdout + done.stderr

    def tap(self, *arguments, usb=9999999, private=9999999, before=""):
        before += FREE.format(usb=usb, private=private)
        return self.run(self.book, *arguments, before=before)

    def uninstall(self, *arguments, before=""):
        shipped, tapped = (folder / "Uninstall Spindle.sh"
                           for folder in (self.folder, self.usb / "documents"))
        if shipped.exists():
            shutil.copyfile(shipped, tapped)
        return self.run(tapped, *arguments, before=before)

    def opens(self, release, **space):
        code, text = self.tap(**space)
        assert code == 0 and f"opened {release} with libraries {release}\n" in text, text
        return text

    def loses_power(self, at, act):
        """Ends the script before its nth command. Returns False if it was done before that."""
        (self.root / "steps").unlink(missing_ok=True)
        (self.root / "synced").touch()
        before = {path: path.stat().st_mtime_ns for path in self.root.rglob("*") if path.is_file()}
        code, _ = act(before=LOSE_POWER.format(root=self.root, at=at))
        synced = (self.root / "synced").stat().st_mtime_ns
        for path in (self.home.rglob("*"), self.folder.rglob("*")):
            for file in filter(pathlib.Path.is_file, path):
                written = file.stat().st_mtime_ns
                if code == -9 and written > synced and written != before.get(file):
                    os.truncate(file, file.stat().st_size // 2)
        return code == -9

    def files(self):
        return sorted(str(p.relative_to(self.root)) for folder in (self.usb, self.home)
                      for p in folder.rglob("*") if p.is_file())


def installs_and_removes_only_its_own_files(drive):
    drive.copy(None)
    code, text = drive.run(drive.book, "install")
    assert code == 0, text
    assert (drive.home / "spindle").read_bytes() == PROGRAM.read_bytes()
    assert (drive.home / "player/libc.so.6").exists()
    assert drive.home.stat().st_mode & 0o777 == 0o700
    (drive.folder / "cache").mkdir()
    (drive.folder / "cache/music").write_text("x")
    for name in ("Sign in to Spotify.command", "sign-in-code.txt", "sign-in.txt"):
        (drive.folder / name).write_text("x")
    for name in ("Sign in to Spotify.command", "setup.txt", "package", "Uninstall Spindle.sh"):
        (drive.folder / f"._{name}").write_text("x")
    (drive.folder / ".DS_Store").write_text("x")
    (drive.usb / "documents/Spindle.sh.new").write_text("x")
    (drive.usb / "documents/._Spindle.sh").write_text("x")
    (drive.usb / "documents/._Uninstall Spindle.sh").write_text("x")
    assert (drive.home / "port.ko").read_bytes() == (PACKAGE / "spindle/package/port.ko").read_bytes()
    for name in ("setup.txt.new", "sign-in.txt.new", "sign-in-code.txt.new", "usb-c.txt", "usb-c.txt.new",
                 "wifi-updates.txt", "wifi-updates.txt.new"):
        (drive.folder / name).write_text("x")
    (drive.folder / "my notes.txt").write_text("mine")
    code, text = drive.uninstall()
    assert code == 0 and "Spindle has been removed.\n" in text, text
    assert not drive.home.exists()
    assert drive.files() == ["us/documents/A book.azw3", "us/spindle/my notes.txt"], drive.files()


def a_dry_run_changes_nothing(drive):
    before = drive.files()
    code, text = drive.tap("install", "--dry-run")
    assert code == 0 and f"would run: cp {drive.package}/spindle {drive.home}/spindle.new" in text
    assert drive.files() == before and not drive.home.exists()
    drive.opens(1)
    before = drive.files()
    code, text = drive.uninstall("--dry-run")
    assert code == 0 and f"would run: rm -rf {drive.home}" in text, text
    (drive.usb / "documents/Uninstall Spindle.sh").unlink()
    assert drive.files() == before


def a_second_tap_does_not_install_again(drive):
    drive.opens(1)
    before = (drive.home / "spindle").stat().st_ino, (drive.home / "installed").stat().st_ino
    drive.opens(1)
    after = (drive.home / "spindle").stat().st_ino, (drive.home / "installed").stat().st_ino
    assert before == after


def an_update_keeps_the_sign_in(drive):
    drive.opens(1)
    (drive.home / "account.json").write_text("signed in")
    (drive.home / "key-stored").touch()
    (drive.home / "player/soloist").write_text("player")
    drive.copy(2)
    drive.opens(2)
    assert (drive.home / "account.json").read_text() == "signed in"
    assert (drive.home / "key-stored").exists()
    assert (drive.home / "player/soloist").read_text() == "player"
    assert not list(drive.home.rglob("*.new"))


def there_is_one_setup_file(drive):
    assert [str(p.relative_to(PACKAGE)) for p in PACKAGE.rglob("*setup*")] == ["spindle/setup.txt"]
    filled = drive.setup.read_text().replace("client_id =", "client_id = mine")
    drive.setup.write_text(filled)
    drive.opens(1)
    assert drive.setup.read_text() == filled
    drive.setup.unlink()
    drive.opens(1)
    assert "\nsoloist_key =\nclient_id =\n" in drive.setup.read_text()
    drive.setup.unlink()
    (drive.home / "key-stored").touch()
    drive.opens(1)
    assert not drive.setup.exists()


def a_damaged_copy_is_refused(drive):
    listed = drive.package / "SHA256SUMS"
    whole = listed.read_text()
    for text in ("", whole[:len(whole) // 2], whole[:whole.rindex("\n", 0, -1) + 1]):
        listed.write_text(text)
        code, text = drive.tap("install")
        assert code == 1 and "Copy it to your Kindle again" in text, text
    listed.write_text(whole)
    with open(drive.package / "player/libc.so.6", "ab") as library:
        library.write(b"x")
    code, text = drive.tap("install")
    assert code == 1 and "Copy it to your Kindle again" in text, text
    assert not drive.home.exists()


def nothing_is_installed_outside_its_folder(drive):
    """A list of files that was made to reach other places on the Kindle."""
    outside, name = drive.root / "etc/settings", "player/../../../etc/settings"
    outside.parent.mkdir()
    outside.write_text("the Kindle's")
    (drive.usb / "etc").mkdir()
    (drive.usb / "etc/settings").write_text("planted")
    listed = drive.package / "SHA256SUMS"
    (drive.package / "player").mkdir(exist_ok=True)
    line = hashlib.sha256(b"planted").hexdigest() + "  " + name + "\n"
    listed.write_text(line + listed.read_text())
    drive.tap("install")
    assert outside.read_text() == "the Kindle's"


def the_licences_are_complete(drive):
    folder = PACKAGE / "spindle/package/licences"
    for name, text in {
        "LGPL-2.1.txt": "END OF TERMS AND CONDITIONS", "GPL-3.txt": "END OF TERMS AND CONDITIONS",
        "GCC-Runtime-Library-Exception.txt": "No Weakening of GCC Copyleft", "libc6.txt": "GNU C Library",
        "usb-c/COPYING": "END OF TERMS AND CONDITIONS", "usb-c/port.c": "init_module", "usb-c/build.sh": "gcc",
        "Rust-libraries.txt": "ring", "Spindle.txt": "Copyright",
    }.items():
        assert text in (folder / name).read_text(), name


def only_checked_libraries_are_packaged(drive):
    """Files that were unpacked earlier may have been changed since."""
    here, copy = pathlib.Path(__file__).resolve().parent, drive.root / "source"
    (copy / "kindle").mkdir(parents=True)
    shutil.copyfile(here / "package.py", copy / "kindle/package.py")
    cache = copy / "target/libraries"
    cache.mkdir(parents=True)
    for archive in (here.parent / "target/libraries").glob("*.deb"):
        shutil.copyfile(archive, cache / archive.name)
        folder = cache / archive.stem / "usr/lib/arm-linux-gnueabihf"
        folder.mkdir(parents=True)
        for library in (PACKAGE / "spindle/package/player").iterdir():
            (folder / library.name).write_text("changed")
    subprocess.run([sys.executable, copy / "kindle/package.py", "libraries", copy / "out"], check=True)
    for library in (copy / "out").iterdir():
        assert library.read_bytes() == (PACKAGE / "spindle/package/player" / library.name).read_bytes(), library


def a_full_kindle_is_explained(drive):
    code, text = drive.tap("install", usb=1000)
    assert code == 1 and "too full" in text, text
    assert not drive.home.exists()


def an_update_needs_no_room_for_music(drive):
    drive.opens(1)
    drive.copy(2)
    drive.opens(2, usb=5000, private=9000)


def an_update_that_cannot_be_installed_opens_the_old_version(drive):
    drive.opens(1)
    drive.copy(2)
    drive.opens(1, private=1000)
    assert "storage is full" in (drive.folder / "install.txt").read_text()
    full = 'cp() { case $2 in *.new) echo half > "$2"; return 1 ;; esac; command cp "$@"; }'
    drive.opens(1, before=full)
    assert "could not be copied" in (drive.folder / "install.txt").read_text()
    assert not list(drive.home.rglob("*.new"))
    (drive.package / "spindle").write_text("#!/bin/sh\nexit 1\n")
    drive.sums()
    drive.opens(1)
    assert "does not run" in (drive.folder / "install.txt").read_text()
    (drive.package / "player/libc.so.6").unlink()
    drive.opens(1)
    assert "incomplete" in (drive.folder / "install.txt").read_text()
    assert drive.tap("install")[0] == 1
    drive.copy(2)
    drive.opens(2)
    assert not (drive.folder / "install.txt").exists()


def damaged_files_are_repaired(drive):
    drive.opens(1)
    folder = drive.home / "player"
    for private in (9999999, 20000):
        for file in (drive.home / "spindle", folder / "libc.so.6", drive.home / "installed"):
            for damage in (file.unlink, lambda: file.write_text("#!/bin/sh\necho damaged\n")):
                damage()
                drive.opens(1, private=private)
        drive.uninstall()
        drive.copy(1)
        drive.opens(1, private=20000)
        folder = drive.folder / "player"


def a_damaged_file_without_the_package_is_explained(drive):
    drive.opens(1)
    shutil.rmtree(drive.package)
    drive.opens(1)
    (drive.home / "player/libc.so.6").write_text("damaged")
    code, text = drive.tap()
    assert code == 1 and "Copy it to your Kindle again" in text and "opened" not in text, text


def little_private_storage_uses_the_usb_folder(drive):
    drive.opens(1, private=20000)
    assert (drive.folder / "player/libc.so.6").exists()
    assert not (drive.home / "player").exists()
    assert not (drive.folder / "test").exists()
    drive.uninstall()
    assert drive.files() == ["us/documents/A book.azw3"], drive.files()


def an_odd_player_folder_is_never_used(drive):
    for private, player in ((9999999, drive.home / "player"), (20000, drive.folder / "player")):
        drive.copy(1)
        drive.opens(1, private=private)
        (player / "soloist").write_text("player")
        for odd in ("", "/", str(drive.usb / "documents"), f"{player}/..", str(player)[:-3]):
            (drive.home / "player-folder").write_text(odd)
            drive.opens(1, usb=5000, private=20000)
            assert (drive.home / "player-folder").read_text() == f"{player}\n"
            assert sorted(p.name for p in (drive.usb / "documents").iterdir()) == \
                ["A book.azw3", "Spindle.sh"]
        (drive.home / "player-folder").write_text(str(drive.usb / "documents"))
        code, text = drive.uninstall()
        assert code == 0 and drive.files() == ["us/documents/A book.azw3"], drive.files()


def uninstalling_needs_nothing_else(drive):
    for missing in (drive.book, drive.package, drive.home / "spindle", drive.home):
        drive.copy(1)
        drive.opens(1)
        shutil.rmtree(missing) if missing.is_dir() else missing.unlink()
        code, text = drive.uninstall()
        assert code == 0 and "has been removed" in text, text
        assert drive.files() == ["us/documents/A book.azw3"], drive.files()


def what_could_not_be_removed_is_named(drive):
    for stuck in (drive.home, drive.package):
        drive.copy(1)
        drive.opens(1)
        refuse = f'rm() {{ case "$*" in *{stuck}*) return 1 ;; esac; command rm "$@"; }}'
        code, text = drive.uninstall(before=refuse)
        assert code == 1 and f"{stuck} is still there" in text, text
        assert "has been removed" not in text, text
    code, text = drive.uninstall()
    assert code == 0 and drive.files() == ["us/documents/A book.azw3"], text


def losing_power_while_installing_is_repaired(drive):
    at = 1
    while drive.loses_power(at, drive.tap):
        drive.opens(1)
        drive.uninstall()
        drive.copy(1)
        at += 1
    assert at > 10, at


def losing_power_while_updating_never_loses_spindle(drive):
    at = 1
    while True:
        drive.opens(1)
        (drive.home / "key-stored").touch()
        drive.copy(2)
        if not drive.loses_power(at, drive.tap):
            break
        # Without the package, whichever version is there has to be whole.
        kept = shutil.move(drive.package, drive.root / "kept")
        code, text = drive.tap(usb=0, private=0)
        assert code == 0 and any(f"opened {release} with libraries {release}\n" in text
                                 for release in (1, 2)), f"step {at}: {text}"
        shutil.move(kept, drive.package)
        drive.opens(2)
        assert (drive.home / "key-stored").exists()
        drive.uninstall()
        drive.copy(1)
        at += 1
    assert at > 10, at


def losing_power_while_removing_can_be_continued(drive):
    drive.opens(1)
    at = 1
    while drive.loses_power(at, drive.uninstall):
        code, text = drive.uninstall()
        assert code == 0 and "has been removed" in text, f"step {at}: {text}"
        assert drive.files() == ["us/documents/A book.azw3"], drive.files()
        drive.copy(1)
        drive.opens(1)
        at += 1
    assert at > 10, at


failures = 0
for name, scenario in list(globals().items()):
    if getattr(scenario, "__code__", None) and scenario.__code__.co_varnames[:1] == ("drive",):
        drive = Drive()
        try:
            scenario(drive)
            print(f"ok    {name}", flush=True)
            shutil.rmtree(drive.root)
        except (AssertionError, OSError) as error:
            failures += 1
            print(f"FAIL  {name}, files in {drive.root}\n{error}")
sys.exit(1 if failures else 0)
