# When something goes wrong

| What you see | What to do |
| --- | --- |
| **No sound. Check that your headphones are connected.** | Connect them in the Kindle's Bluetooth settings, then press play. |
| **Headphones disconnected** | Reconnect them and press play. Spindle never starts again by itself. |
| USB-C headphones stay silent | Save a report. **USB-C headphones allowed: false** means this Kindle's software has them switched off. |
| Music stops when you connect a computer | The Kindle gives its storage to the computer. Eject it and tap Spindle. |
| **Choose Spindle in Spotify**, but Spindle is not listed | Put the phone on the same Wi-Fi as the Kindle. Guest networks often keep devices apart. |
| **Spotify's player needs an update** | Press Update. Spotify stops each version after about three months. |
| **Setup didn't finish** | The line below it says why. Usually the Kindle is full or offline. |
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
