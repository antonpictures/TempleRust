#!/bin/sh
# TEMPLE RUST — boot script.
# Default: -serial mon:stdio.  ./run.sh llm: -serial unix:/tmp/temple-com1.sock,server,nowait
set -eu
cd "$(dirname "$0")"

if [ ! -f target/temple-rust.img ]; then
    cargo kernel
    cargo +nightly image
fi

MODE="${1:-stdio}"
if [ "$MODE" = "llm" ]; then
    export TEMPLE_HIPPOCAMPUS=1
    export TEMPLE_HIPPOCAMPUS_VISION=1
    SOCK=/tmp/temple-com1.sock
    rm -f "$SOCK" 2>/dev/null || true
    echo "[run.sh] QEMU serial unix socket: $SOCK"
    rm -f /tmp/temple-mon.sock 2>/dev/null || true
    exec qemu-system-x86_64 \
        -drive format=raw,file=target/temple-rust.img,snapshot=on \
        -drive file="/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO",format=raw,if=ide,index=1,snapshot=on \
        -m 256M \
        -display cocoa,zoom-to-fit=on \
        -vga vmware \
        -qmp unix:/tmp/temple-mon.sock,server,nowait \
        -device ib700 \
        -serial unix:/tmp/temple-com1.sock,server,nowait
fi

exec qemu-system-x86_64 \
    -drive format=raw,file=target/temple-rust.img,snapshot=on \
        -drive file="/Users/ioanganton/Music/ANTON_SIFTA/temple os iso/TempleOS.ISO",format=raw,if=ide,index=1,snapshot=on \
        -m 256M \
    -display cocoa,zoom-to-fit=on \
    -no-reboot \
    -serial mon:stdio
