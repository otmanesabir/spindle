# Spindle

A small Spotify player for the Kindle Paperwhite. The Kindle streams over its own Wi-Fi and plays
through Bluetooth headphones, or USB-C ones if the Kindle allows them. No phone or computer is involved once it is set up.

<img src="docs/images/playing.png" width="300" alt="Now playing: artwork, title and controls"> <img src="docs/images/library.png" width="300" alt="The library: a list of playlists">

**Status: not yet tried on a real Kindle.** It passes its tests on a computer, including with the
ARM build in an emulator. Do not count on it until this line changes.

## What you need

- Kindle Paperwhite, 11th generation, jailbroken, with a launcher that runs scripts from the
  library (SpiderCat installs one). Other models are untested.
- Spotify Premium.
- Bluetooth headphones paired in the Kindle's own settings. USB-C headphones are handled too, but
  Amazon switches them on per model and nobody has checked this one. An adapter for 3.5 mm plugs
  needs its own sound chip.
- About 200 MB of free space.

## Install

1. Unzip `spindle-kindle.zip` and copy both folders inside it to your Kindle over USB.
2. Open `spindle/setup.txt` on your Kindle, follow its two steps and save it.
3. Eject the Kindle and tap **Spindle** in your library.
4. Choose **Spindle** once in the Spotify app on your phone. Music you pick there plays now.
5. To see your library on the Kindle, sign in: connect it to a Mac and open
   `spindle/Sign in to Spotify`. Press Agree on Spotify's page and eject the Kindle.

To remove it, copy `spindle/Uninstall Spindle.sh` into `documents` and tap it. This deletes
Spindle, Spotify's player and your sign-in, and nothing else.

## Use

- **✕ while music plays** closes the window and keeps the music. Read, and tap Spindle to return.
- **✕ while paused** ends Spindle. Closed or behind a book, it also ends by itself after ten
  minutes without music, because Spotify's player uses power even when it is quiet.
- Changing or losing headphones pauses the music. Press play to go on with the new ones.
- Music needs Wi-Fi. Spotify offers no downloads for players like this one, so there is no
  offline mode.
- Close the cover and the music keeps playing.

[When something goes wrong](docs/troubleshooting.md) ·
[How it works](docs/how-it-works.md) ·
[Security](SECURITY.md) ·
[What has been tested](docs/testing.md)

## Build

Linux, with Rust from [rustup](https://rustup.rs), an ARM cross compiler, `qemu-user`, `xvfb`,
`xdotool`, `shellcheck` and Java. [The workflow](.github/workflows/verify.yml) lists the exact packages.

```
make verify    # every check that needs no Spotify account
make package   # target/spindle-kindle.zip
```

## Licence

MIT. The fonts are under the SIL Open Font License, and the package includes unchanged C library
files from Debian ([details](kindle/libraries.txt)). Spotify's player, Soloist, is not included:
each Kindle downloads it from Spotify and it runs under Spotify's terms.

Spindle is not made or endorsed by Spotify or Amazon.
