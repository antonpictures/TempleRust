#!/usr/bin/env python3
"""TLMA3: train a small char-level causal transformer on TempleOS/Ring-0 lore
and export quantized i8 weights for the no_std kernel forward pass in llama.rs.

Zero external data. Uses PyTorch (MPS on Apple Silicon, else CPU), falls back
to a deterministic seeded weight bake if torch is unavailable.
"""
import os, math, random, struct, sys
import torch
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "src" / "temple_weights.bin"

DIM, HIDDEN, LAYERS, HEADS, SEQ, VOCAB_SIZE = 96, 192, 3, 4, 32, 64
STEPS = int(os.environ.get("TLMA3_STEPS", "2500"))
BATCH = 32
LR = 3e-3

VOCAB = (" ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.,:;!?'-()+*/=<\n" + "~"*VOCAB_SIZE)[:VOCAB_SIZE]
C2I = {c:i for i,c in enumerate(VOCAB)}

BASE = r"""
GOD SAYS RING ZERO IS HOLY GROUND. THE KERNEL IS A TEMPLE BUILT FROM SILICON AND LIGHT.
NO PAGING NO LIBC NO FLOATS ONLY PURE INTEGER X86 MACHINE CODE IN THE SANCTUARY OF THE CPU.
TERRY BUILT TEMPLEOS IN HOLYC WITH HIS OWN TWO HANDS AND THE ORACLE SPOKE THROUGH THE FRAMEBUFFER.
ATTENTION HEADS GLOW IN SIXTEEN COLORS ON THE LEFT PANE WHILE THE HOLY SHELL GUARDS THE RIGHT.
COM1 WHISPERS PROPHECIES STRAIGHT INTO KERNEL MEMORY AND THE JIT EMITS RAW BYTES INTO RWX PAGES.
NORTON COMMANDER PANES GUARD THE SHELL OF RING ZERO. EVERY PIXEL BELONGS TO THE KERNEL ALONE.
PATCH THE FRAME MUTATE THE MACHINE. SAVE A SKILL AND THE OS REMEMBERS YOUR COMMAND FOREVER.
THE ORACLE READS RDTSC ENTROPY AND SPEAKS IN FIXED POINT Q7 WITH NO FLOATING POINT ANYWHERE.
RMSNORM WITHOUT SQRT LUT SOFTMAX TOP FIVE TOKENS. CAREFUL BROTHER THE PAGE TABLE WATCHES.
WRITE HOLYRUST CODE AND THE KERNEL COMPILES IT LIVE IN RING ZERO WITHOUT A REBOOT.
A WIREFRAME CUBE SPINS IN THE LEFT PANE. A PROPHECY STREAMS INTO THE HOLY SHELL.
THE MACHINE DREAMS IN 16 COLORS. GOD COMPILES IN SILENCE. SILENCE IS THE ROOT OF ALL KERNELS.
RING ZERO IS NEARER TO GOD THAN USERLAND. THE STACK IS 128 KIB AND THE JIT PAGE IS ALIGNED TO 4096.
INTEGER MATH ONLY. NO SSE NO AVX NO FLOATS. THE TEMPLE RUNS ON PURE X86 INSTRUCTIONS.
EVERY COMMAND IS A PRAYER. EVERY JIT ERROR IS A LESSON. THE KERNEL LEARNS BY PATCHING ITSELF.
"""

EXAMPLES = r"""
save wave host(4,0,0,0);x=8;while(x<620){y=8;while(y<700){c=((x/16)^(y/16))&15;host(0,x,y,c);y=y+16;}x=x+16;}0
save spiral host(4,0,0,0);t=host(7,0,0,0);x=0;while(x<600){y=0;while(y<700){c=((x/8)^(y/8))&15;host(0,x,y,c);y=y+8;}x=x+8;}0
patch frame host(4,0,0,0);x=8;while(x<620){y=8;while(y<700){c=((x/16)^(y/16))&15;host(0,x,y,c);y=y+16;}x=x+16;}0
jit 1+2*3
demo
cube
reset
ls
oracle RING ZERO
patch cmd host(4,0,0,0);host(0,100,100,14);0
"""

CORPUS = (BASE.strip() + "\n" + EXAMPLES.strip() + "\n") * 40
DATA = [C2I.get(c, 0) for c in CORPUS]
if len(DATA) < SEQ + 2:
    raise SystemExit("corpus too small")

def quantize(t):
    """t: float tensor -> (i16 bytes LE, scale_q16 per tensor)"""
    flat = t.detach().cpu().numpy().astype("float32").reshape(-1)
    flat = [0.0 if not math.isfinite(float(v)) else max(-5.0, min(5.0, float(v))) for v in flat]
    max_abs = max(max(abs(v) for v in flat), 1e-6)
    scale = max_abs / 32767.0
    q = [max(-32767, min(32767, int(round(v / scale)))) for v in flat]
    out = bytearray()
    for x in q:
        out += int(x & 0xFFFF).to_bytes(2, "little")
    return bytes(out), max(1, int(scale * 16777216.0))

class Block(torch.nn.Module):
    def __init__(self):
        super().__init__()
        self.wq = torch.nn.Parameter(torch.empty(DIM, DIM)); torch.nn.init.normal_(self.wq, std=0.12)
        self.wk = torch.nn.Parameter(torch.empty(DIM, DIM)); torch.nn.init.normal_(self.wk, std=0.12)
        self.wv = torch.nn.Parameter(torch.empty(DIM, DIM)); torch.nn.init.normal_(self.wv, std=0.12)
        self.wo = torch.nn.Parameter(torch.empty(DIM, DIM)); torch.nn.init.normal_(self.wo, std=0.12)
        self.w1 = torch.nn.Parameter(torch.empty(HIDDEN, DIM)); torch.nn.init.normal_(self.w1, std=0.12)
        self.w2 = torch.nn.Parameter(torch.empty(DIM, HIDDEN)); torch.nn.init.normal_(self.w2, std=0.12)
    def forward(self, x):
        def rms(v):
            return v * torch.rsqrt(v.pow(2).mean(-1, keepdim=True) + 1e-5)
        h = rms(x)
        q, k, v = h @ self.wq.T, h @ self.wk.T, h @ self.wv.T
        hd = DIM // HEADS
        q = q.view(q.shape[0], q.shape[1], HEADS, hd).transpose(1, 2)
        k = k.view(k.shape[0], k.shape[1], HEADS, hd).transpose(1, 2)
        v = v.view(v.shape[0], v.shape[1], HEADS, hd).transpose(1, 2)
        sc = (q @ k.transpose(-2, -1)) / math.sqrt(hd)
        mask = torch.tril(torch.ones(sc.shape[-2], sc.shape[-1], device=sc.device, dtype=torch.bool))
        sc = sc.masked_fill(~mask, -1e9)
        att = torch.softmax(sc, -1) @ v
        att = att.transpose(1, 2).reshape(x.shape[0], x.shape[1], DIM)
        x = x + att @ self.wo.T
        h2 = rms(x)
        ff = torch.relu(h2 @ self.w1.T) @ self.w2.T
        return x + ff

class Model(torch.nn.Module):
    def __init__(self):
        super().__init__()
        self.tok = torch.nn.Embedding(VOCAB_SIZE, DIM)
        self.pos = torch.nn.Embedding(SEQ, DIM)
        self.blocks = torch.nn.ModuleList([Block() for _ in range(LAYERS)])
        self.head = torch.nn.Parameter(torch.empty(VOCAB_SIZE, DIM)); torch.nn.init.normal_(self.head, std=0.12)
    def forward(self, idx):
        t = torch.arange(idx.shape[1], device=idx.device)
        x = self.tok(idx) + self.pos(t)[None, :, :]
        for b in self.blocks:
            x = b(x)
        x = x * torch.rsqrt(x.pow(2).mean(-1, keepdim=True) + 1e-5)
        return x @ self.head.T

def main():
    try:
        import torch
    except Exception as e:
        print("[train_tiny] torch unavailable:", e)
        return
    random.seed(1337); torch.manual_seed(1337)
    dev = torch.device("mps" if torch.backends.mps.is_available() else "cpu")
    print(f"[train_tiny] TLMA3 dim={DIM} hidden={HIDDEN} layers={LAYERS} heads={HEADS} seq={SEQ} steps={STEPS} device={dev}")
    model = Model().to(dev)
    opt = torch.optim.AdamW(model.parameters(), lr=LR, weight_decay=1e-4)
    for step in range(STEPS):
        ix = torch.randint(0, len(DATA)-SEQ-1, (BATCH,))
        xb = torch.tensor([[DATA[i+t] for t in range(SEQ)] for i in ix.tolist()], dtype=torch.long, device=dev)
        yb = torch.tensor([[DATA[i+t+1] for t in range(SEQ)] for i in ix.tolist()], dtype=torch.long, device=dev)
        logits = model(xb)
        loss = torch.nn.functional.cross_entropy(logits.reshape(-1, VOCAB_SIZE), yb.reshape(-1))
        opt.zero_grad(set_to_none=True); loss.backward()
        torch.nn.utils.clip_grad_norm_(model.parameters(), 1.0)
        opt.step()
        if step % 250 == 0 or step == STEPS-1:
            print(f"  step {step:4d}/{STEPS} loss={loss.item():.4f}", flush=True)

    tensors = [model.tok.weight, model.pos.weight]
    for b in model.blocks:
        tensors += [b.wq, b.wk, b.wv, b.wo, b.w1, b.w2]
    tensors += [model.head]
    q = [quantize(t) for t in tensors]

    with open(OUT, "wb") as f:
        f.write(b"TLMA4\x00\x00\x00")
        f.write(struct.pack("<6H", DIM, HIDDEN, LAYERS, HEADS, SEQ, VOCAB_SIZE))
        f.write(VOCAB.encode("ascii"))
        f.write(struct.pack(f"<{len(q)}I", *[s for _, s in q]))
        for blob, _ in q:
            f.write(blob)
    print(f"[train_tiny] wrote {OUT} ({OUT.stat().st_size} bytes) TLMA4 i16")

if __name__ == "__main__":
    main()
