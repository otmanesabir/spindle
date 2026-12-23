SYSROOT ?= $(HOME)/code/spindle-work/sysroot
ARM_LIBS := $(SYSROOT)/trixie/usr/lib/arm-linux-gnueabihf
ARM_RUN := qemu-arm -cpu cortex-a7 $(ARM_LIBS)/ld-linux-armhf.so.3 --library-path $(ARM_LIBS)
CLIENT_FLAGS := -Wall -Wextra -Werror -O1 bridge/tests/client.c -lm
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER := arm-linux-gnueabihf-gcc
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER := rust-lld
export CC_armv7_unknown_linux_musleabihf := arm-linux-gnueabihf-gcc

.PHONY: verify lint unit bridge bridge-arm kindle kindle-arm

verify: lint unit bridge bridge-arm kindle kindle-arm

lint:
	cargo fmt --check
	cargo clippy -q --all-targets -- -D warnings

unit:
	cargo test -q

bridge:
	cargo build -q --release -p spindle-bridge
	@mkdir -p target/check
	cc -o target/check/client $(CLIENT_FLAGS)
	python3 bridge/tests/run.py target/check/client target/release/libpulse.so

bridge-arm:
	cargo build -q --release -p spindle-bridge --target armv7-unknown-linux-gnueabihf
	@mkdir -p target/check
	arm-linux-gnueabihf-gcc -I$(SYSROOT)/pulse/usr/include -D_FILE_OFFSET_BITS=64 -D_TIME_BITS=64 -o target/check/client-arm $(CLIENT_FLAGS)
	python3 bridge/tests/run.py $(ARM_RUN) target/check/client-arm target/armv7-unknown-linux-gnueabihf/release/libpulse.so

kindle:
	cargo build -q -p spindle
	python3 app/tests/kindle/run.py target/debug/spindle

# The same scenarios with the program that goes on the Kindle, in an emulated processor.
kindle-arm:
	cargo build -q -p spindle --target armv7-unknown-linux-musleabihf
	@mkdir -p target/check
	@printf '#!/bin/sh\nexec qemu-arm -cpu cortex-a7 "%s" "$$@"\n' "$(CURDIR)/target/armv7-unknown-linux-musleabihf/debug/spindle" > target/check/spindle-arm
	@chmod +x target/check/spindle-arm
	python3 app/tests/kindle/run.py target/check/spindle-arm
