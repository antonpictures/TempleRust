//! Video poker gate: the ported game logic (its own module tests run here
//! too) plus the render layout contract and shell wiring.

#[path = "../../src/videopoker.rs"]
mod videopoker;

use videopoker::*;

/// Records every draw call so the layout is assertable and CRC-able.
struct Recorder {
    crc: u32,
    rects: Vec<(i32, i32, i32, i32, u8)>,
    texts: Vec<(i32, i32, String, u8)>,
    clears: usize,
}

impl Recorder {
    fn new() -> Self { Recorder { crc: 0xFFFF_FFFF, rects: Vec::new(), texts: Vec::new(), clears: 0 } }
    fn mix(&mut self, v: u8) {
        self.crc ^= v as u32;
        for _ in 0..8 {
            self.crc = if self.crc & 1 != 0 { (self.crc >> 1) ^ 0xEDB8_8320 } else { self.crc >> 1 };
        }
    }
}

impl PokerCanvas for Recorder {
    fn clear_body(&mut self) { self.clears += 1; self.mix(0xC1); }
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u8) {
        self.rects.push((x, y, w, h, color));
        for v in [x as u8, y as u8, w as u8, h as u8, color] { self.mix(v); }
    }
    fn text(&mut self, x: i32, y: i32, s: &str, color: u8) {
        self.texts.push((x, y, s.to_string(), color));
        for b in s.bytes() { self.mix(b); }
        self.mix(color);
    }
}

fn render_to(p: &Poker) -> Recorder {
    let mut r = Recorder::new();
    render(p, &mut r);
    r
}

#[test]
fn render_is_deterministic_for_fixed_seed() {
    let mut a = Poker::new(42);
    a.deal();
    a.draw();
    let mut b = Poker::new(42);
    b.deal();
    b.draw();
    assert_eq!(render_to(&a).crc, render_to(&b).crc, "same seed must render identically");
    let mut c = Poker::new(99);
    c.deal();
    c.draw();
    assert_ne!(render_to(&a).crc, render_to(&c).crc, "a different deck must render differently");
    assert_eq!(render_to(&a).clears, 1, "render clears the body once");
}

#[test]
fn render_stays_in_body_band() {
    for seed in [1u64, 7, 42, 99] {
        let mut p = Poker::new(seed);
        for _ in 0..6 {
            p.auto_turn();
            let r = render_to(&p);
            for &(_, y, _, h, _) in &r.rects {
                assert!(y >= BAND_Y0, "rect top {} above body band", y);
                assert!(y + h <= BAND_Y1, "rect bottom {} below body band", y + h);
            }
            for &(_, y, _, _) in &r.texts {
                assert!(y >= BAND_Y0, "text top {} above body band", y);
                assert!(y + 16 <= BAND_Y1, "text bottom {} below body band", y + 16);
            }
            // Cards fit side by side inside the canvas width.
            let last = card_x(N_CARDS - 1) + CARD_W;
            assert!(last < 1264 - 8, "last card right edge {} off canvas", last);
        }
    }
}

#[test]
fn held_winning_and_suit_colours() {
    let mut p = Poker::new(5);
    p.deal();
    p.held = [true, false, false, false, false];
    p.winning = [false, true, false, false, false];
    p.hand = [
        Card { suit: 1, value: 14 }, // hearts: red
        Card { suit: 0, value: 13 }, // spades: black
        Card { suit: 2, value: 12 }, // diamonds: red
        Card { suit: 3, value: 11 }, // clubs: black
        Card { suit: 0, value: 10 },
    ];
    let r = render_to(&p);
    let card_rects: Vec<_> = r.rects.iter().filter(|&&(_, y, w, h, _)| y == CARD_Y && w == CARD_W && h == CARD_H).collect();
    assert_eq!(card_rects.len(), 5);
    assert_eq!(card_rects[0].4, 14, "held card outlined YELLOW");
    assert_eq!(card_rects[1].4, 10, "winning card outlined LIGHT_GREEN");
    // Plain cards carry their suit colour: half the deck is red.
    assert_eq!(card_rects[2].4, 12, "plain red card outlined LIGHT_RED");
    assert_eq!(card_rects[3].4, 7, "plain black card outlined LIGHT_GRAY");
    // Rank/suit glyph colours per card: red suits LIGHT_RED, black LIGHT_GRAY.
    let reds = r.texts.iter().filter(|t| t.3 == 12).count();
    let blacks = r.texts.iter().filter(|t| t.3 == 7).count();
    assert_eq!(reds, 4, "two red cards x rank+suit");
    assert_eq!(blacks, 6, "three black cards x rank+suit");
}

#[test]
fn gamble_phase_shows_prompt() {
    let mut p = Poker::new(11);
    p.deal();
    p.draw();
    if p.win == 0 {
        p.win = 100;
        p.phase = Phase::Drawn;
    }
    assert!(p.start_gamble());
    let r = render_to(&p);
    assert!(r.texts.iter().any(|t| t.2 == "BET RED OR BLACK?"),
        "gamble phase must show the red/black prompt: {:?}", r.texts.iter().map(|t| &t.2).collect::<Vec<_>>());
}

#[test]
fn hold_toggles_only_while_dealt() {
    let mut p = Poker::new(7);
    let before = p.held;
    p.toggle_hold(0);
    assert_eq!(p.held, before, "no holds before a deal");
    p.deal();
    let h0 = p.held[0];
    p.toggle_hold(0);
    assert_eq!(p.held[0], !h0, "hold toggles while dealt");
    p.draw();
    let held_after_draw = p.held;
    p.toggle_hold(1);
    assert_eq!(p.held, held_after_draw, "no holds after the draw");
}

#[test]
fn history_ring_is_bounded_and_newest_first() {
    // Drive the ring through real cash-outs: each banks a distinct win.
    let mut p = Poker::new(3);
    assert!(p.history_at(0).is_none());
    for k in 0..(HIST_LEN + 4) {
        p.win = 10 * (k as i32 + 1);
        p.cash_out();
    }
    let newest = p.history_at(0).expect("newest history");
    assert_eq!(newest.amount, 10 * (HIST_LEN + 4) as i32);
    assert_eq!(newest.outcome, 0, "cash-out rows are outcome 0");
    let oldest = p.history_at(HIST_LEN - 1).expect("oldest kept");
    assert_eq!(oldest.amount, 10 * 5 as i32, "ring keeps the last HIST_LEN entries");
    assert!(p.history_at(HIST_LEN).is_none(), "ring is bounded");
    // Sequence numbers strictly decrease as we walk back.
    for i in 1..HIST_LEN {
        assert!(p.history_at(i).unwrap().seq < p.history_at(i - 1).unwrap().seq);
    }
}

#[test]
fn shell_and_bridge_wiring_present() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let main = std::fs::read_to_string(root.join("src/main.rs")).unwrap();
    assert!(main.contains("mod videopoker;"), "videopoker module not declared");
    let shell = std::fs::read_to_string(root.join("src/shell.rs")).unwrap();
    for needle in [
        "fn poker_command(",
        "poker_step(p)",
        "\"gamble red\" => { p.gamble(true); }",
        "\"gamble black\" => { p.gamble(false); }",
        "crate::videopoker::render",
        "crate::afteregypt::god_seed()",
        "BODY_POKER",
        // The bridge mirrors this receipt to close the body-awareness loop.
        "hand=",
        "held=",
        "rank=",
    ] {
        assert!(shell.contains(needle), "shell.rs missing poker wiring {:?}", needle);
    }
    let creature = std::fs::read_to_string(root.join("src/creature.rs")).unwrap();
    for needle in [
        "BODY_POKER",
        "\"poker\" => Some(BODY_POKER)",
        "BODY_POKER => \"poker\"",
        "strip_prefix(\"body \")",
        "body: BODY_POKER",
    ] {
        assert!(creature.contains(needle), "creature.rs missing {:?}", needle);
    }
    let afteregypt = std::fs::read_to_string(root.join("src/afteregypt.rs")).unwrap();
    assert!(afteregypt.contains("pub fn god_seed()"), "god_seed not exposed");
    let bridge = std::fs::read_to_string(root.join("src/bin/temple_bridge.rs")).unwrap();
    for needle in [
        "fn poker_turn_step(",
        "\"poker next\"",
        "PENDING_GAMBLE",
        "fn validate_poker(",
        "BET RED OR BLACK?",
        "fn turn_body_cmds_if_needed(",
    ] {
        assert!(bridge.contains(needle), "bridge missing poker hook {:?}", needle);
    }
}
