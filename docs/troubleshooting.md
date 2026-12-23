# When something goes wrong

| What you see | What to do |
| --- | --- |
| **No sound. Check that your headphones are connected.** | Connect them in the Kindle's Bluetooth settings, then press play. |
| **Headphones disconnected** | Reconnect them and press play. Spindle never starts again by itself. |
| USB-C headphones stay silent | Run the installer again and turn them on; this needs firmware 5.19.2. Then open Spindle, plug them in and wait a few seconds. Headphones that take no power from the Kindle cannot work. Some pairs may not work at all, because only Apple's EarPods have been tried. |
| Music stops when you connect a computer | The Kindle gives its storage to the computer. Eject it and tap Spindle. |
| **Choose Spindle in Spotify**, but Spindle is not listed | Put the phone on the same Wi-Fi as the Kindle. Guest networks often keep devices apart. |
| **Spotify's player needs an update** | Press Update. Spotify stops each version after about three months. |
| The installer stops or the cable comes out | Run the same command again. It goes on where it was. |
| **Terminal may not look at the Kindle** | On the Mac, open System Settings, Privacy & Security, Files and Folders, and allow Removable Volumes for Terminal. |
| The Kindle is some MB **short of free space** | Delete something you no longer need. If you filled the Kindle to block updates before the jailbreak, [its guide](https://kindlemodding.org/jailbreaking/SpiderCat/) says when those files may go. |
| Spotify's player **didn't accept the key** | Run the installer again and paste a new key. |
| **Setup didn't finish** | The line below it says why. Usually the Kindle is full or offline. |
| **Waiting for Spotify** | Wi-Fi is off or still connecting. Spindle goes on by itself. |
| The installer says **This may be another Kindle than before** | Connect the Kindle you started with and run the command again. |
| Spotify says that the redirect address is wrong | Open your app on developer.spotify.com/dashboard and add `http://127.0.0.1:8898/callback`. |
| Spotify says **Invalid client**, or you deleted the Spotify app | In the installer, type `c` and enter the Client ID of your app. |
| **Another program on this Mac uses port 8898** | Close other sign-in windows, then try again. |
| **Sign-in didn't finish** | The code only works for a few minutes. Sign in again, then eject the Kindle and tap Spindle right after. |
| **The sign-in file couldn't be saved** | Free some space on the Kindle, eject it, then press Try again. |
| **Sign in to see your library** again | Spotify ends a sign-in after some months. Music keeps playing meanwhile. |
| **Your account needs Spotify Premium** | Spotify only plays through Spindle with a Premium subscription. |
| **Spotify does not allow this for your account** | Sign in with the account that created the Spotify app. |
| **Spotify's player keeps stopping** | Press **Save a report** and read `spindle/report.txt`. |
| Spindle does not open | Look in `spindle/install.txt`. Copying both folders again and tapping Spindle repairs it. |

The report has version numbers, memory, battery, where sound goes, whether USB-C headphones are
allowed and found, and when music started and stopped. It has no names, songs, network names or sign-in details.

If the Kindle ever behaves oddly, restart it: hold the power button for 40 seconds. Spindle changes
no system files. If it switched Bluetooth on and could not switch it off again, it does so the next
time it starts.
