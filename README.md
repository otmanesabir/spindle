<img src="assets/banner.png" alt="Spindle">

Spindle is a Spotify player for the Kindle Paperwhite. It streams over the Kindle's own Wi-Fi and
plays through Bluetooth or USB-C headphones, also while you read.

<img src="docs/images/playing.png" width="300" alt="Now playing: artwork, title and controls"> <img src="docs/images/library.png" width="300" alt="The library: a list of playlists">

**Early version.** Spindle plays music on one real Paperwhite 11. Sleep and battery life have not been
checked there yet. [What has been tested](docs/testing.md)

## What you need

- A Kindle Paperwhite from the table below, [jailbroken](https://kindlemodding.org/jailbreaking/) so that
  it opens scripts from its library
- Spotify Premium
- Bluetooth headphones, or [USB-C headphones](#usb-c-headphones)
- About 200 MB of free space
- A Mac or Linux computer for the installation ([Windows](docs/by-hand.md))

| Paperwhite | |
| --- | --- |
| 11th generation (2021), also Signature Edition | Tried on one, with firmware 5.19.2 |
| 10th generation (2018) | Not tried yet |
| 12th generation (2024), also Signature Edition | Not tried yet |
| 7th generation (2015) and older | Not possible: no Bluetooth |

## Install

Connect the Kindle and run this in a Terminal:

```
perl -e "$(curl -fsSL https://github.com/otmanesabir/spindle/releases/latest/download/install.pl)"
```

It opens the Spotify pages you need and copies Spindle to the Kindle. Then tap **Spindle** in the
Kindle's library, and choose it once as the device in the Spotify app on your phone.

Run the same command again to update, repair, sign in, change the key or remove Spindle. An AI agent
can guide you with [this skill](skills/install-spindle/SKILL.md).

## Use

- Press **✕** while music plays to keep listening while you read. Tap Spindle to come back.
- Swipe down from the top while a song is loaded, and Spindle's controls are below the Kindle's own
  panel. This is new and has not been tried on a real Kindle yet. It probably does not work in
  KOReader, which pauses the program that manages the Kindle's windows.
- Press **✕** while paused to end Spindle. In the background, it ends after ten quiet minutes.
- Music pauses when you change or lose headphones. Press play to go on.
- Music needs Wi-Fi. Spotify allows no downloads here.

### Updates over Wi-Fi

The installer asks whether you want them. We recommend no: then Spindle never replaces itself, and you
update with the installer. If you say yes, the library has an **Update Spindle** button.

### USB-C headphones

Experimental, and off unless you turn it on in the installer. It needs a Paperwhite 11 with
firmware 5.19.2, and loads a small add-on into the Kindle's kernel while headphones are connected.
Only Apple's EarPods have been tried. Support for the buttons on their cord is new and has not been
tried on a real Kindle yet. [How it works](docs/how-it-works.md#usb-c-headphones)

## Performance

Measured on a computer, without Spotify's player. A Kindle is much slower.

| | |
| --- | --- |
| Memory while playing | 6.4 MB |
| Processor time while playing | 5 ms each second |
| Processor time while paused | None |
| Press until the button reacts | 21 to 36 ms |

## More

[Troubleshooting](docs/troubleshooting.md) · [How it works](docs/how-it-works.md) ·
[Security](SECURITY.md) · [Contributing](CONTRIBUTING.md) · [Changes](CHANGELOG.md)

## Licence

[MIT](LICENSE), except the fonts (SIL Open Font License), the
[C library files](kindle/libraries.txt) and the [USB-C add-on](kindle/usb-c) (GPL-2.0). Spotify's
player is not included: the Kindle downloads it from Spotify, under Spotify's terms.

Spindle is not made or endorsed by Spotify or Amazon. Use it at your own risk.
