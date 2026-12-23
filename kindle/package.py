#!/usr/bin/env python3
"""Builds the folder an owner copies to their Kindle, and a zip of it.

usage: package.py <spindle program> <libpulse.so.0> <output folder>
       package.py libraries <folder>     only fetches the C library files

Spotify's player needs a newer C library than the Kindle has. The files below are Debian's own
builds, fetched from Debian's permanent archive and checked against fixed checksums.
"""

import base64
import hashlib
import pathlib
import shutil
import subprocess
import sys
import tempfile
import urllib.request
import zipfile

ARCHIVE = "https://snapshot.debian.org/archive/debian/20261220T000000Z/pool/main/"
PACKAGES = {
    "g/glibc/libc6_2.41-12+deb13u5_armhf.deb": (
        "2061abc005d078226a3be33e11e2e422f712827833eedd81fae55b203f792604",
        ["ld-linux-armhf.so.3", "libc.so.6", "libm.so.6", "libpthread.so.0", "libdl.so.2",
         "librt.so.1", "libresolv.so.2"],
    ),
    "g/gcc-14/libatomic1_14.2.0-19_armhf.deb": (
        "e4a4dc17913ded43f2a8571f9c8c214d05534632fc5a41705d6b39acd8d5f4a4", ["libatomic.so.1"],
    ),
    "g/gcc-14/libgcc-s1_14.2.0-19_armhf.deb": (
        "25910c3a0bce3985e388de445244578b7922dc670c9bba1c8673779b89447873", ["libgcc_s.so.1"],
    ),
}
HERE = pathlib.Path(__file__).resolve().parent
CACHE = HERE.parent / "target/libraries"


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def fetch(name, wanted):
    """The checked archive. What was unpacked from it is never kept, because nothing would check it."""
    path = CACHE / pathlib.Path(name).name
    if not path.exists() or digest(path) != wanted:
        CACHE.mkdir(parents=True, exist_ok=True)
        with urllib.request.urlopen(ARCHIVE + name, timeout=60) as reply:
            path.write_bytes(reply.read())
    if digest(path) != wanted:
        path.unlink()
        sys.exit(f"{name} does not have the expected checksum")
    return path


def libraries(player):
    """Puts the C library files into a folder and returns their licences by name."""
    player.mkdir(parents=True, exist_ok=True)
    texts = {}
    for name, (wanted, files) in PACKAGES.items():
        archive = fetch(name, wanted)
        with tempfile.TemporaryDirectory() as unpacked:
            subprocess.run(["dpkg-deb", "-x", archive, unpacked], check=True)
            folder = pathlib.Path(unpacked)
            for file in files:
                shutil.copyfile((folder / "usr/lib/arm-linux-gnueabihf" / file).resolve(), player / file)
            texts |= {text.parent.name: text.read_bytes() for text in folder.glob("usr/share/doc/*/copyright")}
    return texts


def add_on(package, licences):
    """The add-on for USB-C headphones, with its source, which its licence asks for."""
    folder = HERE / "usb-c"
    if digest(folder / "port.ko") not in (HERE.parent / "app/src/port.rs").read_text():
        sys.exit("port.ko is not the add-on that Spindle accepts")
    version = subprocess.run(["arm-linux-gnueabihf-gcc", "-dumpfullversion"], capture_output=True, text=True).stdout
    if version.strip() == "15.2.0":
        subprocess.run(["sh", folder / "build.sh", CACHE / "port.ko"], check=True, stdout=subprocess.DEVNULL)
    else:
        print("port.ko was not rebuilt, because that takes gcc 15.2.0")
    shutil.copyfile(folder / "port.ko", package / "port.ko")
    (licences / "usb-c").mkdir()
    for path in folder.iterdir():
        if path.name != "port.ko":
            shutil.copyfile(path, licences / "usb-c" / path.name)


def main():
    if sys.argv[1] == "libraries":
        libraries(pathlib.Path(sys.argv[2]))
        return
    program, bridge, output = map(pathlib.Path, sys.argv[1:4])
    shutil.rmtree(output, ignore_errors=True)
    package = output / "spindle/package"
    player, licences = package / "player", package / "licences"
    licences.mkdir(parents=True)
    (output / "documents").mkdir()
    for name, text in libraries(player).items():
        (licences / f"{name}.txt").write_bytes(text)
    for text in (HERE / "licences").iterdir():
        shutil.copyfile(text, licences / text.name)
    subprocess.run([sys.executable, HERE / "licences.py", licences / "Rust-libraries.txt"], check=True)
    shutil.copyfile(bridge, player / "libpulse.so.0")
    shutil.copyfile(program, package / "spindle")
    for font in (HERE.parent / "app/assets").glob("*.txt"):
        shutil.copyfile(font, licences / font.name)
    shutil.copyfile(HERE.parent / "LICENSE", licences / "Spindle.txt")
    shutil.copyfile(HERE / "libraries.txt", licences / "Libraries.txt")
    add_on(package, licences)
    # The library shows this picture as the cover.
    icon = base64.b64encode((HERE.parent / "assets/icon-kindle.png").read_bytes()).decode()
    script = (HERE / "Spindle.sh").read_text()
    titled = script.replace("# Name: Spindle\n", f"# Name: Spindle\n# Icon: data:image/png;base64,{icon}\n", 1)
    assert titled != script
    (output / "documents/Spindle.sh").write_text(titled)
    shutil.copyfile(HERE / "Uninstall Spindle.sh", output / "spindle/Uninstall Spindle.sh")
    # Not in the package folder: the owner writes in it, and everything there has a checksum.
    shutil.copyfile(HERE / "setup.txt", output / "spindle/setup.txt")
    # Spindle.sh relies on the program being the last one.
    files = sorted(p for p in package.rglob("*") if p.is_file())
    sums = "".join(f"{digest(path)}  {path.relative_to(package)}\n" for path in files)
    (package / "SHA256SUMS").write_text(sums)
    archive = output.with_suffix(".zip")
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
        for path in sorted(p for p in output.rglob("*") if p.is_file()):
            # A fixed date, so the same source always gives the same file.
            entry = zipfile.ZipInfo(str(path.relative_to(output)), (2026, 1, 1, 0, 0, 0))
            entry.compress_type, entry.external_attr = zipfile.ZIP_DEFLATED, 0o644 << 16
            bundle.writestr(entry, path.read_bytes())
    print(f"{archive}: {archive.stat().st_size / 1e6:.1f} MB, sha256 {digest(archive)}")


main()
