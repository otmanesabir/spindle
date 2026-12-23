<img src="assets/icon.svg" width="96" height="96" alt="">

# Spindle

A small Spotify player for the Kindle Paperwhite. The Kindle streams over its own Wi-Fi and plays
through Bluetooth or USB-C headphones, also while you read.

<img src="docs/images/playing.png" width="300" alt="Now playing: artwork, title and controls"> <img src="docs/images/library.png" width="300" alt="The library: a list of playlists">

**Status: early.** Spindle has been installed and opened on one Paperwhite 11 with firmware 5.19.2.
Playing music there has not been confirmed yet. Everything else was tested on a computer, with the
Kindle's build in an emulator. [What has been tested](docs/testing.md) is exact about it.

## What you need

- A Kindle Paperwhite, 11th generation, that is already jailbroken and has a launcher that runs
  scripts from the library. [SpiderCat](https://kindlemodding.org/jailbreaking/SpiderCat/) installs one.
- Spotify Premium.
- Headphones: Bluetooth, paired in the Kindle's settings, or [USB-C](#usb-c-headphones).
- About 200 MB of free space on the Kindle.
- Once, for the installation: a Mac or Linux desktop and a USB cable.

## Install

Connect the Kindle, open a Terminal and run:

```
perl -e "$(curl -fsSL https://github.com/otmanesabir/spindle/releases/latest/download/install.pl)"
```

It looks at the Kindle before it changes anything, opens the Spotify pages you need, signs you in,
copies Spindle and ejects the Kindle. Then:

1. Unplug the Kindle and tap **Spindle** in its library.
2. In the Spotify app on your phone, choose **Spindle** as the device once.

Run the same command again to update, repair, sign in again, enter a new key, turn USB-C
headphones on or off, or remove Spindle. Removing deletes Spindle, Spotify's player and your sign-in, and nothing else.

An AI agent can guide you through it with [this skill](skills/install-spindle/SKILL.md). On Windows,
[install by hand](docs/by-hand.md).

## Use

- **✕ while music plays** closes the window and keeps the music. Read, and tap Spindle to return.
- **✕ while paused** ends Spindle. Closed or behind a book, it also ends by itself after ten
  minutes without music, because Spotify's player uses power even when it is quiet.
- Changing or losing headphones pauses the music. Press play to go on with the new ones.
- Close the cover and the music keeps playing.
- The volume begins at 30% each time Spindle starts.
- Music needs Wi-Fi. Spotify offers no downloads for players like this one, so there is no
  offline mode.

### USB-C headphones

The Kindle has no support for wired headphones, so Spindle adds it, without an adapter. It is off
unless you turn it on in the installer, and only works with firmware 5.19.2 on a Paperwhite 11.

**Experimental.** One pair, Apple's USB-C EarPods, has played a two-second tone on a real Kindle,
from a separate test program. Spindle's own version has only been tested on a computer. It loads a
small add-on into the Kindle's kernel and changes how the USB port works while headphones are
connected. Everything is put back when you unplug them or close Spindle, and after a crash. The
buttons on the cord do nothing yet. [How it works](docs/how-it-works.md)

## Speed, memory and battery

**These numbers come from a computer, not from a Kindle.** `make bench` measured them on an Intel
Xeon Gold 6142 with a stand-in for Spotify's player. A Kindle is much slower, and Spotify's own
player uses memory and power on top.

| Spindle on the computer | Result |
| --- | --- |
| Memory while playing | 6.4 MB |
| Processor time while playing, also behind a book | 5 ms each second |
| Wake-ups while playing, also behind a book | 52 to 54 each second |
| Processor time and wake-ups while paused | 0 |
| Start until the first screen shows | 344 to 395 ms |
| Press until the button reacts | 21 to 36 ms |
| Download, without Spotify's player | 2.1 MB |

On a real Paperwhite, a new screen was visible about half a second after a tap. Memory, processor
use and battery life have not been measured there.

## More

[When something goes wrong](docs/troubleshooting.md) ·
[How it works](docs/how-it-works.md) ·
[What has been tested](docs/testing.md) ·
[Security](SECURITY.md) ·
[Build and contribute](CONTRIBUTING.md) ·
[Changes](CHANGELOG.md)

## Licence

Spindle is under the [MIT licence](LICENSE). The fonts are under the SIL Open Font License, and the
package includes unchanged C library files from Debian ([details](kindle/libraries.txt)).
The add-on for USB-C headphones is a separate program under the [GPL-2.0](kindle/usb-c/COPYING), with
its [source](kindle/usb-c/port.c) next to it.

Spotify's player, Soloist, is not included. Each Kindle downloads it from Spotify, and it runs under
Spotify's terms, which you accept when you create its key. Spindle is not made or endorsed by
Spotify or Amazon. Jailbreaking a Kindle and running software on it is at your own risk.
