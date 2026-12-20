#!/bin/sh
# Builds the Windows DLL in a container, and the Linux installer with the DLL inside. Both end up in dist/.
set -e
cd "$(dirname "$0")"
podman image exists hns-mp-build || podman build -t hns-mp-build -f build/Containerfile build
podman run --rm --security-opt label=disable -v "$PWD":/src -v hns-mp-cargo:/root/.cargo hns-mp-build \
  cargo build --release -p hns-mp --target x86_64-pc-windows-gnu --target-dir target/windows
mkdir -p dist
dll=target/windows/x86_64-pc-windows-gnu/release/XAPOFX1_5.dll
cp "$dll" dist/
{ sed "s/@SHA@/$(sha256sum < "$dll" | cut -d' ' -f1)/" tools/install.sh; cat "$dll"; } > dist/hide-and-seek-multiplayer-linux.sh
chmod +x dist/hide-and-seek-multiplayer-linux.sh
