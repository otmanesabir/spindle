#!/usr/bin/env python3
"""Installs, updates and removes Spindle on a pretend Kindle drive.

usage: test.py <package folder> <spindle program for this computer> [shell command...]
"""

import os
import pathlib
import shutil
import subprocess
import sys
import tempfile

PACKAGE, PROGRAM = (pathlib.Path(p).resolve() for p in sys.argv[1:3])
SHELL = sys.argv[3:] or ["dash"]
APPLETS = "busybox" in " ".join(SHELL)


class Drive:
    def __init__(self):
        self.root = pathlib.Path(tempfile.mkdtemp(prefix="spindle-install-"))
        self.usb, self.home = self.root / "us", self.root / "local/spindle"
        self.home.parent.mkdir()
        (self.usb / "documents").mkdir(parents=True)
        (self.usb / "documents/A book.azw3").write_text("a book")
        self.copy()

    def copy(self):
        """What the owner does: copies both folders. The program is one this computer can run."""
        shutil.copytree(PACKAGE, self.usb, dirs_exist_ok=True)
        program = self.usb / "spindle/package/spindle"
        shutil.copyfile(PROGRAM, program)
        self.sums()

    def sums(self):
        package = self.usb / "spindle/package"
        listed = [line.split("  ")[1] for line in (package / "SHA256SUMS").read_text().splitlines()]
        sums = subprocess.run(["sha256sum", *listed], cwd=package, capture_output=True, check=True)
        (package / "SHA256SUMS").write_bytes(sums.stdout)

    def tap(self, *arguments, free=None):
        environment = {**os.environ, "SPINDLE_USB": str(self.usb), "SPINDLE_HOME": str(self.home)}
        if free is not None:
            tools = self.root / "tools"
            tools.mkdir(exist_ok=True)
            cases = "".join(f'case $3 in {k}) free={v};; esac\n' for k, v in free.items())
            (tools / "df").write_text(
                f"#!/bin/sh\nfree=9999999\n{cases}echo header\necho disk 1 1 $free 1% /\n"
            )
            (tools / "df").chmod(0o755)
            environment["PATH"] = f"{tools}:{environment['PATH']}"
        done = subprocess.run(
            [*SHELL, self.usb / "documents/Spindle.sh", *arguments],
            env=environment, capture_output=True, text=True, timeout=30,
        )
        return done.returncode, done.stdout + done.stderr

    def files(self):
        return sorted(str(p.relative_to(self.root)) for p in self.root.rglob("*")
                      if p.is_file() and p.parent.name != "tools")


def installs_and_removes_only_its_own_files(drive):
    code, text = drive.tap("install")
    assert code == 0, text
    assert (drive.home / "spindle").read_bytes() == PROGRAM.read_bytes()
    assert (drive.home / "player/libc.so.6").exists()
    assert drive.home.stat().st_mode & 0o777 == 0o700
    (drive.usb / "spindle/cache").mkdir()
    (drive.usb / "spindle/cache/music").write_text("x")
    (drive.usb / "spindle/my notes.txt").write_text("mine")
    code, text = drive.tap("uninstall")
    assert code == 0 and "removed" in text, text
    assert not drive.home.exists()
    assert drive.files() == ["us/documents/A book.azw3", "us/spindle/my notes.txt"], drive.files()


def a_dry_run_changes_nothing(drive):
    before = drive.files()
    for task in ("install", "uninstall"):
        code, text = drive.tap(task, "--dry-run")
        assert code == 0 and "would run" in text, text
    assert drive.files() == before and not drive.home.exists()


def a_second_tap_does_not_install_again(drive):
    drive.tap("install")
    marker = drive.home / "spindle"
    before = marker.stat().st_ino
    assert drive.tap("install")[0] == 0
    assert marker.stat().st_ino == before


def an_update_keeps_the_sign_in(drive):
    drive.tap("install")
    (drive.home / "account.json").write_text("signed in")
    (drive.home / "player/soloist").write_text("player")
    (drive.usb / "spindle/package/setup.txt").write_text("a newer version")
    drive.sums()
    code, text = drive.tap("install")
    assert code == 0, text
    assert (drive.home / "account.json").read_text() == "signed in"
    assert (drive.home / "player/soloist").read_text() == "player"
    installed, wanted = drive.home / "installed", drive.usb / "spindle/package/SHA256SUMS"
    assert installed.read_text() == wanted.read_text()


def a_damaged_copy_is_refused(drive):
    with open(drive.usb / "spindle/package/player/libc.so.6", "ab") as library:
        library.write(b"x")
    code, text = drive.tap("install")
    assert code == 1 and "Copy it to your Kindle again" in text, text
    assert not drive.home.exists()


def a_full_kindle_is_explained(drive):
    code, text = drive.tap("install", free={"*/us/*": 1000})
    assert code == 1 and "too full" in text, text
    assert not drive.home.exists()


def little_private_storage_uses_the_usb_folder(drive):
    code, text = drive.tap("install", free={"*/local*": 20000})
    assert code == 0, text
    assert (drive.usb / "spindle/player/libc.so.6").exists()
    assert not (drive.home / "player").exists()
    assert not (drive.usb / "spindle/player/test").exists()
    drive.tap("uninstall")
    assert drive.files() == ["us/documents/A book.azw3"], drive.files()


def an_odd_player_folder_is_never_deleted(drive):
    drive.tap("install")
    (drive.home / "player-folder").write_text(str(drive.usb / "documents"))
    drive.tap("uninstall")
    assert (drive.usb / "documents/A book.azw3").exists()


NEEDS_DF = {a_full_kindle_is_explained, little_private_storage_uses_the_usb_folder}
failures = 0
for name, scenario in list(globals().items()):
    if getattr(scenario, "__code__", None) and scenario.__code__.co_varnames[:1] == ("drive",):
        if APPLETS and scenario in NEEDS_DF:
            print(f"skip  {name}: this shell has its own df")
            continue
        drive = Drive()
        try:
            scenario(drive)
            print(f"ok    {name}")
            shutil.rmtree(drive.root)
        except AssertionError as error:
            failures += 1
            print(f"FAIL  {name}, files in {drive.root}\n{error}")
sys.exit(1 if failures else 0)
