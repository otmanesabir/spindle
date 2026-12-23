#!/usr/bin/env python3
"""Puts together what a release needs. usage: release.py <spindle-kindle.zip> <output folder>

The installer gets the address and the checksum of the package of the same version, so one command
downloads both and nothing else is trusted.
"""

import hashlib
import pathlib
import re
import shutil
import sys
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
REPOSITORY = "https://github.com/otmanesabir/spindle"


def main():
    package, folder = map(pathlib.Path, sys.argv[1:3])
    version = re.search(r'^version = "([\d.]+)"$', (ROOT / "Cargo.toml").read_text(), re.M)[1]
    checksum = hashlib.sha256(package.read_bytes()).hexdigest()
    installer = (ROOT / "kindle/install.pl").read_text()
    for line, value in {
        "my $address = '';": f"my $address = '{REPOSITORY}/releases/download/v{version}/{package.name}';",
        "my $checksum = '';": f"my $checksum = '{checksum}';",
    }.items():
        if installer.count(line) != 1:
            sys.exit(f"install.pl no longer has the line {line}")
        installer = installer.replace(line, value)
    with zipfile.ZipFile(package) as files:
        for name in files.namelist():
            if str(pathlib.Path.home()).encode() in files.read(name):
                sys.exit(f"{name} names a folder of this computer")
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir(parents=True)
    shutil.copyfile(package, folder / package.name)
    (folder / "install.pl").write_text(installer)
    # What Spindle on a Kindle reads to see whether there is a newer version.
    (folder / "update.txt").write_text(f"{version} {checksum}\n")
    sums = [f"{hashlib.sha256(p.read_bytes()).hexdigest()}  {p.name}\n" for p in sorted(folder.iterdir())]
    (folder / "SHA256SUMS").write_text("".join(sums))
    print(f"v{version} in {folder}:\n{''.join(sums)}", end="")


main()
