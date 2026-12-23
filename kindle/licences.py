#!/usr/bin/env python3
"""Collects the licences of everything that is compiled into Spindle's program and the bridge.

usage: licences.py <output file>
"""

import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGETS = ["armv7-unknown-linux-musleabihf", "armv7-unknown-linux-gnueabihf"]
MUSL = """musl libc is part of Spindle's program. MIT License.

Copyright © 2005-2020 Rich Felker, et al.

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or
substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT
NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT
OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
"""


def output(*command):
    return subprocess.run(command, cwd=ROOT, capture_output=True, text=True, check=True).stdout


def compiled_in():
    """Names and versions of the libraries that end up in the programs."""
    found = set()
    for target in TARGETS:
        lines = output("cargo", "tree", "--workspace", "--locked", "--target", target, "-e", "normal",
                       "--prefix", "none", "-f", "{p}").splitlines()
        found |= {tuple(line.split()[:2]) for line in lines if line.strip() and "(/" not in line}
    return {(name, version.lstrip("v")) for name, version in found}


def texts(folder):
    """The licence files, without Apache's where the owner may choose MIT or ISC instead."""
    files = sorted(p for p in folder.iterdir() if p.is_file() and
                   p.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE")))
    return [p for p in files if "APACHE" not in p.name.upper() or len(files) == 1]


def main():
    wanted = compiled_in()
    parts = ["Spindle's program contains these libraries.\n"]
    for package in json.loads(output("cargo", "metadata", "--format-version", "1", "--locked"))["packages"]:
        if (package["name"], package["version"]) not in wanted:
            continue
        wanted.remove((package["name"], package["version"]))
        files = texts(pathlib.Path(package["manifest_path"]).parent)
        if not files:
            sys.exit(f"{package['name']} has no licence file")
        parts.append(f"{'=' * 78}\n{package['name']} {package['version']} ({package['license']})\n{'=' * 78}\n")
        parts += [path.read_text(errors="replace").strip() + "\n" for path in files]
    if wanted:
        sys.exit(f"no source for {wanted}")
    rust = pathlib.Path(output("rustc", "--print", "sysroot").strip()) / "share/doc/rust"
    parts.append(f"{'=' * 78}\nThe Rust standard library (MIT OR Apache-2.0)\n{'=' * 78}\n")
    parts.append((rust.parent / "cargo/LICENSE-MIT").read_text().strip() + "\n")
    parts.append("Copyright (c) The Rust Project Contributors. Its own notices: "
                 "https://github.com/rust-lang/rust/blob/master/COPYRIGHT\n")
    parts.append(f"{'=' * 78}\nmusl (MIT)\n{'=' * 78}\n{MUSL}")
    pathlib.Path(sys.argv[1]).write_text("\n".join(parts))


main()
