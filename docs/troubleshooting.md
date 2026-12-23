# When something goes wrong

Running the installer again is always safe: it repairs Spindle and goes on where it stopped.

| What you see | What to do |
| --- | --- |
| Spindle is not listed in the Spotify app | Put the phone on the same Wi-Fi as the Kindle. Guest networks often keep devices apart. |
| Spindle does not open | Run the installer. `spindle/install.txt` on the Kindle says what went wrong. |
| **Spotify's player needs an update** | Press Update. Spotify stops each version after about three months. |
| The player didn't accept the key | In the installer, choose 4 and paste a new key. |
| The library asks you to sign in again | Run the installer. Music keeps playing without it. |
| **Sign-in didn't finish** | The code works for a few minutes only. Run the installer, then tap Spindle right after. |
| Spotify says **Invalid client** | In the installer, type `c` and enter the Client ID of your Spotify app. |
| Spotify says the redirect address is wrong | Add `http://127.0.0.1:8898/callback` to your app on developer.spotify.com/dashboard. |
| **Spotify does not allow this for your account** | Sign in with the account that created the Spotify app. |
| **Terminal may not look at the Kindle** | On a Mac, open System Settings, Privacy & Security, Files and Folders, and allow Removable Volumes for Terminal. |
| The Kindle is short of free space | Delete something. If you filled the Kindle before the jailbreak, [its guide](https://kindlemodding.org/jailbreaking/SpiderCat/) says when those files may go. |
| USB-C headphones stay silent | Choose 3 in the installer to turn them on, and press play with the headphones plugged in. Not every pair works. |
| The Kindle behaves oddly | Hold the power button for 40 seconds to restart it. Spindle changes no system files. |

For anything else, press **Save a report** in Spindle if it offers that, and
[open an issue](https://github.com/otmanesabir/spindle/issues) with `spindle/report.txt`. It holds no names, songs or sign-in details.
