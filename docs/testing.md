# What has been tested

Spindle has run on one real Kindle, a Paperwhite 11 with firmware 5.19.2, but music has **not** been
heard from it yet. What that Kindle showed so far:

| On the Kindle | Result |
| --- | --- |
| Installing, starting, drawing and tapping | Works |
| Signing in on a Mac | Works; showing the library afterwards has not been confirmed |
| Left alone for ten minutes | Failed: Spindle used up the memory and the Kindle ended it. Fixed since, and now a test |
| Sound over USB-C, tried with a separate program | Apple's USB-C EarPods played a two-second tone |

Everything below was tested on a computer.

| What | How | Result |
| --- | --- | --- |
| Rules for pausing, sleeping, battery and devices | Unit tests | Pass |
| Sound passes through unchanged | A tone through the bridge, on x86 and emulated ARM | Pass, within half a step of 16-bit |
| Start to finish, and everything that can go wrong | `app/tests/kindle/run.py`: the real program with stand-ins for the Kindle's tools and Spotify | Pass on x86 and emulated ARM |
| Headphones on Bluetooth and USB-C, connected, removed and swapped | The same, with stand-ins for the Kindle's sound service and its USB-C port | Pass |
| Tools of the Kindle that hang, fail, end or finish after Spindle was killed, and a cable that comes in the middle of setup | The same | Pass |
| Everything with a state or shared memory | `make models`, see below | Pass |
| Leaks in the bridge | 400 connections in a row, and valgrind | Threads, files and memory stay the same |
| What drains the battery | Wake-ups, processor time, writes and programs started | Paused: none. Playing: about 52 wake-ups a second, the same behind a book |
| Memory | The most Spindle uses in every scenario, which may not pass 40 MB | At most 13 MB |
| An hour of constant use | `make soak`: new songs with artwork, headphones swapped, the player killed | 10,218 actions without an error; memory stayed at about 11 MB, with 18 or 19 open files and 15 threads |
| Left alone for twelve minutes | `make idle`: nine states, such as paused, closed, behind a book, offline or signed out | Memory stays the same, and Spindle ends by itself after ten minutes where it should |
| The tests themselves | `tests/planted.py` plants 118 bugs, one at a time | Every bug is noticed |
| Install, update, repair, uninstall, full storage, damaged files, power lost at every step | `kindle/test.py`, also with the Kindle's own shell | Pass |
| The installer: a check, a first install, updates, repairs, a full or wrong Kindle, another Kindle connected halfway, wrong keys, a refused or skipped sign-in, the cable pulled at every step, removal | `kindle/test_install.py`, in a real terminal on Linux, with stand-ins for the drive, the browser and a Mac's programs | Pass |
| From the installer to the library | The real installer, then the real program with what it left, in `app/tests/kindle/run.py` | Pass |
| Spotify's player starts with the packaged C library | Emulated ARM, on a Linux 4.9 kernel like the Kindle's | Pass, up to waiting for pairing |

## Models

`models/` describes each part that has a state in [TLA+](https://lamport.azurewebsites.net/tla/tla.html),
and the TLC checker visits every state it can reach.

| Model | What it covers |
| --- | --- |
| `Playback` | Playing, pausing, headphones, other devices, staying awake, hiding and ending |
| `Setup` | The screens from the first start to music, updates, and a computer taking the drive |
| `Changes` | What Spindle switches on, and putting it back after a crash at any moment |
| `Player` | Starting, restarting and stopping Spotify's player |
| `Sink` | The Kindle's sound program refusing, ending or hanging |
| `SignIn` | Signing in through the drive or the installer, and keeping a sign-in that Spotify replaces |
| `BridgeObjects` | Memory shared with Spotify's player: who frees what, and when |
| `BridgeLoop` | Which thread runs the events of the player's main loop, and that none is left waiting |
| `BridgeSound` | Sound that is queued, paused, flushed or running out |
| `Installer` | Installing, updating and removing, with the power lost at any moment |
| `Port` | Turning the USB-C port around for headphones, and leaving it alone for chargers and computers |

A model is only worth something if it matches the program and would notice a mistake, so
`models/check.py` does two more things. It walks the real program through every state of `Playback`,
`Setup` and `Port` and fails unless both take exactly the same steps. And it breaks each line of a model in
every way it knows, and fails if the rules still hold. The few changes that make no difference are
listed in a `.survivors` file with the reason. The other models are matched to the program by
reading, and by the planted bugs that make the same mistakes there.

Only a real Kindle can show: sound over Bluetooth and USB-C, how the screen looks and how fast it reacts,
sleep and the closed cover, battery use, and Wi-Fi interruptions.
The installer as it is now has been run on Linux with stand-ins, never on a Mac or with a real Kindle.
How it tells the model and the jailbreak from the drive is untested on real hardware.
