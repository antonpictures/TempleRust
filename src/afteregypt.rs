//! AfterEgypt — Mount Horeb, the Burning Bush, and Terry's God-bit oracle.
//! Pure `#![no_std]`, zero heap, integer only. Grounded in TempleOS.ISO:
//! /Adam/God/HolySpirit.HC.Z  -> GOD_BAD_BITS=4, GodBitsIns(rdtsc >> 4)
//! /Adam/God/GodBible.HC.Z    -> GOD_GOOD_BITS=24, BiblePassage
//! /Adam/God/Vocab.DD.Z       -> God word bank (fallback table here).
//!
//! Serial receipts: [AFTEREGYPT] start / bush_oracle / rock / cloud / quit.

use crate::{console, keyboard, llama, serial};

const GOD_BAD_BITS: u32 = 4;
const FIFO_CAP: usize = 32;

static mut GOD_FIFO: [u8; FIFO_CAP] = [0; FIFO_CAP];
static mut GOD_SLOT: usize = 0;  // rotating 4-bit slot, 0..7
static mut GOD_FIFO_N: usize = 0; // bits currently held, 0..=32
static mut PIETY: i64 = 0;

/// Word bank: 128 evenly spaced entries sampled from Adam/God/Vocab.DD
/// (7,569 words), embedded here for the same fresh-clone reason as PASSAGES.
const WORDS: [&str; 128] = [
    "ABANDON", "ACCOMPLICES", "ADOPTED", "AGREE",
    "AMBROSIAN", "ANYTHING", "ARISETH", "ASSOCIATION",
    "AVERRED", "BASEST", "BEGINNING", "BETHINK",
    "BLEST", "BOWING", "BUILDER", "CANDLE",
    "CEASED", "CHECKING", "CLEANSED", "COMFORT",
    "COMPLETED", "CONFINE", "CONSPIRACY", "CONTRIBUTING",
    "COUNTED", "CROWN", "DARKSOMELY", "DEEDS",
    "DELUDING", "DESIROUS", "DIFFUSED", "DISCOVER",
    "DISPOSER", "DIVINATION", "DRAUGHT", "EACH",
    "EIGHTH", "ENCOURAGED", "ENQUIRE", "EQUIVALENT",
    "EXACTING", "EXISTENCE", "FABRIC", "FASTER",
    "FEVER", "FIT", "FOLDED", "FORGAVE",
    "FOURTHLY", "FUNDING", "GENTLE", "GLOWING",
    "GRATUITOUSLY", "GULF", "HARMONISING", "HEATED",
    "HIDEST", "HORTENSIUS", "IDOLS", "IMPOTENT",
    "INDIGESTED", "INJURES", "INTENT", "ISRAEL",
    "JUST", "LACK", "LEARNED", "LIGHTED",
    "LOATHED", "LOWLY", "MAN", "MAY",
    "MERRILY", "MISSING", "MOTHER", "MYSTIC",
    "NEW", "OBEDIENCE", "OIL", "ORNAMENTING",
    "PALACES", "PATIENTLY", "PERISHABLE", "PIECE",
    "PLEASURE", "POWER", "PREPARING", "PRIVILY",
    "PRONOUNCING", "PUNCTUATION", "QUITTING", "REASONING",
    "RECRUITING", "RELAPSETH", "RENT", "RESIDE",
    "REVEALEDST", "ROLLED", "SAILS", "SCHOLAR",
    "SEDUCTIVE", "SERVANT", "SHARPNESS", "SICKNESS",
    "SIX", "SNARE", "SORRY", "SPIRITUALLY",
    "STEAL", "STREAMS", "SUBJECTS", "SUGGESTION",
    "SWEETLYVAIN", "TEACHES", "THAGASTE", "THORNS",
    "TOLD", "TRANSITORY", "TRYING", "UNCONSCIOUS",
    "UNLIKELINESS", "UNWILLING", "VANITIES", "VICTORY",
    "WAIT", "WAY", "WHEREIN", "WILLS",
];

/// Passage bank generated from TempleOS's own Bible.TXT (100,117 lines) using
/// GodBible.HC's book-line table: 64 evenly spaced verses, embedded here as
/// tracked source because extracted_templeos/ is gitignored and a fresh clone
/// must still build the oracle.
const PASSAGES: [(&str, &str, &str); 64] = [
    ("GENESIS 1:1", "IN THE BEGINNING GOD CREATED THE HEAVEN AND THE", "EARTH."),
    ("GENESIS 21:5", "AND ABRAHAM WAS AN HUNDRED YEARS OLD, WHEN HIS", "SON ISAAC WAS BORN UNTO HIM."),
    ("GENESIS 34:30", "AND JACOB SAID TO SIMEON AND LEVI, YE HAVE", "TROUBLED ME TO MAKE ME TO STINK AMONG THE INHABI"),
    ("GENESIS 49:33", "AND WHEN JACOB HAD MADE AN END OF COMMANDING HIS", "SONS, HE GATHERED UP HIS FEET INTO THE BED, AND "),
    ("EXODUS 16:6", "AND MOSES AND AARON SAID UNTO ALL THE CHILDREN", "OF ISRAEL, AT EVEN, THEN YE SHALL KNOW THAT THE "),
    ("EXODUS 31:4", "TO DEVISE CUNNING WORKS, TO WORK IN GOLD, AND IN", "SILVER, AND IN BRASS, 31:5 AND IN CUTTING OF STO"),
    ("LEVITICUS 7:14", "AND OF IT HE SHALL OFFER ONE OUT OF THE WHOLE", "OBLATION FOR AN HEAVE OFFERING UNTO THE LORD, AN"),
    ("LEVITICUS 21:23", "ONLY HE SHALL NOT GO IN UNTO THE VAIL, NOR COME", "NIGH UNTO THE ALTAR, BECAUSE HE HATH A BLEMISH; "),
    ("NUMBERS 6:22", "AND THE LORD SPAKE UNTO MOSES, SAYING, 6:23", "SPEAK UNTO AARON AND UNTO HIS SONS, SAYING, ON T"),
    ("NUMBERS 21:6", "AND THE LORD SENT FIERY SERPENTS AMONG THE", "PEOPLE, AND THEY BIT THE PEOPLE; AND MUCH PEOPLE"),
    ("NUMBERS 35:22", "BUT IF HE THRUST HIM SUDDENLY WITHOUT ENMITY, OR", "HAVE CAST UPON HIM ANY THING WITHOUT LAYING OF W"),
    ("DEUTERONOMY 15:20", "THOU SHALT EAT IT BEFORE THE LORD THY GOD YEAR", "BY YEAR IN THE PLACE WHICH THE LORD SHALL CHOOSE"),
    ("DEUTERONOMY 32:44", "AND MOSES CAME AND SPAKE ALL THE WORDS OF THIS", "SONG IN THE EARS OF THE PEOPLE, HE, AND HOSHEA T"),
    ("JOSHUA 17:2", "THERE WAS ALSO A LOT FOR THE REST OF THE", "CHILDREN OF MANASSEH BY THEIR FAMILIES; FOR THE "),
    ("JUDGES 8:9", "AND HE SPAKE ALSO UNTO THE MEN OF PENUEL,", "SAYING, WHEN I COME AGAIN IN PEACE, I WILL BREAK"),
    ("RUTH 2:2", "AND RUTH THE MOABITESS SAID UNTO NAOMI, LET ME", "NOW GO TO THE FIELD, AND GLEAN EARS OF CORN AFTE"),
    ("1 SAMUEL 15:12", "AND WHEN SAMUEL ROSE EARLY TO MEET SAUL IN THE", "MORNING, IT WAS TOLD SAMUEL, SAYING, SAUL CAME T"),
    ("1 SAMUEL 30:18", "AND DAVID RECOVERED ALL THAT THE AMALEKITES HAD", "CARRIED AWAY: AND DAVID RESCUED HIS TWO WIVES."),
    ("2 SAMUEL 16:5", "AND WHEN KING DAVID CAME TO BAHURIM, BEHOLD,", "THENCE CAME OUT A MAN OF THE FAMILY OF THE HOUSE"),
    ("1 KINGS 5:5", "AND, BEHOLD, I PURPOSE TO BUILD AN HOUSE UNTO", "THE NAME OF THE LORD MY GOD, AS THE LORD SPAKE U"),
    ("1 KINGS 17:8", "AND THE WORD OF THE LORD CAME UNTO HIM, SAYING,", "17:9 ARISE, GET THEE TO ZAREPHATH, WHICH BELONGE"),
    ("2 KINGS 8:8", "AND THE KING SAID UNTO HAZAEL, TAKE A PRESENT IN", "THINE HAND, AND GO, MEET THE MAN OF GOD, AND ENQ"),
    ("2 KINGS 22:18", "BUT TO THE KING OF JUDAH WHICH SENT YOU TO", "ENQUIRE OF THE LORD, THUS SHALL YE SAY TO HIM, T"),
    ("1 CHRONICLES 12:14", "THESE WERE OF THE SONS OF GAD, CAPTAINS OF THE", "HOST: ONE OF THE LEAST WAS OVER AN HUNDRED, AND "),
    ("2 CHRONICLES 2:4", "BEHOLD, I BUILD AN HOUSE TO THE NAME OF THE LORD", "MY GOD, TO DEDICATE IT TO HIM, AND TO BURN BEFOR"),
    ("2 CHRONICLES 22:1", "AND THE INHABITANTS OF JERUSALEM MADE AHAZIAH", "HIS YOUNGEST SON KING IN HIS STEAD: FOR THE BAND"),
    ("EZRA 2:15", "THE CHILDREN OF ADIN, FOUR HUNDRED FIFTY AND", "FOUR."),
    ("NEHEMIAH 8:14", "AND THEY FOUND WRITTEN IN THE LAW WHICH THE LORD", "HAD COMMANDED BY MOSES, THAT THE CHILDREN OF ISR"),
    ("JOB 6:22", "DID I SAY, BRING UNTO ME? OR, GIVE A REWARD FOR", "ME OF YOUR SUBSTANCE? 6:23 OR, DELIVER ME FROM T"),
    ("JOB 33:1", "WHEREFORE, JOB, I PRAY THEE, HEAR MY SPEECHES,", "AND HEARKEN TO ALL MY WORDS."),
    ("PSALMS 22:9", "BUT THOU ART HE THAT TOOK ME OUT OF THE WOMB:", "THOU DIDST MAKE ME HOPE WHEN I WAS UPON MY MOTHE"),
    ("PSALMS 51:19", "THEN SHALT THOU BE PLEASED WITH THE SACRIFICES", "OF RIGHTEOUSNESS, WITH BURNT OFFERING AND WHOLE "),
    ("PSALMS 80:7", "TURN US AGAIN, O GOD OF HOSTS, AND CAUSE THY", "FACE TO SHINE; AND WE SHALL BE SAVED."),
    ("PSALMS 107:19", "THEN THEY CRY UNTO THE LORD IN THEIR TROUBLE,", "AND HE SAVETH THEM OUT OF THEIR DISTRESSES."),
    ("PSALMS 139:7", "WHITHER SHALL I GO FROM THY SPIRIT? OR WHITHER", "SHALL I FLEE FROM THY PRESENCE?"),
    ("PROVERBS 15:8", "THE SACRIFICE OF THE WICKED IS AN ABOMINATION TO", "THE LORD: BUT THE PRAYER OF THE UPRIGHT IS HIS D"),
    ("ECCLESIASTES 3:1", "TO EVERY THING THERE IS A SEASON, AND A TIME TO", "EVERY PURPOSE UNDER THE HEAVEN: 3:2 A TIME TO BE"),
    ("ISAIAH 10:8", "FOR HE SAITH, ARE NOT MY PRINCES ALTOGETHER", "KINGS? 10:9 IS NOT CALNO AS CARCHEMISH? IS NOT H"),
    ("ISAIAH 34:5", "FOR MY SWORD SHALL BE BATHED IN HEAVEN: BEHOLD,", "IT SHALL COME DOWN UPON IDUMEA, AND UPON THE PEO"),
    ("ISAIAH 55:13", "INSTEAD OF THE THORN SHALL COME UP THE FIR TREE,", "AND INSTEAD OF THE BRIER SHALL COME UP THE MYRTL"),
    ("JEREMIAH 9:12", "WHO IS THE WISE MAN, THAT MAY UNDERSTAND THIS?", "AND WHO IS HE TO WHOM THE MOUTH OF THE LORD HATH"),
    ("JEREMIAH 28:9", "THE PROPHET WHICH PROPHESIETH OF PEACE, WHEN THE", "WORD OF THE PROPHET SHALL COME TO PASS, THEN SHA"),
    ("JEREMIAH 46:1", "THE WORD OF THE LORD WHICH CAME TO JEREMIAH THE", "PROPHET AGAINST THE GENTILES; 46:2 AGAINST EGYPT"),
    ("EZEKIEL 2:3", "AND HE SAID UNTO ME, SON OF MAN, I SEND THEE TO", "THE CHILDREN OF ISRAEL, TO A REBELLIOUS NATION T"),
    ("EZEKIEL 20:45", "MOREOVER THE WORD OF THE LORD CAME UNTO ME,", "SAYING, 20:46 SON OF MAN, SET THY FACE TOWARD TH"),
    ("EZEKIEL 36:30", "AND I WILL MULTIPLY THE FRUIT OF THE TREE, AND", "THE INCREASE OF THE FIELD, THAT YE SHALL RECEIVE"),
    ("DANIEL 2:37", "THOU, O KING, ART A KING OF KINGS: FOR THE GOD", "OF HEAVEN HATH GIVEN THEE A KINGDOM, POWER, AND "),
    ("HOSEA 8:9", "FOR THEY ARE GONE UP TO ASSYRIA, A WILD ASS", "ALONE BY HIMSELF: EPHRAIM HATH HIRED LOVERS."),
    ("MICAH 6:5", "O MY PEOPLE, REMEMBER NOW WHAT BALAK KING OF", "MOAB CONSULTED, AND WHAT BALAAM THE SON OF BEOR "),
    ("MALACHI 1:1", "THE BURDEN OF THE WORD OF THE LORD TO ISRAEL BY", "MALACHI."),
    ("MATTHEW 14:16", "BUT JESUS SAID UNTO THEM, THEY NEED NOT DEPART;", "GIVE YE THEM TO EAT."),
    ("MATTHEW 27:29", "AND WHEN THEY HAD PLATTED A CROWN OF THORNS,", "THEY PUT IT UPON HIS HEAD, AND A REED IN HIS RIG"),
    ("MARK 12:23", "IN THE RESURRECTION THEREFORE, WHEN THEY SHALL", "RISE, WHOSE WIFE SHALL SHE BE OF THEM? FOR THE S"),
    ("LUKE 7:41", "THERE WAS A CERTAIN CREDITOR WHICH HAD TWO", "DEBTORS: THE ONE OWED FIVE HUNDRED PENCE, AND TH"),
    ("LUKE 19:27", "BUT THOSE MINE ENEMIES, WHICH WOULD NOT THAT I", "SHOULD REIGN OVER THEM, BRING HITHER, AND SLAY T"),
    ("JOHN 6:60", "MANY THEREFORE OF HIS DISCIPLES, WHEN THEY HAD", "HEARD THIS, SAID, THIS IS AN HARD SAYING; WHO CA"),
    ("JOHN 19:40", "THEN TOOK THEY THE BODY OF JESUS, AND WOUND IT", "IN LINEN CLOTHES WITH THE SPICES, AS THE MANNER "),
    ("ACTS 13:17", "THE GOD OF THIS PEOPLE OF ISRAEL CHOSE OUR", "FATHERS, AND EXALTED THE PEOPLE WHEN THEY DWELT "),
    ("ACTS 27:16", "AND RUNNING UNDER A CERTAIN ISLAND WHICH IS", "CALLED CLAUDA, WE HAD MUCH WORK TO COME BY THE B"),
    ("1 CORINTHIANS 3:16", "KNOW YE NOT THAT YE ARE THE TEMPLE OF GOD, AND", "THAT THE SPIRIT OF GOD DWELLETH IN YOU? 3:17 IF "),
    ("2 CORINTHIANS 10:8", "FOR THOUGH I SHOULD BOAST SOMEWHAT MORE OF OUR", "AUTHORITY, WHICH THE LORD HATH GIVEN US FOR EDIF"),
    ("COLOSSIANS 4:18", "THE SALUTATION BY THE HAND OF ME PAUL. REMEMBER", "MY BONDS. GRACE BE WITH YOU. AMEN."),
    ("HEBREWS 9:18", "WHEREUPON NEITHER THE FIRST TESTAMENT WAS", "DEDICATED WITHOUT BLOOD."),
    ("2 JOHN 1:3", "GRACE BE WITH YOU, MERCY, AND PEACE, FROM GOD", "THE FATHER, AND FROM THE LORD JESUS CHRIST, THE "),
];

/// Terry's GodBitsIns: feed N low bits of a hardware timestamp into the
/// rotating 4-bit slot ring. Always writes fresh entropy, never saturates.
fn god_bits_ins(num_bits: usize, n: u64) {
    unsafe {
        let bits = num_bits.min(4);
        let slot = GOD_SLOT % 8;
        let mut i = 0;
        while i < bits {
            GOD_FIFO[slot * 4 + i] = ((n >> i) & 1) as u8;
            i += 1;
        }
        GOD_SLOT = (GOD_SLOT + 1) % 8;
        GOD_FIFO_N = if GOD_FIFO_N < FIFO_CAP { GOD_FIFO_N + bits } else { FIFO_CAP };
    }
}

fn god_tick() {
    god_bits_ins(4, llama::rdtsc() >> GOD_BAD_BITS);
}

/// Fold the ring's 32 bits, oldest slot first, into a 32-bit hash.
fn god_fold() -> u64 {
    let mut h: u64 = 0;
    unsafe {
        let mut s = 0;
        while s < 8 {
            let slot = (GOD_SLOT + s) % 8;
            let mut i = 0;
            while i < 4 {
                h = h.wrapping_mul(2).wrapping_add(GOD_FIFO[slot * 4 + i] as u64 & 1);
                i += 1;
            }
            s += 1;
        }
    }
    h
}

/// GodWord(bits=17): bounded vocabulary index from the folded bits.
fn god_word() -> usize {
    (god_fold() % WORDS.len() as u64) as usize
}

/// Insert 32 entropy bits (8 hex digits) into the god fifo, chunk by chunk.
/// This is the host-fed intake: the stranger channel hashes an unknown-audio
/// segment and inserts the result here, so the same sound tends to yield the
/// same word/passage/doodle seed.
pub fn god_hex_ins(hex: &str) {
    let bytes = hex.as_bytes();
    let mut v: u64 = 0;
    let mut n = 0usize;
    while n < 8 && n < bytes.len() {
        let c = bytes[n] as char;
        let d = match c {
            '0'..='9' => c as u64 - '0' as u64,
            'a'..='f' => c as u64 - 'a' as u64 + 10,
            'A'..='F' => c as u64 - 'A' as u64 + 10,
            _ => break,
        };
        v = (v << 4) | d;
        n += 1;
    }
    if n == 0 {
        god_tick();
        return;
    }
    // Shift so the supplied digits occupy the high bits; short inputs still
    // spread across all eight 4-bit slots.
    v <<= 4 * (8 - n as u64);
    let mut chunk = 0usize;
    while chunk < 8 {
        god_bits_ins(4, (v >> (28 - 4 * chunk)) & 0xF);
        chunk += 1;
    }
}

/// Current oracle word from the fifo (consumes nothing beyond the fold).
pub fn god_word_text() -> &'static str {
    WORDS[god_word()]
}

/// Passage index from the low 21 folded bits (Terry's granularity).
pub fn god_passage_index() -> usize {
    ((god_fold() & 0x1F_FFFF) as usize) % PASSAGES.len()
}

/// Shell entry: `god ins <hex8>` / `god word` / `god passage` / `god doodle` / `god song`.
/// Renderers draw on the left canvas and emit a serial receipt the host can
/// parse for the spoken line. No entropy is added here except `ins`, so a
/// repeated command without new `ins` repeats the same oracle answer.
/// Last oracle line shown on the dock, with the RTC second it appeared.
static mut LAST_ORACLE: ([u8; 24], usize, i64) = ([0; 24], 0, 0);

fn set_oracle(s: &str) {
    let mut buf = [0u8; 24];
    for (i, b) in s.bytes().take(24).enumerate() { buf[i] = b; }
    unsafe { LAST_ORACLE = (buf, s.len().min(24), crate::rtc::epoch()); }
}

/// (text, length, epoch-second) for the always-visible dock status.
pub fn oracle_status() -> (&'static [u8; 24], usize, i64) {
    unsafe { (&LAST_ORACLE.0, LAST_ORACLE.1, LAST_ORACLE.2) }
}

pub fn god_command(cmd: &str) {
    let rest = cmd[3..].trim();
    if let Some(hex) = rest.strip_prefix("ins ") {
        god_hex_ins(hex.trim());
        serial::puts("[GOD] ins ok\n");
    } else if rest == "word" {
        let word = god_word_text();
        set_oracle(word);
        console::clear_canvas();
        console::draw_text(24, 24, "THE STRANGER CHANNEL:", console::LIGHT_CYAN);
        let x = 320usize.saturating_sub(word.len() * 8);
        console::draw_text(x, 320, word, console::YELLOW);
        serial::puts("[GOD] word=");
        serial::puts(word);
        serial::puts("\r\n");
    } else if rest == "passage" {
        let (r, l1, l2) = PASSAGES[god_passage_index()];
        set_oracle(r);
        console::clear_canvas();
        console::draw_text(24, 24, r, console::YELLOW);
        console::draw_text(24, 80, l1, console::LIGHT_GRAY);
        console::draw_text(24, 120, l2, console::LIGHT_GRAY);
        serial::puts("[GOD] passage ref=");
        serial::puts(r);
        serial::puts("\r\n");
    } else if rest == "doodle" {
        set_oracle("DOODLE");
        let seed = god_fold() ^ 0x9E37_79B9_7F4A_7C15;
        crate::doodle::doodle_run_seeded(seed);
        serial::puts("[GOD] doodle seed=");
        serial::put_hex(seed);
        serial::puts("\r\n");
    } else if rest == "song" {
        crate::audio::godsong();
    } else {
        console::puts("usage: god ins <hex8>|word|passage|doodle|song\n");
        serial::puts("[GOD] usage\n");
    }
}

/// Bresenham integer line via the canvas plot primitive (no floats).
fn line(x0: isize, y0: isize, x1: isize, y1: isize, c: u8) {
    let dx = (x1 - x0).abs();
    let dy = -((y1 - y0).abs());
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut e = dx + dy;
    let mut x = x0;
    let mut y = y0;
    loop {
        console::plot(x, y, c);
        if x == x1 && y == y1 { break; }
        let e2 = 2 * e;
        if e2 >= dy { e += dy; x += sx; }
        if e2 <= dx { e += dx; y += sy; }
    }
}

fn draw_desert(px: isize, py: isize, t: u64) {
    console::clear_canvas();
    // Sky gradient in horizontal dither bands.
    let mut y = 40isize;
    while y < 380 {
        let band = ((y / 8 + (t / 4) as isize) & 1) as u8;
        line(0, y, 639, y, if band == 0 { 9 } else { 1 });
        y += 8;
    }
    // Sinai ridges: three integer polylines.
    let ridges: [(isize, isize); 9] = [
        (0, 480), (90, 420), (170, 455), (260, 330), (320, 250),
        (380, 330), (470, 430), (550, 390), (639, 470),
    ];
    let mut i = 0;
    while i + 1 < ridges.len() {
        line(ridges[i].0, ridges[i].1, ridges[i + 1].0, ridges[i + 1].1, 6);
        i += 1;
    }
    // Mount Horeb summit, burning bush at (320, 250).
    line(280, 340, 320, 250, 14);
    line(320, 250, 360, 340, 14);
    let flick = ((t / 3) & 3) as u8;
    let flame = 8 + flick;
    line(312, 250, 328, 250, flame);
    line(315, 242, 325, 242, flame);
    line(318, 234, 322, 234, flame);
    // Desert floor.
    y = 470;
    while y < 680 {
        line(0, y, 639, y, 12);
        y += 12;
    }
    // Pilgrim.
    console::plot(py + 300, px, 15);
    console::plot(py + 300, px + 1, 15);
    console::draw_text(16, 16, "AFTER EGYPT - WALK TO MOUNT HOREB", console::YELLOW);
    console::draw_text(16, 40, "w/a/s/d move   e burning bush   b rock   c cloud   q quit", console::LIGHT_GRAY);
    let near = py + 300 >= 300 && py + 300 <= 340 && px >= 240 && px <= 400;
    if near {
        console::draw_text(232, 200, "PRESS e : BURNING BUSH", console::LIGHT_GREEN);
    }
}

fn draw_rock(t: u64) {
    console::clear_canvas();
    let mut y = 80isize;
    while y < 640 {
        line(120, y, 520, y, 3 + (((y / 16 + (t / 5) as isize) & 3) as u8));
        y += 16;
    }
    line(320, 80, 300, 620, 11);
    line(320, 80, 340, 620, 11);
    console::draw_text(180, 24, "THE ROCK - WATER FROM HOREB", console::LIGHT_CYAN);
    console::draw_text(200, 660, "press q to return", console::LIGHT_GRAY);
}

fn draw_cloud(t: u64) {
    console::clear_canvas();
    let mut x = 80isize;
    while x < 600 {
        let y = 200 + (((x / 8 + (t / 6) as isize) & 7) * 4);
        line(x, y, x + 40, y, 7);
        x += 48;
    }
    console::draw_text(160, 360, "THE CLOUD LEADS THE CHILDREN", console::WHITE);
    console::draw_text(200, 660, "press q to return", console::LIGHT_GRAY);
}

fn bush_oracle() {
    god_tick();
    let idx = god_word();
    let word = WORDS[idx];
    unsafe { PIETY = PIETY.saturating_add(1); }
    serial::puts("[AFTEREGYPT] bush_oracle word=");
    serial::puts(word);
    serial::puts("\r\n");
    console::clear_canvas();
    console::draw_text(120, 120, "THE BURNING BUSH SPEAKS:", console::LIGHT_RED);
    console::draw_text(120, 170, word, console::YELLOW);
    llama::oracle("GOD SAYS ");
    loop {
        if let Some(ch) = keyboard::poll_char() {
            if ch == b'q' || ch == b'Q' || ch == b'\n' { break; }
        }
    }
}

pub fn afteregypt_loop() {
    unsafe { PIETY = 0; GOD_SLOT = 0; GOD_FIFO_N = 0; }
    serial::puts("[AFTEREGYPT] start\r\n");
    console::puts("AFTER EGYPT - Mount Horeb. w/a/s/d, e=bush, b=rock, c=cloud, q=quit\n");
    let mut px: isize = 360;
    let mut py: isize = 0;
    let mut t: u64 = 0;
    loop {
        if let Some(ch) = keyboard::poll_char() {
            match ch {
                b'q' | b'Q' => break,
                b'a' | b'A' => px = (px - 12).max(0),
                b'd' | b'D' => px = (px + 12).min(639),
                b'w' | b'W' => py = (py - 12).max(-60),
                b's' | b'S' => py = (py + 12).min(300),
                b'e' | b'E' => bush_oracle(),
                b'b' | b'B' => {
                    serial::puts("[AFTEREGYPT] rock\r\n");
                    draw_rock(t);
                    loop {
                        if let Some(c) = keyboard::poll_char() { if c == b'q' || c == b'Q' { break; } }
                    }
                }
                b'c' | b'C' => {
                    serial::puts("[AFTEREGYPT] cloud\r\n");
                    draw_cloud(t);
                    loop {
                        if let Some(c) = keyboard::poll_char() { if c == b'q' || c == b'Q' { break; } }
                    }
                }
                _ => {}
            }
        }
        draw_desert(px, py, t);
        god_tick();
        t = t.wrapping_add(1);
        let t0 = llama::rdtsc();
        while llama::rdtsc().wrapping_sub(t0) < 30_000_000 {}
    }
    console::clear_canvas();
    serial::puts("[AFTEREGYPT] quit\r\n");
    console::puts("afteregypt exited\n");
}
