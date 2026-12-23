# What has been tested

Spindle has **not** run on a real Kindle yet.

| What | How | Result |
| --- | --- | --- |
| Rules for pausing, sleeping, battery and devices | Unit tests | Pass |
| Sound passes through unchanged | A tone through the bridge, on x86 and emulated ARM | Pass, within half a step of 16-bit |
| Start to finish, and everything that can go wrong | `app/tests/kindle/run.py`: the real program with stand-ins for the Kindle's tools and Spotify | Pass on x86 and emulated ARM |
| Install, update, uninstall, full storage, damaged copy | `kindle/test.py`, also with the Kindle's own shell | Pass |
| Spotify's player starts with the packaged C library | Emulated ARM, Linux 4.9 as on the Kindle | Pass, up to waiting for pairing |

Only a real Kindle can show: sound over Bluetooth, how the screen looks and how fast it reacts,
sleep and the closed cover, the sign-in page in its browser, battery use, and Wi-Fi interruptions.
