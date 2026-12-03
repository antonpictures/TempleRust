# TempleRust

**TempleRust** is an x86-64 ring-0 operating system written in `no_std` Rust, combining the minimalist spirit of Terry Davis's TempleOS with bare-metal JIT machine-code compilation, deterministic integer inference (`src/llama.rs`), and **ANTON-SIFTA cryptographic stigmergy** (`engine/sifta_scar.py`).

---

## Architecture Flow

```text
 [ Natural Prompt / .scar ] ──► [ Exorcist Pre-Gate ] ──► [ COM1 Bridge ]
                                                              │
 ┌────────────────────────────────────────────────────────────┘
 ▼
[ Ring-0 JIT Page ] ──► [ rdtsc Cycle & Pixel-Invariant Gate ]
                               │
                               ▼
                        [ Merkle Receipt Chain ] ──► [ Proof-of-Swimming ::SIG ]
```

- **Air-Gapped Ring 0**: Zero floats, zero heap allocation, no virtual file system, no network stack. The kernel image remains sealed at `0c3aca255...`.
- **Stigmergic Pheromones (`.scar`)**: Compilation faults leave decaying JSON scars (`P(t) = 0.999 * e^{-0.02888 * dt}`) on a shared host ledger.
- **Proof-of-Swimming (`::SIG`)**: Cross-model decentralized healing without chat history.

---

## Quickstart (Under 2 Minutes)

### Prerequisites
- Python 3.10+ with `Pillow` and `numpy`
- `qemu-system-x86_64`
- (Optional) Local Ollama running `eriktonon/bonsai-2-uncensored:9b` or similar model for natural-language JIT mutation.

### 1. Verify Instantly (No QEMU needed)
```bash
python3 -m engine.verify_chain --replay examples/sample_verified_run/replay.jsonl --scars examples/sample_verified_run/scars.jsonl --strict
```
*(Outputs `CHAIN_VERIFIED: frames=3 scars_healed=1 scars_bleeding=0`)*

### 2. Run All 20 Test Suites
```bash
./verify.sh
```

### 3. Boot the OS (Two Terminals)
**Terminal 1 (QEMU):**
```bash
./run.sh llm
```
**Terminal 2 (AI Bridge):**
```bash
python3 tools/llm_bridge.py --speak /tmp/temple-com1.sock
```
At `[mutate] >`, type `draw a circle`, `auto 3`, `swim`, `scars`, or games like `tictactoe`, `flapbat`, `maze`, `varoom`, `blocks`, `doodle`.

---

## License
Distributed under the **MIT License**. See `LICENSE` for details.
