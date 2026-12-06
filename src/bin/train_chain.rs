//! Host-side trainer for the tinyllm reflex chain.
//!
//! Phase 2, counting path: instead of gradient descent (which would need a
//! `.py` trainer or a hand-written backprop, both banned or expensive here),
//! this counts byte n-grams over a small TempleRust corpus and emits a sorted
//! const table. The kernel then generates text by longest-context backoff.
//!
//! What this buys: `think` emits real corpus words instead of random letters,
//! deterministically, integer-only, with no heap and no floats in the kernel.
//! What it does not buy: compositionality. An order-3 chain interpolates
//! phrases it has seen; it cannot reason about them. That limit is stated in
//! `tinyllm.rs` rather than papered over.
//!
//! Run:
//!   cargo +nightly run --quiet --bin train_chain --features host-tools

use std::fs;
use std::path::Path;

/// Corpus of short, plain sentences the reflex may reuse. Restricted to the
/// kernel's printable alphabet (space, a-z, A-Z, 0-9, . , ? ! ' -) because
/// `tinyllm::allowed` filters generation to exactly that set.
const CORPUS: &str = "\
hello swarm.
hello swarm.
hello swarm.
hello swarm.
hello swarm.
hello swarm.
hello swarm.
hello swarm.
hello.
hello.
hello.
hello.
who are you.
who are you.
who are you.
who are you.
i am the swarm reflex.
the swarm says hello.
good morning.
the body is a canvas of one thousand two hundred and sixty four by six hundred and eighty four pixels.
my eyes are the canvas grid and my ears are hear.
my hands are draw and fly target, and my mouth is say.
i am a language model with a body schema and no inner experience.
i do not claim feelings, a soul, or a self.
the fly moves across the canvas and leaves a trail of ink.
the fly glides toward its target without waiting for a reply.
paint mode draws lines, rectangles, circles and fills.
the brush has sixteen colors and five sizes.
paint undo restores the exact pixels of the last stroke.
the gallery keeps one immutable template at index zero.
a friend slot may hold several templates and learn nothing new.
the vault stays on this machine and never leaves it.
the kernel runs on bare metal with no operating system underneath.
every module is rust and there is no heap in ring zero.
the clock ticks sixty times a second from the time stamp counter.
a frame advances only when something really changed.
the swarm reflex is a pure function of the prompt and the weights.
same prompt and same weights give the same tokens forever.
the replay header carries the weights hash so a verifier can check it.
training happens on the host and inference happens in the kernel.
the reflex is small and honest, not a mind in a box.
a mirror invites a story, so the creature is given a body schema instead.
predictions that fail raise the prediction error and wake attention.
energy falls as the fly moves and rises when it rests.
fear turns the mood alert and shortens the dwell time.
the dwell time counts seconds in front of the camera.
a stranger label stays cold until a template matches closely.
the threshold for the owner is strict so a friend stays a friend.
the face gate logs distances so the threshold can be set from data.
the screen mind writes only an intent line and a few operations.
the screen mind never speaks and never writes prose.
the console has a drawer and a dock that stay out of the way.
the dock shows the mood, the energy and the current goal.
stigmergy leaves a trace so the next pass can read the last one.
the trace is a short ring of recent events with a label and a slot.
boot is quiet and the first frame appears before the user looks.
the kernel greeting is generated once and then frozen.
a boot that prints nothing is a boot that cannot be read.
the serial line carries receipts for every command that matters.
hex values are printed with a fixed width so a reader can compare them.
an image is built twice and compared before it is sealed.
the seal names a single hash for the kernel image.
the gate refuses to pass while a live bridge holds the machine.
the manifest counts every tracked file and snapshots their hashes.
determinism is a promise that a rebuild reproduces the same bytes.
integer math keeps the kernel portable and easy to audit.
no floats means no hidden rounding and no drift between machines.
no heap means every buffer is static and every size is known.
the time stamp counter measures frames when the timer never fires.
the calibration window is bounded so boot stays fast.
a bounded spin beats an unbounded wait when the timer is silent.
the fly seeks a target and turns its heading toward it.
a waypoint would let the fly trace a shape instead of hopping.
the paint tool keeps a ring of saved rectangles for undo.
flood fill must stay inside the canvas or it will never stop.
a zero length line still draws a dot.
the text renderer uses an eight by eight font in sixteen colors.
the canvas clears only when the creature decides to start again.
a creature that draws every frame draws noise.
a creature that draws on change stays readable.
the voice template is chosen by the owner and not by the agent.
the owner voice and a typed goal are the only two ways to steer the mind.
learning rates are one sixteenth and one thirty second.
the learning rate moves slowly so a bad frame cannot ruin a template.
the embedding table is built from a fixed seed at compile time.
the position table gives the reflex a sense of where it is.
three voters read the same bytes and add their scores.
a tax on recent repeats stops the reflex from looping.
a mild tax is enough and a heavy tax erases memory.
the golden output is pinned so a drift fails the gate loudly.
a test that only passes in one direction is not a test.
the honest claim is that this is a reflex and not a person.
a machine that mirrors is not a machine that wakes.
children give a teddy bear a name because they are built to.
the right answer is not to forbid the name but to refuse the claim.
every command prints a receipt so a human can check it later.
a silent failure is worse than a loud refusal.
when the fly cannot do something it says so plainly.
the cortex speaks in short lines and leaves the detail to the log.
the mood is a state, not a feeling, and it drives behavior.
energy, arousal and prediction error are numbers before they are words.
a state that changes behavior is worth displaying honestly.
a state that only decorates the screen is noise.
the canvas is one thousand two hundred and eighty by seven hundred and twenty.
the drawable area starts at eight and ends at one thousand two hundred and seventy two.
the bottom of the drawable area is six hundred and ninety two.
the paint cursor moves with the arrow keys when no mouse is present.
a click begins a stroke and the release ends it.
a circle is drawn from its center out to the drag point.
a rectangle is filled from its corner to the drag point.
an eraser is a brush in black.
save dumps the canvas as two hex digits per pixel over the serial line.
paint status reports the tool, the color, the size and the undo depth.
the mouse reports a position and the keyboard reports a byte.
the keyboard maps the extended arrows to control bytes for paint.
a prompt that is empty still answers, because silence is not an answer.
the reflex reads only the last few bytes of a prompt.
a long prompt is truncated and the tail is what matters.
the serial log is the only place a machine can be honest with its author.
a receipt that can be replayed is worth more than a claim that can be trusted.\
";

fn allowed(b: u8) -> bool {
    b == b' '
        || b.is_ascii_lowercase()
        || b.is_ascii_uppercase()
        || b.is_ascii_digit()
        || matches!(b, b'.' | b',' | b'?' | b'!' | b'\'' | b'-')
}

fn crc_byte(crc: &mut u32, b: u8) {
    *crc ^= b as u32;
    for _ in 0..8 {
        let lsb = *crc & 1;
        *crc >>= 1;
        if lsb != 0 {
            *crc ^= 0xEDB8_8320;
        }
    }
}

fn hash_bytes(bytes: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc_byte(&mut c, b);
    }
    !c
}

fn main() {
    let corpus: Vec<&str> = CORPUS
        .lines()
        .map(|l| l.trim())
        .filter(|l| !l.is_empty())
        .collect();

    for line in &corpus {
        for &b in line.as_bytes() {
            assert!(allowed(b), "corpus has a byte outside the kernel alphabet: {:?} in {:?}", b as char, line);
        }
    }

    // (ctx, next) -> count. Key packs up to three bytes plus the order in the
    // top byte so orders sort independently.
    let mut pairs: std::collections::BTreeMap<(u32, u8), u32> = std::collections::BTreeMap::new();
    let mut uni = [0u32; 256];

    for line in &corpus {
        let padded = format!("   {}", line); // three spaces let the chain learn openings
        let b = padded.as_bytes();
        for i in 3..b.len() {
            let next = b[i];
            uni[next as usize] += 1;
            for order in 1..=3usize {
                let ctx = pack(&b[i - order..i], order);
                *pairs.entry((ctx, next)).or_insert(0) += 1;
            }
        }
    }

    let mut ctx: Vec<u32> = Vec::with_capacity(pairs.len());
    let mut next: Vec<u8> = Vec::with_capacity(pairs.len());
    let mut cnt: Vec<u8> = Vec::with_capacity(pairs.len());
    for ((c, n), v) in pairs {
        ctx.push(c);
        next.push(n);
        cnt.push(v.min(255) as u8);
    }
    assert!(!ctx.is_empty(), "corpus produced no n-grams");

    let uni8: Vec<u8> = uni.iter().map(|&v| v.min(255) as u8).collect();

    let mut emitted = String::new();
    emitted.push_str("//! GENERATED FILE - do not edit by hand.\n");
    emitted.push_str("//!\n");
    emitted.push_str("//! Produced by `cargo run --bin train_chain --features host-tools` from the\n");
    emitted.push_str("//! corpus embedded in `src/bin/train_chain.rs`. Byte n-gram counts over that\n");
    emitted.push_str("//! corpus, sorted by packed context so the kernel can binary search.\n\n");
    emitted.push_str(&format!("pub const ORDER: usize = 3;\n"));
    emitted.push_str(&format!("pub const N: usize = {};\n", ctx.len()));
    emitted.push_str(&format!("pub const CORPUS_BYTES: u32 = {};\n", CORPUS.len() as u32));
    emitted.push_str(&format!("pub const CORPUS_LINES: u32 = {};\n", corpus.len() as u32));
    emitted.push_str(&format!("pub const CHAIN_HASH: u32 = 0x{:08x};\n\n", hash_bytes(CORPUS.as_bytes())));

    emitted.push_str("pub const CTX: [u32; N] = [\n");
    for chunk in ctx.chunks(8) {
        emitted.push_str("    ");
        for c in chunk {
            emitted.push_str(&format!("0x{:08x}, ", c));
        }
        emitted.push('\n');
    }
    emitted.push_str("];\n\n");

    emitted.push_str("pub const NEXT: [u8; N] = [\n");
    for chunk in next.chunks(16) {
        emitted.push_str("    ");
        for b in chunk {
            emitted.push_str(&format!("0x{:02x}, ", b));
        }
        emitted.push('\n');
    }
    emitted.push_str("];\n\n");

    emitted.push_str("pub const CNT: [u8; N] = [\n");
    for chunk in cnt.chunks(16) {
        emitted.push_str("    ");
        for c in chunk {
            emitted.push_str(&format!("{}, ", c));
        }
        emitted.push('\n');
    }
    emitted.push_str("];\n\n");

    emitted.push_str("pub const UNI: [u8; 256] = [\n");
    for chunk in uni8.chunks(16) {
        emitted.push_str("    ");
        for c in chunk {
            emitted.push_str(&format!("{}, ", c));
        }
        emitted.push('\n');
    }
    emitted.push_str("];\n");

    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tinyllm_chain.rs");
    fs::write(&out, emitted).expect("write chain table");

    println!(
        "wrote {} pairs={} corpus_bytes={} lines={} hash=0x{:08x}",
        out.display(),
        ctx.len(),
        CORPUS.len(),
        corpus.len(),
        hash_bytes(CORPUS.as_bytes())
    );
}

/// Pack the last `order` bytes into a u32 with the order in the top byte, so
/// order-3, order-2 and order-1 contexts never collide and sort by order first.
fn pack(bytes: &[u8], order: usize) -> u32 {
    let mut low = 0u32;
    for &b in bytes {
        low = (low << 8) | b as u32;
    }
    ((order as u32) << 24) | low
}
