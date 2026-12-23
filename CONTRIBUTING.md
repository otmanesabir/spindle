# Contributing

Reports from real Kindles help most: what you did, what happened, and the report that Spindle saves.
Please open an issue before a larger change.

## Build

Linux, with Rust from [rustup](https://rustup.rs), an ARM cross compiler, `qemu-user`, `xvfb`,
`xdotool`, `shellcheck` and Java. [The workflow](.github/workflows/verify.yml) lists the exact packages.

```
make package   # target/spindle-kindle and target/spindle-kindle.zip
make verify    # every check that needs no Spotify account
```

`perl kindle/install.pl --package target/spindle-kindle` installs what you built. `make -n` shows
the steps of a target, and each part of `verify` also runs alone, for example `make kindle`.

Longer checks are separate: `make soak` uses Spindle for an hour, `make idle` leaves it alone for
twelve minutes, `make planted` plants bugs and expects the tests to notice, and `make bench` measures.

## What to keep in mind

- No new library without a strong reason. Spindle only uses libraries for encryption.
- A fix comes with a test that fails without it. If it guards something that is easy to break again, add a
  bug to `tests/planted.py`.
- Paused, Spindle must not wake up at all. The scenarios measure this, and memory.
- Everything Spindle switches on is written down first and put back after a crash.
- Say "supported" only for what has run on a real Kindle.
- Never add Spotify's player, Amazon's files, keys, serial numbers or recordings.
- Commits follow [Conventional Commits](https://www.conventionalcommits.org).

## Release

Set the version in `Cargo.toml`, describe the changes in `CHANGELOG.md`, and run `make release`.
`target/release-files` then holds the four files of the release `v<version>`: the package, the installer that
knows its checksum, `update.txt`, in which Spindle looks for a newer version, and `SHA256SUMS`.
