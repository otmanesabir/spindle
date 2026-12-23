# Installing by hand

This is for Windows, or when the installer cannot be used. On a Mac or Linux desktop
[the installer](../README.md#install) does all of this for you.

Download `spindle-kindle.zip` from [the latest release](https://github.com/otmanesabir/spindle/releases/latest).

1. Unzip `spindle-kindle.zip` and copy both folders inside it to your Kindle over USB.
2. Open `spindle/setup.txt` on your Kindle, follow its two steps and save it.
3. Eject the Kindle, tap **Spindle** in its library, and choose it once in the Spotify app on your phone.
4. To see your library, connect the Kindle again. On a Mac, open `spindle/Sign in to Spotify`, press
   Agree on Spotify's page and eject the Kindle. On Windows, open that file with Notepad, copy the
   address after `my $link =` into your browser and press Agree. The browser then fails to open a page
   at `127.0.0.1`. From its address, copy what is between `code=` and `&state` into a new file
   `spindle/sign-in-code.txt` on the Kindle, and eject it within a few minutes.

To remove it, copy `spindle/Uninstall Spindle.sh` into `documents` and tap it.
