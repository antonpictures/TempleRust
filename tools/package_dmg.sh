#!/bin/sh
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-$ROOT/TempleRust.dmg}"
STAGE="$ROOT/.dmg-stage"
rm -rf "$STAGE"
mkdir -p "$STAGE"
cp -R ~/Desktop/TempleRust.app "$STAGE/" 2>/dev/null || true
cp "$ROOT/target/temple-rust.img" "$STAGE/" 2>/dev/null || true
cp "$ROOT/tools/llm_bridge.py" "$STAGE/" 2>/dev/null || true
cp "$ROOT/run.sh" "$STAGE/" 2>/dev/null || true
cat > "$STAGE/README.txt" <<'TXT'
TempleRust (toy Ring-0 stunt)
- Requires QEMU: brew install qemu
- Run TempleRust.app or: ./run.sh llm (COM1 unix socket /tmp/temple-com1.sock)
- Optional LLM bridge: python3 llm_bridge.py /tmp/temple-com1.sock (auto-detects installed Ollama model)
- Kernel boots with rotating 3D cube already active on the left pane
- In holy>: cube, oracle GOD SAYS, jit 1+2*3, save wave <code>, ls, wave, patch frame ..., reset
- TLMA4 weights: 3-layer DIM=96 transformer, i16 quantized, i64 Q15 residual stream, zero floats
- oracle GOD SAYS streams clean TempleOS prophecy with 4 live attention heatmaps
- evolve [steps]: stigmergic loop; bridge feeds [EVOLVE] + saved skills back to Ollama
- --speak: host-only macOS `say -v Zarvox` voices prophecies + skill saves (wired into TempleRust.app)
TXT
hdiutil create -volname "TempleRust" -srcfolder "$STAGE" -ov -format UDZO "$OUT"
# keep the double-clickable Desktop app byte-identical to the one inside the DMG
if [ -d "$HOME/Desktop" ] && [ -d "$STAGE/TempleRust.app" ]; then
    rm -rf "$HOME/Desktop/TempleRust.app"
    cp -R "$STAGE/TempleRust.app" "$HOME/Desktop/TempleRust.app"
    echo "[package_dmg] synced ~/Desktop/TempleRust.app with DMG bundle"
fi
echo "DMG: $OUT"
