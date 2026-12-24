ARM_LIBS := target/check/arm
ARM_RUN := qemu-arm -cpu cortex-a7 $(ARM_LIBS)/ld-linux-armhf.so.3 --library-path $(ARM_LIBS)
CLIENT_FLAGS := -Wall -Wextra -Werror -O1 bridge/tests/client.c -lm
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_GNUEABIHF_LINKER := arm-linux-gnueabihf-gcc
export CARGO_TARGET_ARMV7_UNKNOWN_LINUX_MUSLEABIHF_LINKER := rust-lld
export CC_armv7_unknown_linux_musleabihf := arm-linux-gnueabihf-gcc

.PHONY: windows sizes verify lint unit models bridge bridge-arm kindle kindle-arm package release installer planted soak idle bench

verify: lint unit models bridge bridge-arm kindle sizes kindle-arm installer

lint:
	cargo fmt --check
	cargo clippy -q --all-targets -- -D warnings
	shellcheck -s sh kindle/*.sh kindle/usb-c/*.sh tests/*.sh
	perl -wc "kindle/Sign in to Spotify.command"
	perl -wc kindle/install.pl

unit:
	cargo test -q

# Checks the TLA+ models, compares them with the program, and breaks them in every way it knows.
# check.py refuses a checker with an unexpected checksum.
TLA := target/tla2tools-1.8.0.jar
$(TLA):
	@mkdir -p target
	curl -sSfL -o $@.new https://github.com/tlaplus/tlaplus/releases/download/v1.8.0/tla2tools.jar
	mv $@.new $@

# MODELS="Setup Playback" checks only those.
models: $(TLA)
	python3 models/check.py $(TLA) $(MODELS)

bridge:
	cargo build -q --release -p spindle-bridge
	@mkdir -p target/check
	cc -o target/check/client $(CLIENT_FLAGS)
	python3 bridge/tests/run.py target/check/client target/release/libpulse.so

bridge-arm:
	cargo build -q --release -p spindle-bridge --target armv7-unknown-linux-gnueabihf
	@mkdir -p target/check/include
	@ln -sfn "$$(pkg-config --variable=includedir libpulse)/pulse" target/check/include/pulse
	python3 kindle/package.py libraries $(ARM_LIBS)
	@chmod +x $(ARM_LIBS)/ld-linux-armhf.so.3
	arm-linux-gnueabihf-gcc -Itarget/check/include -D_FILE_OFFSET_BITS=64 -D_TIME_BITS=64 -o target/check/client-arm $(CLIENT_FLAGS)
	python3 bridge/tests/run.py $(ARM_RUN) target/check/client-arm target/armv7-unknown-linux-gnueabihf/release/libpulse.so

kindle:
	cargo build -q -p spindle
	python3 app/tests/kindle/run.py target/debug/spindle

# The same on the screens of the Paperwhite 10 and 12.
sizes:
	cargo build -q -p spindle
	SPINDLE_TEST_SIZE=1072x1448 python3 app/tests/kindle/run.py target/debug/spindle
	SPINDLE_TEST_SIZE=1272x1696 python3 app/tests/kindle/run.py target/debug/spindle

# The same scenarios with the program that goes on the Kindle, in an emulated processor.
kindle-arm:
	cargo build -q -p spindle --target armv7-unknown-linux-musleabihf
	@mkdir -p target/check
	@printf '#!/bin/sh\nexec qemu-arm -cpu cortex-a7 "%s" "$$@"\n' "$(CURDIR)/target/armv7-unknown-linux-musleabihf/debug/spindle" > target/check/spindle-arm
	@chmod +x target/check/spindle-arm
	python3 app/tests/kindle/run.py target/check/spindle-arm

# The program must not tell in which folder it was built.
PLAIN := --config 'target.armv7-unknown-linux-musleabihf.rustflags=["--remap-path-prefix=$(HOME)=/build"]'
package:
	cargo build -q --release -p spindle --target armv7-unknown-linux-musleabihf $(PLAIN)
	cargo build -q --release -p spindle-bridge --target armv7-unknown-linux-gnueabihf
	python3 kindle/package.py target/armv7-unknown-linux-musleabihf/release/spindle target/armv7-unknown-linux-gnueabihf/release/libpulse.so target/spindle-kindle

# The files of a GitHub release, in target/release-files.
release: package
	python3 kindle/release.py target/spindle-kindle.zip target/release-files

# Set KINDLE_ROOT to an unpacked firmware to also use the Kindle's own shell.
installer: package
	cargo build -q -p spindle
	python3 kindle/test.py target/spindle-kindle target/debug/spindle
	python3 kindle/test_install.py
ifdef KINDLE_ROOT
	@mkdir -p target/check/kindle
	@ln -sfn $(KINDLE_ROOT)/lib target/check/kindle/lib
	@ln -sfn $(KINDLE_ROOT)/usr target/check/kindle/usr
	python3 kindle/test.py target/spindle-kindle target/debug/spindle qemu-arm -cpu cortex-a7 -L target/check/kindle $(KINDLE_ROOT)/bin/busybox sh
endif

# Needs KINDLE_ROOT, an unpacked firmware, for the Kindle's own window manager.
windows:
	cargo build -q -p spindle
	python3 tests/kindle-windows.py target/debug/spindle $(KINDLE_ROOT)

# An hour of constant use, watching memory, files and threads.
soak:
	cargo build -q -p spindle
	python3 app/tests/kindle/soak.py target/debug/spindle 60

# Leaves Spindle alone in every state for longer than the ten minutes after which it ends by itself.
idle:
	cargo build -q -p spindle
	python3 app/tests/kindle/idle.py target/debug/spindle 12

# Measures memory, effort and speed on this computer, with a stand-in for Spotify's player.
bench: package
	cargo build -q --profile bench-app -p spindle
	python3 app/tests/kindle/bench.py target/bench-app/spindle target/armv7-unknown-linux-musleabihf/release/spindle target/spindle-kindle.zip

# Plants bugs one at a time and checks that a test notices each.
planted: bridge
	python3 tests/planted.py
