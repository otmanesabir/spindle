#!/bin/sh
# Name: Check Spindle
# Author: Test
#
# For the first try on a real Kindle: copy this into `documents` and tap it. It changes nothing.
# It writes what the Kindle can do to spindle/check.txt, plays a quiet tone, and then notes the
# battery and the work of each program once a minute for three hours in spindle/battery.txt.

drive=${SPINDLE_USB:-/mnt/us}
home=${SPINDLE_HOME:-/var/local/spindle}
folder=$drive/spindle
minutes=${1:-180}

show() {
    echo "$1: $("$@" 2>&1 | head -5 | tr '\n' ' ')"
}

sound() {
    lipc-get-prop com.lab126.audiomgrd audioOutputConnected
}

# Used processor time in hundredths of a second, sleeps, and memory in KB of one program.
work() {
    for status in /proc/[0-9]*/status; do
        process=${status%/status}
        tr '\0' ' ' 2> /dev/null < "$process/cmdline" | grep -q "$1" || continue
        [ "$process" = "/proc/$$" ] && continue
        cpu=$(sed 's/.*) //' "$process/stat" | awk '{ print $12 + $13 }')
        sleeps=$(cat "$process"/task/*/status | awk '/^voluntary/ { n += $2 } END { print n }')
        memory=$(awk '/^VmRSS/ { print $2 }' "$process/status")
        printf ' | %s %s %s %s' "$1" "$cpu" "$sleeps" "$memory"
    done
}

battery() {
    count=0
    echo "time, level, then name, processor time, sleeps and memory of each program"
    while [ "$count" -le "$minutes" ]; do
        printf '%s %s%%' "$(date +%H:%M)" "$(lipc-get-prop com.lab126.powerd battLevel)"
        for file in /sys/class/power_supply/*/current_now /sys/class/power_supply/*/charge_counter; do
            [ -r "$file" ] && printf ' %s=%s' "${file##*/}" "$(cat "$file")"
        done
        work "spindle run"
        work soloist
        work gst-launch
        echo
        count=$((count + 1))
        sleep 60
    done
}

if [ "$2" = battery ]; then
    battery > "$folder/battery.txt"
    exit
fi

mkdir -p "$folder"
{
    show cat /etc/prettyversion.txt
    echo "USB-C headphones allowed: $(devcap-get-feature -a usbaudio 2>&1)"
    echo "Sound goes to: $(sound)"
    echo "Bluetooth on: $(lipc-get-prop com.lab126.btfd BTstate 2>&1)"
    show df -k /var/local /mnt/us
    grep -E 'MemTotal|MemAvailable' /proc/meminfo
    "$home/spindle" tone && echo "The tone was accepted" || echo "The tone was refused"
} > "$folder/check.txt" 2>&1
setsid "$0" "$minutes" battery > /dev/null 2>&1 < /dev/null &
