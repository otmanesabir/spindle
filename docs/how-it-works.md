# How it works

```
Spotify ──Wi-Fi──► Soloist ──► libpulse.so.0 ──► spindle ──► headphones
                  (Spotify's   (our bridge)     (our app)
                   player)
```

| Part | What it does |
| --- | --- |
| **Soloist** | Spotify's official player without a screen. It logs in, streams and decodes. |
| **bridge/** | Takes the place of PulseAudio, which Kindles lack, and passes the sound to Spindle. |
| **app/** | Screen, touch, library, sign-in, and the rules for when to pause and sleep. |
| **kindle/** | The installer, and the scripts that run on the Kindle. |

**Spotify's own player.** Unofficial ones break when Spotify changes something. This one expires
after about three months, so Spindle can fetch a new one. It needs a newer C library than the
Kindle has. The package brings one that only Soloist uses.

**Bluetooth.** Sound goes to the `mixersink` that the Kindle reads books aloud with, through GStreamer
0.10 or, on newer Kindles, 1.0.

**The screen.** Spindle draws it without a toolkit and redraws only what changed.

**Two sign-ins.** Choosing Spindle in the Spotify app starts the player. The library needs OAuth as
well. The Kindle's browser cannot show Spotify's page, so the installer opens it on the computer and
leaves a one-time code on the drive.

**Power.** Paused, Spindle does nothing until something happens. Spotify's player keeps waking up,
so Spindle ends it after ten quiet minutes in the background.

**After a crash.** Everything Spindle switches on is written down first. A small guard puts it back.

## USB-C headphones

The Kindle has no support for wired headphones, but its hardware can power them. While Spindle is
open, it asks the port's chip once a second whether something wants power. If so, it loads an add-on
into the kernel that turns the port around, and plays through `aplay`.

It puts everything back when the headphones are unplugged, a charger or computer appears, the Kindle
sleeps, or Spindle ends or crashes. Then it looks for headphones again. Headphones that do not work
are not tried again until you press play or wake the Kindle.

If you swap headphones for a computer within a second, you may have to plug the computer in again.
Headphones that take no power from the Kindle cannot work.

Spindle also reads the buttons on the cord from the kernel, to play, pause and change the volume, also
while you read. It asks the kernel to keep them from other programs meanwhile. This has not been tried
on a real Kindle yet.

## Where things are

| Place | Contents |
| --- | --- |
| `/var/local/spindle` | Program, sign-in and log. Not visible over USB. |
| `/mnt/us/spindle` | Package, music cache, setup files and report. |
