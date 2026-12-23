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
| **kindle/** | Installs, updates and removes everything. |

## Decisions

**Spotify's own player instead of a rebuilt one.** Unofficial players break when Spotify changes
something and may put an account at risk. The price: it expires after about three months, so Spindle
can fetch a new one, and it needs a key from the owner.

**Its own C library.** Soloist needs a newer one than the Kindle has. The package carries one and
starts Soloist with it by name, so no other program on the Kindle sees it.

**The Kindle's sound system.** Spindle hands sound to the `mixersink` that reads books aloud. It
handles Bluetooth, so Spindle needs no drivers.

**Two sign-ins.** Choosing Spindle in the Spotify app pairs the player. The page in the browser is
standard OAuth with PKCE and only allows reading the library and controlling playback.

**No interface toolkit.** Spindle draws the screen itself and speaks the few X11 messages it needs.
It redraws only what changed, which matters on e-ink.

**Tapping Spindle only asks.** A Kindle ends whatever a tapped book started when you go elsewhere.
So the player runs separately, and a small guard puts settings back if it crashes.

## Where things are

| Place | Contents |
| --- | --- |
| `/var/local/spindle` | Program, sign-in and log. Not visible over USB, readable only by its owner. |
| `/mnt/us/spindle` | Package, music cache, setup file and report. |

If the private storage is too small for Soloist, it goes into `/mnt/us/spindle/player`. Playing then
stops while the Kindle is connected to a computer.
