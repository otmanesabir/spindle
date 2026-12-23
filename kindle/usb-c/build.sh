#!/bin/sh
# Rebuilds port.ko and compares it with the one that was tried on a Kindle.
# The bytes are the same with gcc 15.2.0. Spindle refuses a file with any other checksum.
# usage: build.sh [output]
set -e
cd "$(dirname "$0")"
out=${1:-port.ko}
arm-linux-gnueabihf-gcc -c -O2 -Wall -Wextra -marm -march=armv7-a+fp -mlong-calls -ffreestanding \
    -fno-pic -fno-common -fno-stack-protector -fno-unwind-tables -fno-asynchronous-unwind-tables \
    -fomit-frame-pointer -fno-ident port.c -o "$out"
echo "a022c4ccebde61279e93a466b0b53fbea7e0ba1d6aedf4bceed1da871f0d0ed5  $out" | sha256sum -c
