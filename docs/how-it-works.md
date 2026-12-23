# How it works

```
Spotify ──Wi-Fi──► Soloist ──► libpulse.so.0 ──► spindle ──► GStreamer ──► Bluetooth
                  (Spotify's   (our bridge)     (our app)   (the Kindle's own)
                   player)
```

| Part | What it does |
| --- | --- |
| **Soloist** | Spotify's official player without a screen. It logs in, streams and decodes. |
| **bridge/** | Soloist looks for PulseAudio, which Kindles lack. This library takes its place and passes the sound to Spindle over a private socket. |
| **app/** | One program: screen, touch, library, sign-in, and the rules for when to pause, warn and sleep. |
| **kindle/** | The installer for the computer, and the scripts that install, update and remove everything on the Kindle. |

## Decisions

**Spotify's own player instead of a rebuilt one.** Unofficial players break when Spotify changes
something and may put an account at risk. The price: it expires after about three months, so Spindle
can fetch a new one, and it needs a key from the owner.

**Its own C library.** Soloist needs a newer one than the Kindle has. The package carries one and
starts Soloist with it by name, so no other program on the Kindle sees it.

**The Kindle's sound system.** Spindle hands sound to the `mixersink` that reads books aloud. It
handles Bluetooth, so Spindle needs no drivers.

**USB-C headphones.** The Kindle has no support for them, but its hardware can power them. This is
off unless the owner turns it on in the installer, and only works with the kernel of firmware 5.19.2
on a Paperwhite 11. While Spindle is open and nothing else is connected, it asks the port's chip to
look for headphones, once a second, which wakes the Kindle's processor once. Chargers and computers
are meant to work as before. Only when the chip reports something that takes power from the battery,
Spindle loads a small add-on into the kernel that turns the port around. It is checked against a
fixed checksum first. Sound then goes to `aplay`, because the Kindle's sound system does not notice
the headphones.

Every step is written down before it is made, and undone when the headphones are unplugged, a
charger or computer appears, Spindle ends or crashes, or the Kindle sleeps. After headphones or a
charger are unplugged, Spindle looks for headphones again by itself. Headphones that fail, or are
gone within five seconds three times in a row, are not tried again until you press play or wake the
Kindle. If a computer is plugged in within the second it takes to notice that headphones are gone,
it may have to be plugged in again. Headphones that ask for no battery power cannot work, and Spindle says so.

What a real Kindle has shown: one two-second tone on Apple's USB-C EarPods, from a separate program
that took the same steps in another order. Spindle's own version has only run on a computer, with a
stand-in for the port. The buttons on the cord do nothing yet. The add-on's source and its GPL-2.0
licence are in [kindle/usb-c](../kindle/usb-c).

**Two sign-ins.** Choosing Spindle in the Spotify app pairs the player. The
library needs a second sign-in, standard OAuth with PKCE, which only allows reading the library and
controlling playback. The Kindle's browser cannot show Spotify's page properly, so it opens on a
computer: Spindle keeps a secret on the Kindle and puts a small script with the link on the drive. The
installer reads the link from it, waits for Spotify's answer and saves the one-time code to the
drive. After you eject the Kindle, Spindle trades code and secret for the sign-in and deletes both files. The
installer does the same before Spindle has run, so it brings the secret along with the code
([what that means](../SECURITY.md)).

**A command instead of a file to open.** macOS [refuses to open a downloaded `.command`
file](https://developer.apple.com/forums/thread/127403), and Apple cannot check scripts in advance. A
command typed in the Terminal has no such hurdle. The installer is one Perl program, because Macs and Linux
desktops come with Perl.

**The installer cannot see everything.** Whether Spindle has taken the key is only stored on the
private part of the Kindle. So the installer writes the key before the package, and Spindle
deletes it: a package without a key means that it was taken.

**Little work, seldom.** Paused, Spindle does nothing until something happens. Playing, it wakes up
about 52 times a second, only to pass on sound, and starts no programs. Spotify's player wakes up
over 100 times a second even when paused, so Spindle ends it after ten quiet minutes out of sight.

**No offline mode.** Spotify's player only has a temporary cache, and its terms forbid keeping
copies. Spindle does not work around that.

**No interface toolkit.** Spindle draws the screen itself and speaks the few X11 messages it needs.
It redraws only what changed, which matters on e-ink.

**Tapping Spindle only asks.** A Kindle ends whatever a tapped book started when you go elsewhere.
So the player runs separately, and a small guard puts settings back if it crashes.

## Where things are

| Place | Contents |
| --- | --- |
| `/var/local/spindle` | Program, sign-in and log. Not visible over USB, readable only by its owner. |
| `/mnt/us/spindle` | Package, music cache, setup file, sign-in file and report. |

If the private storage is too small for Soloist, it goes into `/mnt/us/spindle/player`. Playing then
stops while the Kindle is connected to a computer.
