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
const PASSAGES: [(&str, &str, &str, &str); 64] = [
    ("GENESIS 1:1", "IN THE BEGINNING GOD CREATED THE HEAVEN AND THE EARTH.", "", ""),
    ("GENESIS 21:5", "AND ABRAHAM WAS AN HUNDRED YEARS OLD, WHEN HIS SON ISAAC WAS BORN UNTO HIM.", "", ""),
    ("GENESIS 34:30", "AND JACOB SAID TO SIMEON AND LEVI, YE HAVE TROUBLED ME TO MAKE ME TO STINK", "AMONG THE INHABITANTS OF THE LAND, AMONG THE CANAANITES AND THE PERIZZITES:", "AND I BEING FEW IN NUMBER, THEY SHALL GATHER THEMSELVES TOGETHER AGAINST ME,"),
    ("GENESIS 49:33", "AND WHEN JACOB HAD MADE AN END OF COMMANDING HIS SONS, HE GATHERED UP HIS FEET", "INTO THE BED, AND YIELDED UP THE GHOST, AND WAS GATHERED UNTO HIS PEOPLE.", ""),
    ("EXODUS 16:6", "AND MOSES AND AARON SAID UNTO ALL THE CHILDREN OF ISRAEL, AT EVEN, THEN YE", "SHALL KNOW THAT THE LORD HATH BROUGHT YOU OUT FROM THE LAND OF EGYPT: 16:7 AND", "IN THE MORNING, THEN YE SHALL SEE THE GLORY OF THE LORD; FOR THAT HE HEARETH"),
    ("EXODUS 31:4", "TO DEVISE CUNNING WORKS, TO WORK IN GOLD, AND IN SILVER, AND IN BRASS, 31:5", "AND IN CUTTING OF STONES, TO SET THEM, AND IN CARVING OF TIMBER, TO WORK IN", "ALL MANNER OF WORKMANSHIP."),
    ("LEVITICUS 7:14", "AND OF IT HE SHALL OFFER ONE OUT OF THE WHOLE OBLATION FOR AN HEAVE OFFERING", "UNTO THE LORD, AND IT SHALL BE THE PRIEST'S THAT SPRINKLETH THE BLOOD OF THE", "PEACE OFFERINGS."),
    ("LEVITICUS 21:23", "ONLY HE SHALL NOT GO IN UNTO THE VAIL, NOR COME NIGH UNTO THE ALTAR, BECAUSE", "HE HATH A BLEMISH; THAT HE PROFANE NOT MY SANCTUARIES: FOR I THE LORD DO", "SANCTIFY THEM."),
    ("NUMBERS 6:22", "AND THE LORD SPAKE UNTO MOSES, SAYING, 6:23 SPEAK UNTO AARON AND UNTO HIS", "SONS, SAYING, ON THIS WISE YE SHALL BLESS THE CHILDREN OF ISRAEL, SAYING UNTO", "THEM, 6:24 THE LORD BLESS THEE, AND KEEP THEE:"),
    ("NUMBERS 21:6", "AND THE LORD SENT FIERY SERPENTS AMONG THE PEOPLE, AND THEY BIT THE PEOPLE;", "AND MUCH PEOPLE OF ISRAEL DIED.", ""),
    ("NUMBERS 35:22", "BUT IF HE THRUST HIM SUDDENLY WITHOUT ENMITY, OR HAVE CAST UPON HIM ANY THING", "WITHOUT LAYING OF WAIT, 35:23 OR WITH ANY STONE, WHEREWITH A MAN MAY DIE,", "SEEING HIM NOT, AND CAST IT UPON HIM, THAT HE DIE, AND WAS NOT HIS ENEMY,"),
    ("DEUTERONOMY 15:20", "THOU SHALT EAT IT BEFORE THE LORD THY GOD YEAR BY YEAR IN THE PLACE WHICH THE", "LORD SHALL CHOOSE, THOU AND THY HOUSEHOLD.", ""),
    ("DEUTERONOMY 32:44", "AND MOSES CAME AND SPAKE ALL THE WORDS OF THIS SONG IN THE EARS OF THE PEOPLE,", "HE, AND HOSHEA THE SON OF NUN.", ""),
    ("JOSHUA 17:2", "THERE WAS ALSO A LOT FOR THE REST OF THE CHILDREN OF MANASSEH BY THEIR", "FAMILIES; FOR THE CHILDREN OF ABIEZER, AND FOR THE CHILDREN OF HELEK, AND FOR", "THE CHILDREN OF ASRIEL, AND FOR THE CHILDREN OF SHECHEM, AND FOR THE CHILDREN"),
    ("JUDGES 8:9", "AND HE SPAKE ALSO UNTO THE MEN OF PENUEL, SAYING, WHEN I COME AGAIN IN PEACE,", "I WILL BREAK DOWN THIS TOWER.", ""),
    ("RUTH 2:2", "AND RUTH THE MOABITESS SAID UNTO NAOMI, LET ME NOW GO TO THE FIELD, AND GLEAN", "EARS OF CORN AFTER HIM IN WHOSE SIGHT I SHALL FIND GRACE.", ""),
    ("1 SAMUEL 15:12", "AND WHEN SAMUEL ROSE EARLY TO MEET SAUL IN THE MORNING, IT WAS TOLD SAMUEL,", "SAYING, SAUL CAME TO CARMEL, AND, BEHOLD, HE SET HIM UP A PLACE, AND IS GONE", "ABOUT, AND PASSED ON, AND GONE DOWN TO GILGAL."),
    ("1 SAMUEL 30:18", "AND DAVID RECOVERED ALL THAT THE AMALEKITES HAD CARRIED AWAY: AND DAVID", "RESCUED HIS TWO WIVES.", ""),
    ("2 SAMUEL 16:5", "AND WHEN KING DAVID CAME TO BAHURIM, BEHOLD, THENCE CAME OUT A MAN OF THE", "FAMILY OF THE HOUSE OF SAUL, WHOSE NAME WAS SHIMEI, THE SON OF GERA: HE CAME", "FORTH, AND CURSED STILL AS HE CAME."),
    ("1 KINGS 5:5", "AND, BEHOLD, I PURPOSE TO BUILD AN HOUSE UNTO THE NAME OF THE LORD MY GOD, AS", "THE LORD SPAKE UNTO DAVID MY FATHER, SAYING, THY SON, WHOM I WILL SET UPON THY", "THRONE IN THY ROOM, HE SHALL BUILD AN HOUSE UNTO MY NAME."),
    ("1 KINGS 17:8", "AND THE WORD OF THE LORD CAME UNTO HIM, SAYING, 17:9 ARISE, GET THEE TO", "ZAREPHATH, WHICH BELONGETH TO ZIDON, AND DWELL THERE: BEHOLD, I HAVE COMMANDED", "A WIDOW WOMAN THERE TO SUSTAIN THEE."),
    ("2 KINGS 8:8", "AND THE KING SAID UNTO HAZAEL, TAKE A PRESENT IN THINE HAND, AND GO, MEET THE", "MAN OF GOD, AND ENQUIRE OF THE LORD BY HIM, SAYING, SHALL I RECOVER OF THIS", "DISEASE? 8:9 SO HAZAEL WENT TO MEET HIM, AND TOOK A PRESENT WITH HIM, EVEN OF"),
    ("2 KINGS 22:18", "BUT TO THE KING OF JUDAH WHICH SENT YOU TO ENQUIRE OF THE LORD, THUS SHALL YE", "SAY TO HIM, THUS SAITH THE LORD GOD OF ISRAEL, AS TOUCHING THE WORDS WHICH", "THOU HAST HEARD; 22:19 BECAUSE THINE HEART WAS TENDER, AND THOU HAST HUMBLED"),
    ("1 CHRONICLES 12:14", "THESE WERE OF THE SONS OF GAD, CAPTAINS OF THE HOST: ONE OF THE LEAST WAS OVER", "AN HUNDRED, AND THE GREATEST OVER A THOUSAND.", ""),
    ("2 CHRONICLES 2:4", "BEHOLD, I BUILD AN HOUSE TO THE NAME OF THE LORD MY GOD, TO DEDICATE IT TO", "HIM, AND TO BURN BEFORE HIM SWEET INCENSE, AND FOR THE CONTINUAL SHEWBREAD,", "AND FOR THE BURNT OFFERINGS MORNING AND EVENING, ON THE SABBATHS, AND ON THE"),
    ("2 CHRONICLES 22:1", "AND THE INHABITANTS OF JERUSALEM MADE AHAZIAH HIS YOUNGEST SON KING IN HIS", "STEAD: FOR THE BAND OF MEN THAT CAME WITH THE ARABIANS TO THE CAMP HAD SLAIN", "ALL THE ELDEST. SO AHAZIAH THE SON OF JEHORAM KING OF JUDAH REIGNED."),
    ("EZRA 2:15", "THE CHILDREN OF ADIN, FOUR HUNDRED FIFTY AND FOUR.", "", ""),
    ("NEHEMIAH 8:14", "AND THEY FOUND WRITTEN IN THE LAW WHICH THE LORD HAD COMMANDED BY MOSES, THAT", "THE CHILDREN OF ISRAEL SHOULD DWELL IN BOOTHS IN THE FEAST OF THE SEVENTH", "MONTH: 8:15 AND THAT THEY SHOULD PUBLISH AND PROCLAIM IN ALL THEIR CITIES, AND"),
    ("JOB 6:22", "DID I SAY, BRING UNTO ME? OR, GIVE A REWARD FOR ME OF YOUR SUBSTANCE? 6:23 OR,", "DELIVER ME FROM THE ENEMY'S HAND? OR, REDEEM ME FROM THE HAND OF THE MIGHTY?", "6:24 TEACH ME, AND I WILL HOLD MY TONGUE: AND CAUSE ME TO UNDERSTAND WHEREIN I"),
    ("JOB 33:1", "WHEREFORE, JOB, I PRAY THEE, HEAR MY SPEECHES, AND HEARKEN TO ALL MY WORDS.", "", ""),
    ("PSALMS 22:9", "BUT THOU ART HE THAT TOOK ME OUT OF THE WOMB: THOU DIDST MAKE ME HOPE WHEN I", "WAS UPON MY MOTHER'S BREASTS.", ""),
    ("PSALMS 51:19", "THEN SHALT THOU BE PLEASED WITH THE SACRIFICES OF RIGHTEOUSNESS, WITH BURNT", "OFFERING AND WHOLE BURNT OFFERING: THEN SHALL THEY OFFER BULLOCKS UPON THINE", "ALTAR."),
    ("PSALMS 80:7", "TURN US AGAIN, O GOD OF HOSTS, AND CAUSE THY FACE TO SHINE; AND WE SHALL BE", "SAVED.", ""),
    ("PSALMS 107:19", "THEN THEY CRY UNTO THE LORD IN THEIR TROUBLE, AND HE SAVETH THEM OUT OF THEIR", "DISTRESSES.", ""),
    ("PSALMS 139:7", "WHITHER SHALL I GO FROM THY SPIRIT? OR WHITHER SHALL I FLEE FROM THY PRESENCE?", "", ""),
    ("PROVERBS 15:8", "THE SACRIFICE OF THE WICKED IS AN ABOMINATION TO THE LORD: BUT THE PRAYER OF", "THE UPRIGHT IS HIS DELIGHT.", ""),
    ("ECCLESIASTES 3:1", "TO EVERY THING THERE IS A SEASON, AND A TIME TO EVERY PURPOSE UNDER THE", "HEAVEN: 3:2 A TIME TO BE BORN, AND A TIME TO DIE; A TIME TO PLANT, AND A TIME", "TO PLUCK UP THAT WHICH IS PLANTED; 3:3 A TIME TO KILL, AND A TIME TO HEAL; A"),
    ("ISAIAH 10:8", "FOR HE SAITH, ARE NOT MY PRINCES ALTOGETHER KINGS? 10:9 IS NOT CALNO AS", "CARCHEMISH? IS NOT HAMATH AS ARPAD? IS NOT SAMARIA AS DAMASCUS? 10:10 AS MY", "HAND HATH FOUND THE KINGDOMS OF THE IDOLS, AND WHOSE GRAVEN IMAGES DID EXCEL"),
    ("ISAIAH 34:5", "FOR MY SWORD SHALL BE BATHED IN HEAVEN: BEHOLD, IT SHALL COME DOWN UPON", "IDUMEA, AND UPON THE PEOPLE OF MY CURSE, TO JUDGMENT.", ""),
    ("ISAIAH 55:13", "INSTEAD OF THE THORN SHALL COME UP THE FIR TREE, AND INSTEAD OF THE BRIER", "SHALL COME UP THE MYRTLE TREE: AND IT SHALL BE TO THE LORD FOR A NAME, FOR AN", "EVERLASTING SIGN THAT SHALL NOT BE CUT OFF."),
    ("JEREMIAH 9:12", "WHO IS THE WISE MAN, THAT MAY UNDERSTAND THIS? AND WHO IS HE TO WHOM THE MOUTH", "OF THE LORD HATH SPOKEN, THAT HE MAY DECLARE IT, FOR WHAT THE LAND PERISHETH", "AND IS BURNED UP LIKE A WILDERNESS, THAT NONE PASSETH THROUGH? 9:13 AND THE"),
    ("JEREMIAH 28:9", "THE PROPHET WHICH PROPHESIETH OF PEACE, WHEN THE WORD OF THE PROPHET SHALL", "COME TO PASS, THEN SHALL THE PROPHET BE KNOWN, THAT THE LORD HATH TRULY SENT", "HIM."),
    ("JEREMIAH 46:1", "THE WORD OF THE LORD WHICH CAME TO JEREMIAH THE PROPHET AGAINST THE GENTILES;", "46:2 AGAINST EGYPT, AGAINST THE ARMY OF PHARAOHNECHO KING OF EGYPT, WHICH WAS", "BY THE RIVER EUPHRATES IN CARCHEMISH, WHICH NEBUCHADREZZAR KING OF BABYLON"),
    ("EZEKIEL 2:3", "AND HE SAID UNTO ME, SON OF MAN, I SEND THEE TO THE CHILDREN OF ISRAEL, TO A", "REBELLIOUS NATION THAT HATH REBELLED AGAINST ME: THEY AND THEIR FATHERS HAVE", "TRANSGRESSED AGAINST ME, EVEN UNTO THIS VERY DAY."),
    ("EZEKIEL 20:45", "MOREOVER THE WORD OF THE LORD CAME UNTO ME, SAYING, 20:46 SON OF MAN, SET THY", "FACE TOWARD THE SOUTH, AND DROP THY WORD TOWARD THE SOUTH, AND PROPHESY", "AGAINST THE FOREST OF THE SOUTH FIELD; 20:47 AND SAY TO THE FOREST OF THE"),
    ("EZEKIEL 36:30", "AND I WILL MULTIPLY THE FRUIT OF THE TREE, AND THE INCREASE OF THE FIELD, THAT", "YE SHALL RECEIVE NO MORE REPROACH OF FAMINE AMONG THE HEATHEN.", ""),
    ("DANIEL 2:37", "THOU, O KING, ART A KING OF KINGS: FOR THE GOD OF HEAVEN HATH GIVEN THEE A", "KINGDOM, POWER, AND STRENGTH, AND GLORY.", ""),
    ("HOSEA 8:9", "FOR THEY ARE GONE UP TO ASSYRIA, A WILD ASS ALONE BY HIMSELF: EPHRAIM HATH", "HIRED LOVERS.", ""),
    ("MICAH 6:5", "O MY PEOPLE, REMEMBER NOW WHAT BALAK KING OF MOAB CONSULTED, AND WHAT BALAAM", "THE SON OF BEOR ANSWERED HIM FROM SHITTIM UNTO GILGAL; THAT YE MAY KNOW THE", "RIGHTEOUSNESS OF THE LORD."),
    ("MALACHI 1:1", "THE BURDEN OF THE WORD OF THE LORD TO ISRAEL BY MALACHI.", "", ""),
    ("MATTHEW 14:16", "BUT JESUS SAID UNTO THEM, THEY NEED NOT DEPART; GIVE YE THEM TO EAT.", "", ""),
    ("MATTHEW 27:29", "AND WHEN THEY HAD PLATTED A CROWN OF THORNS, THEY PUT IT UPON HIS HEAD, AND A", "REED IN HIS RIGHT HAND: AND THEY BOWED THE KNEE BEFORE HIM, AND MOCKED HIM,", "SAYING, HAIL, KING OF THE JEWS! 27:30 AND THEY SPIT UPON HIM, AND TOOK THE"),
    ("MARK 12:23", "IN THE RESURRECTION THEREFORE, WHEN THEY SHALL RISE, WHOSE WIFE SHALL SHE BE", "OF THEM? FOR THE SEVEN HAD HER TO WIFE.", ""),
    ("LUKE 7:41", "THERE WAS A CERTAIN CREDITOR WHICH HAD TWO DEBTORS: THE ONE OWED FIVE HUNDRED", "PENCE, AND THE OTHER FIFTY.", ""),
    ("LUKE 19:27", "BUT THOSE MINE ENEMIES, WHICH WOULD NOT THAT I SHOULD REIGN OVER THEM, BRING", "HITHER, AND SLAY THEM BEFORE ME.", ""),
    ("JOHN 6:60", "MANY THEREFORE OF HIS DISCIPLES, WHEN THEY HAD HEARD THIS, SAID, THIS IS AN", "HARD SAYING; WHO CAN HEAR IT? 6:61 WHEN JESUS KNEW IN HIMSELF THAT HIS", "DISCIPLES MURMURED AT IT, HE SAID UNTO THEM, DOTH THIS OFFEND YOU? 6:62 WHAT"),
    ("JOHN 19:40", "THEN TOOK THEY THE BODY OF JESUS, AND WOUND IT IN LINEN CLOTHES WITH THE", "SPICES, AS THE MANNER OF THE JEWS IS TO BURY.", ""),
    ("ACTS 13:17", "THE GOD OF THIS PEOPLE OF ISRAEL CHOSE OUR FATHERS, AND EXALTED THE PEOPLE", "WHEN THEY DWELT AS STRANGERS IN THE LAND OF EGYPT, AND WITH AN HIGH ARM", "BROUGHT HE THEM OUT OF IT."),
    ("ACTS 27:16", "AND RUNNING UNDER A CERTAIN ISLAND WHICH IS CALLED CLAUDA, WE HAD MUCH WORK TO", "COME BY THE BOAT: 27:17 WHICH WHEN THEY HAD TAKEN UP, THEY USED HELPS,", "UNDERGIRDING THE SHIP; AND, FEARING LEST THEY SHOULD FALL INTO THE QUICKSANDS,"),
    ("1 CORINTHIANS 3:16", "KNOW YE NOT THAT YE ARE THE TEMPLE OF GOD, AND THAT THE SPIRIT OF GOD DWELLETH", "IN YOU? 3:17 IF ANY MAN DEFILE THE TEMPLE OF GOD, HIM SHALL GOD DESTROY; FOR", "THE TEMPLE OF GOD IS HOLY, WHICH TEMPLE YE ARE."),
    ("2 CORINTHIANS 10:8", "FOR THOUGH I SHOULD BOAST SOMEWHAT MORE OF OUR AUTHORITY, WHICH THE LORD HATH", "GIVEN US FOR EDIFICATION, AND NOT FOR YOUR DESTRUCTION, I SHOULD NOT BE", "ASHAMED: 10:9 THAT I MAY NOT SEEM AS IF I WOULD TERRIFY YOU BY LETTERS."),
    ("COLOSSIANS 4:18", "THE SALUTATION BY THE HAND OF ME PAUL. REMEMBER MY BONDS. GRACE BE WITH YOU.", "AMEN.", ""),
    ("HEBREWS 9:18", "WHEREUPON NEITHER THE FIRST TESTAMENT WAS DEDICATED WITHOUT BLOOD.", "", ""),
    ("2 JOHN 1:3", "GRACE BE WITH YOU, MERCY, AND PEACE, FROM GOD THE FATHER, AND FROM THE LORD", "JESUS CHRIST, THE SON OF THE FATHER, IN TRUTH AND LOVE.", ""),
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

/// Fold one nibble of hardware time into the God-RNG FIFO (TempleOS
/// HolySpirit `GodBitsIns(rdtsc >> GOD_BAD_BITS)`). Called by Babel while
/// the continuous Bible-word layer is living; `god ins` can still inject
/// reproducible entropy explicitly.
pub fn god_tick() {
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

/// Public view of the folded god bits: deterministic per boot, different
/// each boot. Used to seed the poker deck (same seed -> same deck).
pub fn god_seed() -> u64 { god_fold() }

/// Public god word by index (wraps): the babel strip ticker reads these.
pub fn god_word_at(i: usize) -> &'static str { WORDS[i % WORDS.len()] }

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
    // The bridge always sends a full 8-digit hash. Short inputs are padded
    // with zeros for determinism — never rdtsc, since god ins is replayed
    // verbatim and the result must be bit-stable.
    let mut v: u64 = 0;
    let mut n = 0usize;
    while n < 8 {
        let d = if n < bytes.len() {
            let c = bytes[n] as char;
            match c {
                '0'..='9' => c as u64 - '0' as u64,
                'a'..='f' => c as u64 - 'a' as u64 + 10,
                'A'..='F' => c as u64 - 'A' as u64 + 10,
                _ => break,
            }
        } else {
            0
        };
        v = (v << 4) | d;
        n += 1;
    }
    if n == 0 {
        god_tick();
        return;
    }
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
/// `[u8; 24]` is `Copy`: return by value, never a shared ref into `static mut`.
pub fn oracle_status() -> ([u8; 24], usize, i64) {
    unsafe { (LAST_ORACLE.0, LAST_ORACLE.1, LAST_ORACLE.2) }
}

pub fn god_command(cmd: &str) {
    let rest = cmd[3..].trim();
    if let Some(hex) = rest.strip_prefix("ins ") {
        let h = hex.trim();
        if h.len() != 8 { serial::puts("[GOD] ins expects 8 hex digits\r\n"); }
        god_hex_ins(h);
        serial::puts("[GOD] ins ok\n");
    } else if rest == "word" {
        let word = god_word_text();
        set_oracle(word);
        console::clear_canvas();
        console::draw_text(24, 24, "THE STRANGER CHANNEL:", console::LIGHT_CYAN);
        let cx = console::canvas_width() / 2;
        let x = cx.saturating_sub(word.len() * 8 / 2);
        console::draw_text(x, 320, word, console::YELLOW);
        serial::puts("[GOD] word=");
        serial::puts(word);
        serial::puts("\r\n");
    } else if rest == "passage" {
        let (r, l1, l2, l3) = PASSAGES[god_passage_index()];
        set_oracle(r);
        console::clear_canvas();
        console::draw_text(24, 24, r, console::YELLOW);
        console::draw_text(24, 80, l1, console::LIGHT_GRAY);
        console::draw_text(24, 120, l2, console::LIGHT_GRAY);
        if !l3.is_empty() { console::draw_text(24, 160, l3, console::LIGHT_GRAY); }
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
    let w = console::canvas_width() as isize;
    let bottom = console::canvas_bottom_px() as isize;
    let cx = w / 2;
    let horizon = bottom * 2 / 3;
    // Sky gradient in horizontal dither bands, across the full canvas.
    let mut y = 40isize;
    while y < horizon {
        let band = ((y / 8 + (t / 4) as isize) & 1) as u8;
        line(0, y, w - 1, y, if band == 0 { 9 } else { 1 });
        y += 8;
    }
    // Sinai ridges scaled to the canvas width and horizon.
    let ridge_pts: [(isize, isize); 9] = [
        (0, 10), (1, 8), (2, 9), (3, 6), (4, 4),
        (5, 6), (6, 8), (7, 7), (8, 9),
    ];
    let rw = w / 8;
    let rh = (horizon - 40) / 12;
    let mut i = 0;
    while i + 1 < ridge_pts.len() {
        let x0 = ridge_pts[i].0 * rw;
        let y0 = horizon - ridge_pts[i].1 * rh;
        let x1 = ridge_pts[i + 1].0 * rw;
        let y1 = horizon - ridge_pts[i + 1].1 * rh;
        line(x0, y0, x1, y1, 6);
        i += 1;
    }
    // Mount Horeb summit, burning bush at canvas center.
    let summit = horizon - 10 * rh;
    line(cx - 40, horizon - 6 * rh, cx, summit, 14);
    line(cx, summit, cx + 40, horizon - 6 * rh, 14);
    let flick = ((t / 3) & 3) as u8;
    let flame = 8 + flick;
    line(cx - 8, summit, cx + 8, summit, flame);
    line(cx - 5, summit - 8, cx + 5, summit - 8, flame);
    line(cx - 2, summit - 16, cx + 2, summit - 16, flame);
    // Desert floor.
    y = horizon;
    while y < bottom {
        line(0, y, w - 1, y, 12);
        y += 12;
    }
    // Pilgrim: px is horizontal, py vertical (screen space, not swapped).
    console::plot(px, py, 15);
    console::plot(px, py + 1, 15);
    console::draw_text(16, 16, "AFTER EGYPT - WALK TO MOUNT HOREB", console::YELLOW);
    console::draw_text(16, 40, "w/a/s/d move   e burning bush   b rock   c cloud   q quit", console::LIGHT_GRAY);
    if (px - cx).abs() <= 80 && py >= summit - 16 && py <= summit + 48 {
        console::draw_text(cx.saturating_sub(110) as usize, 200, "PRESS e : BURNING BUSH", console::LIGHT_GREEN);
    }
}

fn draw_rock(t: u64) {
    console::clear_canvas();
    let w = console::canvas_width() as isize;
    let bottom = console::canvas_bottom_px() as isize;
    let cx = w / 2;
    let mut y = 80isize;
    while y < bottom {
        line(w / 8, y, w * 7 / 8, y, 3 + (((y / 16 + (t / 5) as isize) & 3) as u8));
        y += 16;
    }
    line(cx, 80, cx - 20, bottom - 20, 11);
    line(cx, 80, cx + 20, bottom - 20, 11);
    console::draw_text(cx.saturating_sub(140) as usize, 24, "THE ROCK - WATER FROM HOREB", console::LIGHT_CYAN);
    console::draw_text(cx.saturating_sub(80) as usize, bottom.saturating_sub(40) as usize, "press q to return", console::LIGHT_GRAY);
}

fn draw_cloud(t: u64) {
    console::clear_canvas();
    let w = console::canvas_width() as isize;
    let mut x = w / 8;
    while x < w * 7 / 8 {
        let y = 200 + (((x / 8 + (t / 6) as isize) & 7) * 4);
        line(x, y, x + 48, y, 7);
        x += 56;
    }
    console::draw_text((w as usize).saturating_sub(29 * crate::console::CELL_W_PX) / 2, 360, "THE CLOUD LEADS THE CHILDREN", console::WHITE);
    console::draw_text((w as usize).saturating_sub(17 * crate::console::CELL_W_PX) / 2, console::canvas_bottom_px().saturating_sub(40), "press q to return", console::LIGHT_GRAY);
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
    let w = console::canvas_width() as isize;
    let bottom = console::canvas_bottom_px() as isize;
    let horizon = bottom * 2 / 3;
    let rh = (horizon - 40) / 12;
    // Start centered on the slope near the burning bush.
    let mut px: isize = w / 2;
    let mut py: isize = horizon - 10 * rh + 60;
    let mut t: u64 = 0;
    // A full-canvas repaint is expensive in Ring 0. Paint once, then only on a
    // real state change (movement / scene switch) so the scene stays complete
    // instead of being cleared mid-render on every tick.
    let (mut last_px, mut last_py) = (px, py);
    let mut dirty = true;
    loop {
        if let Some(ch) = keyboard::poll_char() {
            match ch {
                b'q' | b'Q' => break,
                b'a' | b'A' => px = (px - 12).max(8),
                b'd' | b'D' => px = (px + 12).min(w - 8),
                b'w' | b'W' => py = (py - 12).max(8),
                b's' | b'S' => py = (py + 12).min(bottom - 8),
                b'e' | b'E' => bush_oracle(),
                b'b' | b'B' => {
                    serial::puts("[AFTEREGYPT] rock\r\n");
                    draw_rock(t);
                    loop {
                        if let Some(c) = keyboard::poll_char() { if c == b'q' || c == b'Q' { break; } }
                    }
                    dirty = true;
                }
                b'c' | b'C' => {
                    serial::puts("[AFTEREGYPT] cloud\r\n");
                    draw_cloud(t);
                    loop {
                        if let Some(c) = keyboard::poll_char() { if c == b'q' || c == b'Q' { break; } }
                    }
                    dirty = true;
                }
                _ => {}
            }
            if px != last_px || py != last_py {
                dirty = true;
                last_px = px;
                last_py = py;
            }
        }
        if dirty {
            draw_desert(px, py, t);
            god_tick();
            t = t.wrapping_add(1);
            dirty = false;
        }
    }
    console::clear_canvas();
    serial::puts("[AFTEREGYPT] quit\r\n");
    console::puts("afteregypt exited\n");
}
