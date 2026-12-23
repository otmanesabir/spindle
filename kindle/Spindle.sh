#!/bin/sh
# Name: Spindle
# Author: Music player
#
# Installs Spindle the first time it is tapped, and opens it every time.
# usage: Spindle.sh [open|install|uninstall] [--dry-run]

drive=${SPINDLE_USB:-/mnt/us}
home=${SPINDLE_HOME:-/var/local/spindle}
folder=$drive/spindle
package=$folder/package
# Spotify's player, a second copy while it is being updated, and some room to spare.
player_space=76000
music_space=130000

task=open
dry=
for argument in "$@"; do
    case $argument in
        --dry-run) dry=1 ;;
        *) task=$argument ;;
    esac
done

say() {
    echo "$1"
    [ -z "$dry" ] && [ -d "$folder" ] && echo "$1" >> "$folder/install.txt"
}

fail() {
    say "$1"
    exit 1
}

run() {
    if [ -n "$dry" ]; then
        echo "would run: $*"
    else
        "$@"
    fi
}

free() {
    df -P -k "$1" | awk 'NR == 2 { print $4 }'
}

# Spotify's player lives in the private folder if it fits. The USB folder is the second choice:
# it has more room, but playing stops when the Kindle is connected to a computer.
choose_player_folder() {
    if [ "$(free "$home")" -ge "$player_space" ]; then
        player=$home/player
        return
    fi
    player=$folder/player
    [ -n "$dry" ] && return
    mkdir -p "$player" && cp "$home/spindle" "$player/test" &&
        "$player/test" version > /dev/null 2>&1
    works=$?
    rm -f "$player/test"
    [ "$works" = 0 ] || fail "There is not enough room for Spotify's player in this Kindle's private storage."
    [ "$(free "$folder")" -ge $((player_space + music_space)) ] ||
        fail "Your Kindle is too full. Free about 200 MB, then tap Spindle again."
}

install() {
    [ -n "$dry" ] || rm -f "$folder/install.txt"
    (cd "$package" && sha256sum -c SHA256SUMS > /dev/null 2>&1) ||
        fail "The Spindle folder is incomplete. Copy it to your Kindle again."
    [ "$(free "$folder")" -ge "$music_space" ] ||
        fail "Your Kindle is too full. Free about 130 MB, then tap Spindle again."
    if [ -x "$home/spindle" ]; then
        run "$home/spindle" stop
    fi
    run mkdir -p "$home"
    run chmod 700 "$home"
    [ -n "$dry" ] && [ ! -d "$home" ] && home=$(dirname "$home")
    [ "$(free "$home")" -ge 8000 ] || fail "This Kindle's private storage is full."
    run cp "$package/spindle" "$home/spindle.new" || fail "Spindle could not be copied."
    run chmod 755 "$home/spindle.new"
    [ -n "$dry" ] || "$home/spindle.new" version > /dev/null || fail "Spindle does not run on this Kindle."
    run mv "$home/spindle.new" "$home/spindle"
    if [ -f "$home/player-folder" ]; then
        player=$(cat "$home/player-folder")
    else
        choose_player_folder
    fi
    run mkdir -p "$player"
    for file in "$package"/player/*; do
        name=${file##*/}
        run cp "$file" "$player/$name.new" || fail "Spindle could not be copied."
        run chmod 755 "$player/$name.new"
        run mv "$player/$name.new" "$player/$name"
    done
    [ -n "$dry" ] && return
    echo "$player" > "$home/player-folder"
    cp "$package/SHA256SUMS" "$home/installed"
    sync
}

uninstall() {
    if [ -x "$home/spindle" ]; then
        run "$home/spindle" stop
        run "$home/spindle" restore ||
            fail "A setting could not be put back. Restart your Kindle, then try again."
    fi
    [ -f "$home/player-folder" ] && player=$(cat "$home/player-folder")
    # Only ever a folder this script made.
    case ${player:-} in
        "$home/player" | "$folder/player") run rm -rf "$player" ;;
    esac
    run rm -rf "$home" "$folder/cache" "$package"
    for file in setup.txt report.txt install.txt "Uninstall Spindle.sh"; do
        run rm -f "$folder/$file"
    done
    run rmdir "$folder" 2> /dev/null
    run rm -f "$drive/documents/Spindle.sh" "$drive/documents/Uninstall Spindle.sh"
    [ -n "$dry" ] || sync
    echo "Spindle has been removed."
}

case $task in
    open | install)
        if [ -d "$package" ] && ! cmp -s "$package/SHA256SUMS" "$home/installed"; then
            install
        fi
        [ "$task" = install ] || [ -n "$dry" ] && exit 0
        [ -x "$home/spindle" ] || fail "Copy the spindle folder to your Kindle first."
        [ -f "$folder/setup.txt" ] || [ -f "$home/key-stored" ] ||
            cp "$package/setup.txt" "$folder/setup.txt"
        SPINDLE_PROGRAM=$(cat "$home/player-folder")
        export SPINDLE_PROGRAM SPINDLE_HOME="$home" SPINDLE_DRIVE="$folder"
        exec "$home/spindle" open
        ;;
    uninstall) uninstall ;;
    *) fail "usage: Spindle.sh [open|install|uninstall] [--dry-run]" ;;
esac
