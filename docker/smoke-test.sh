#!/bin/sh
set -eu

test "$(uname -m)" = aarch64
test "$(dpkg --print-architecture)" = arm64
rustc --version
cargo --version
pkg-config --modversion alsa

workdir=$(mktemp -d)
trap 'rm -rf "$workdir"' EXIT

cat > "$workdir/main.rs" <<'RUST'
use std::io::{self, Write};

fn main() -> io::Result<()> {
    assert_eq!(std::env::consts::ARCH, "aarch64");
    // 100 ms of 48 kHz, 16-bit stereo PCM.
    io::stdout().write_all(&[0; 4_800 * 2 * 2])
}
RUST
rustc "$workdir/main.rs" -o "$workdir/pcm-probe"
"$workdir/pcm-probe" > "$workdir/silence.pcm"
aplay --quiet --device=null --file-type=raw --format=S16_LE \
    --channels=2 --rate=48000 "$workdir/silence.pcm"
printf '%s\n' 'ARM64 Rust and ALSA PCM smoke test passed.'
