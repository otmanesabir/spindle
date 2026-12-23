#!/bin/sh
# Name: Uninstall Spindle
# Author: Removes Spindle and its sign-in
# usage: Uninstall Spindle.sh [--dry-run]

drive=${SPINDLE_USB:-/mnt/us}
home=${SPINDLE_HOME:-/var/local/spindle}
folder=$drive/spindle
dry=
[ "${1:-}" = --dry-run ] && dry=1

run() {
    if [ -n "$dry" ]; then
        echo "would run: $*"
    else
        "$@"
    fi
}

message="Spindle has been removed."
if "$home/spindle" version > /dev/null 2>&1; then
    run "$home/spindle" stop
    if ! run "$home/spindle" restore; then
        echo "A setting could not be put back. Restart your Kindle, then try again."
        exit 1
    fi
elif [ -d "$home" ]; then
    message="$message Restart your Kindle to put its settings back."
fi

# The player is in one of two places.
set -- "$drive/documents/Spindle.sh" "$drive/documents/Spindle.sh.new" "$drive/documents/._Spindle.sh" "$drive/documents/._Uninstall Spindle.sh" "$folder/package" "$folder/update" "$folder/player" "$folder/cache" \
    "$folder/test" "$folder/setup.txt" "$folder/setup.txt.new" "$folder/report.txt" "$folder/install.txt" \
    "$folder/Sign in to Spotify.command" \
    "$folder/sign-in-code.txt" "$folder/sign-in-code.txt.new" "$folder/sign-in.txt" "$folder/sign-in.txt.new" \
    "$folder/usb-c.txt" "$folder/usb-c.txt.new" "$folder/wifi-updates.txt" "$folder/wifi-updates.txt.new" "$folder"/._* "$folder/.DS_Store" \
    "$folder/Uninstall Spindle.sh" "$home"
for item in "$@"; do
    run rm -rf "$item"
done
run rmdir "$folder" 2> /dev/null
[ -n "$dry" ] && exit 0
sync

for item in "$@"; do
    if [ -e "$item" ]; then
        echo "Spindle could not be removed completely. $item is still there."
        exit 1
    fi
done
# The Kindle's shell reads a script while running it, so nothing may follow this line.
rm -f "$drive/documents/Uninstall Spindle.sh" && echo "$message"; exit
