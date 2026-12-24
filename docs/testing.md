# What has been tested

## On a real Kindle

One Paperwhite 11 with firmware 5.19.2. The first row is the version of 23 December 2026, the others are older:

| | |
| --- | --- |
| Playing music, through Apple's EarPods on USB-C | Works |
| Installing, starting, tapping and browsing the library | Works |
| Signing in on a Mac | Works |
| Left alone for ten minutes | Ran out of memory. Fixed since, and now a test |

Not confirmed yet: updating over Wi-Fi, the buttons on the EarPods, Bluetooth, reading while music plays, sleep, and battery
life.

Nothing has run on a Paperwhite 10 or 12. The tests below cover their screen sizes, and that Spindle
picks the newer sound program of the 12. Whether that program accepts Spindle's settings is not known.
Spotify's player starts on an emulated processor like that of the 10, but has not played there.

## On a computer

`make verify` runs the real program on x86 and emulated ARM, with stand-ins for the Kindle and Spotify.

| What | How |
| --- | --- |
| Using it, and everything that can go wrong | 100 scenarios in `app/tests/kindle/run.py`, on three screen sizes |
| Installing, updating and removing, with power or cable lost at every step | `kindle/test.py` and `kindle/test_install.py` |
| Controls below the Kindle's panel | `make windows`: the Kindle's own window manager, from a copy of its firmware |
| Sound passes through unchanged | `bridge/tests` |
| Every state of the parts that have one | TLA+ models in `models/`, checked with TLC |
| An hour of constant use, and twelve minutes alone | `make soak` and `make idle`: memory stays the same |
| The tests themselves | `make planted` plants 166 bugs, one at a time, and every bug is noticed |

`models/check.py` also compares the `Playback`, `Setup` and `Port` models with the program step by
step, and breaks each line of every model to see that the rules notice. Changes that make no
difference are explained in the `.survivors` files.
