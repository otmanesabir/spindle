#!/bin/sh
# Name: Spindle
# Author: Music player
#
# Installs or repairs Spindle if needed, then opens it.
# usage: Spindle.sh [open|install] [--dry-run]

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
    [ -d "$1" ] || set -- "$(dirname "$1")"
    df -P -k "$1" | awk 'NR == 2 { print $4 }'
}

# Writes a file in one step, so losing power never leaves half of it.
replace() {
    cat > "$1.new" && sync && mv "$1.new" "$1"
}

matches() {
    echo "$1  $2" | sha256sum -c > /dev/null 2>&1
}

# The program comes last in the list, so a list that was cut short is noticed.
whole_list() {
    grep -q '  spindle$' "$1" 2> /dev/null
}

# Sets where a file of the package is installed. Licences stay where they are.
place() {
    case $1 in
        *..*) return 1 ;;
        spindle | port.ko) file=$home/$1 ;;
        player/*) file=$player/${1#player/} ;;
        *) return 1 ;;
    esac
}

read_player_folder() {
    player=$(cat "$home/player-folder" 2> /dev/null)
    case $player in
        "$home/player" | "$folder/player") ;;
        *) player= && return 1 ;;
    esac
}

# Spotify's player lives in the private folder if it fits. The USB folder is the second choice:
# it has more room, but playing stops when the Kindle is connected to a computer.
choose_player_folder() {
    if [ -d "$home/player" ]; then
        player=$home/player
    elif [ -d "$folder/player" ]; then
        player=$folder/player
    elif [ "$(free "$home")" -ge "$player_space" ]; then
        player=$home/player
    else
        player=$folder/player
        [ -n "$dry" ] && return
        cp "$package/spindle" "$folder/test" && chmod 755 "$folder/test"
        "$folder/test" version > /dev/null 2>&1
        works=$?
        rm -f "$folder/test"
        [ "$works" = 0 ] ||
            fail "There is not enough room for Spotify's player in this Kindle's private storage."
        [ "$(free "$folder")" -ge $((player_space + music_space)) ] ||
            fail "Your Kindle is too full. Free about 200 MB, then tap Spindle again."
    fi
    [ -n "$dry" ] || echo "$player" | replace "$home/player-folder"
}

# Checks every installed file. New files wait next to the old ones until the list in `installed`
# asks for them, so an install that was interrupted is finished here.
finish() {
    read_player_folder && whole_list "$home/installed" || return 1
    while read -r sum name; do
        place "$name" || continue
        matches "$sum" "$file" && continue
        matches "$sum" "$file.new" && run mv "$file.new" "$file" || return 1
    done < "$home/installed"
}

remove_copies() {
    run rm -f "$home/spindle.new" "$home/port.ko.new"
    [ -z "$player" ] || run rm -f "$player"/*.new
}

copy() {
    run cp "$package/$1" "$file.new" || return 1
    run chmod 755 "$file.new"
    [ -n "$dry" ] || matches "$2" "$file.new"
}

install() {
    [ -n "$dry" ] || rm -f "$folder/install.txt"
    whole_list "$package/SHA256SUMS" ||
        fail "The Spindle folder is incomplete. Copy it to your Kindle again."
    (cd "$package" && sha256sum -c SHA256SUMS > /dev/null 2>&1) ||
        fail "The Spindle folder is incomplete. Copy it to your Kindle again."
    [ -f "$home/installed" ] || [ "$(free "$folder")" -ge "$music_space" ] ||
        fail "Your Kindle is too full. Free about 130 MB, then tap Spindle again."
    run mkdir -p "$home"
    run chmod 700 "$home"
    read_player_folder
    remove_copies
    [ "$(free "$home")" -ge 8000 ] || fail "This Kindle's private storage is full."
    [ -n "$player" ] || choose_player_folder || fail "This Kindle's private storage is full."
    run mkdir -p "$player"
    while read -r sum name; do
        place "$name" || continue
        matches "$sum" "$file" && continue
        if ! copy "$name" "$sum"; then
            remove_copies
            fail "Spindle could not be copied. Your Kindle may be too full."
        fi
    done < "$package/SHA256SUMS"
    [ -n "$dry" ] && return
    if [ -f "$home/spindle.new" ] && ! "$home/spindle.new" version > /dev/null; then
        remove_copies
        fail "Spindle does not run on this Kindle."
    fi
    [ -x "$home/spindle" ] && "$home/spindle" stop
    replace "$home/installed" < "$package/SHA256SUMS" ||
        fail "This Kindle's private storage is full."
    sync
    finish || fail "Spindle could not be installed. Tap it again."
    sync
}

case $task in
    open | install) ;;
    *) fail "usage: Spindle.sh [open|install] [--dry-run]" ;;
esac

result=0
if ! finish || { [ -d "$package" ] && ! cmp -s "$package/SHA256SUMS" "$home/installed"; }; then
    (install)
    result=$?
    # Whatever went wrong, a version that was working still opens.
    [ "$task" = install ] || [ -n "$dry" ] || finish || exit 1
fi
[ "$task" = install ] || [ -n "$dry" ] && exit "$result"

[ -f "$folder/setup.txt" ] || [ -f "$home/key-stored" ] ||
    printf '%s\n' "The steps are in setup.txt of the Spindle download." "" \
        "soloist_key =" "client_id =" > "$folder/setup.txt"
export SPINDLE_PROGRAM="$player" SPINDLE_HOME="$home" SPINDLE_DRIVE="$folder"
exec "$home/spindle" open
