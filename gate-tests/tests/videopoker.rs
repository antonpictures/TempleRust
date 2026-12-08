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
    fills: Vec<(i32, i32, i32, i32, u8)>,
}

impl Recorder {
    fn new() -> Self { Recorder { crc: 0xFFFF_FFFF, rects: Vec::new(), texts: Vec::new(), fills: Vec::new() } }
    fn mix(&mut self, v: u8) {
        self.crc ^= v as u32;
        for _ in 0..8 {
            self.crc = if self.crc & 1 != 0 { (self.crc >> 1) ^ 0xEDB8_8320 } else { self.crc >> 1 };
        }
    }
}

impl PokerCanvas for Recorder {
    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u8) {
        self.fills.push((x, y, w, h, color));
        for v in [x as u8, y as u8, w as u8, h as u8, color] { self.mix(v); }
    }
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
    // Targeted fills: each element clears only its own region, never the
    // whole body band (which read as a flash under QEMU).
    let r = render_to(&a);
    assert!(!r.fills.is_empty(), "render must fill its element regions");
    let filled: i64 = r.fills.iter().map(|f| (f.2 as i64) * (f.3 as i64)).sum();
    let band = ((BAND_Y1 - BAND_Y0) as i64) * 1240;
    assert!(filled < band / 2, "filled {} px, band {} px: clear is not targeted", filled, band);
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
            for &(_, y, _, h, _) in &r.fills {
                assert!(y >= BAND_Y0, "fill top {} above body band", y);
                assert!(y + h <= BAND_Y1, "fill bottom {} below body band", y + h);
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
fn betting_shows_card_backs_not_the_placeholder_hand() {
    // Poker::new leaves hand = five 2S placeholders; in Betting they must
    // never be drawn as real cards.
    let p = Poker::new(5);
    assert_eq!(p.phase, Phase::Betting);
    assert_eq!(p.hand[0], Card { suit: 0, value: 2 }, "the placeholder hand");
    let r = render_to(&p);
    assert!(r.texts.iter().any(|t| t.2 == "TOWER OF BABEL"), "betting must prompt for a deal");
    assert!(r.texts.iter().all(|t| t.2 != "2" && t.2 != "S"),
        "no placeholder rank/suit glyphs in betting: {:?}",
        r.texts.iter().map(|t| &t.2).collect::<Vec<_>>());
    // Five card backs, each an outer frame at the standard card geometry.
    assert_eq!(r.rects.iter().filter(|&&(_, y, w, h, _)| y == CARD_Y && w == CARD_W && h == CARD_H).count(), 5);
    // Once dealt, real cards replace the backs.
    let mut d = Poker::new(5);
    d.deal();
    let rd = render_to(&d);
    assert!(!rd.texts.iter().any(|t| t.2 == "TOWER OF BABEL"), "backs must give way after a deal");
}

#[test]
fn compact_render_stays_in_centre_panel() {
    let mut p = Poker::new(5);
    p.deal();
    let mut r = Recorder::new();
    render_layout(&p, &mut r, true);
    for &(x, y, w, h, _) in &r.rects {
        assert!(x >= 432 && x + w <= 840, "rect x{}..{} escapes the centre panel", x, x + w);
        assert!(y >= BAND_Y0 && y + h <= BAND_Y1, "rect y{}..{} escapes the body band", y, y + h);
    }
    for &(x, y, _, _) in &r.texts {
        assert!(x >= 432 && x < 840, "text x{} escapes the centre panel", x);
        assert!(y >= BAND_Y0);
    }
    for &(x, _, w, _, _) in &r.fills {
        assert!(x >= 432 && x + w <= 840, "fill x{}..{} escapes the centre panel", x, x + w);
    }
    // No black cover: nothing fills the whole panel (the layers beneath
    // must stay visible in compact mode).
    assert!(r.fills.iter().all(|f| (f.2 as i64) * (f.3 as i64) < 408 * 368),
        "compact render must not fill the whole panel: {:?}", r.fills);
    assert!(r.texts.iter().any(|t| t.2.starts_with("CR ")), "compact info row missing");
    assert!(r.rects.iter().any(|&(_, y, w, h, _)| y == 400 && w == 64 && h == 96),
        "compact cards must be 64x96 at y400");
    // Betting compact: backs + TOWER OF BABEL, still inside the panel.
    let b = Poker::new(5);
    let mut rb = Recorder::new();
    render_layout(&b, &mut rb, true);
    assert!(rb.texts.iter().any(|t| t.2 == "TOWER OF BABEL"));
    assert!(rb.rects.iter().all(|&(x, _, w, _, _)| x >= 432 && x + w <= 840));
}

#[test]
fn info_row_shows_money() {
    let mut p = Poker::new(5);
    assert_eq!(info_line(&p).as_str(), "CREDITS 20  BET 5  POT 0  STREAK 0");
    p.win = 500;
    p.streak = 2;
    assert_eq!(info_line(&p).as_str(), "CREDITS 20  BET 5  POT 500  STREAK 2");
    // The row is on screen in every phase.
    for _ in 0..5 {
        p.auto_turn();
        let r = render_to(&p);
        assert!(r.texts.iter().any(|t| t.1 == STATUS_Y && t.2.starts_with("CREDITS ")),
            "info row missing in phase {:?}", p.phase);
    }
}

#[test]
fn key_action_table_per_phase() {
    let mut p = Poker::new(5);
    // Betting
    assert_eq!(key_action(b'd', &p), Some(KeyAction::Deal));
    assert_eq!(key_action(b' ', &p), Some(KeyAction::Deal), "space deals");
    assert_eq!(key_action(b'+', &p), Some(KeyAction::BetUp));
    assert_eq!(key_action(b'-', &p), Some(KeyAction::BetDown));
    assert_eq!(key_action(b'm', &p), Some(KeyAction::BetMax));
    assert_eq!(key_action(b'1', &p), None, "no holds before a deal");
    assert_eq!(key_action(b'r', &p), None, "red needs the gamble");
    assert_eq!(key_action(b'b', &p), None, "black needs the gamble");
    assert_eq!(key_action(b'g', &p), None, "double needs a drawn win");
    assert_eq!(key_action(b'q', &p), Some(KeyAction::Leave));
    // Dealt
    p.deal();
    assert_eq!(key_action(b'd', &p), Some(KeyAction::Draw));
    assert_eq!(key_action(b' ', &p), Some(KeyAction::Draw), "space draws");
    assert_eq!(key_action(b'3', &p), Some(KeyAction::Hold(2)));
    assert_eq!(key_action(b'g', &p), None, "no double before the draw");
    p.draw();
    // Drawn, no win: d (and space) deal again.
    p.win = 0;
    assert_eq!(key_action(b'd', &p), Some(KeyAction::DealAgain));
    assert_eq!(key_action(b' ', &p), Some(KeyAction::DealAgain));
    assert_eq!(key_action(b'1', &p), None, "holds end with the draw");
    // Drawn with a win: d doubles (the next step) and g is the alias.
    p.win = 100;
    assert_eq!(key_action(b'd', &p), Some(KeyAction::Double));
    assert_eq!(key_action(b' ', &p), Some(KeyAction::Double), "space doubles on a win");
    assert_eq!(key_action(b'g', &p), Some(KeyAction::Double));
    assert_eq!(key_action(b'c', &p), Some(KeyAction::Cash));
    // Gamble
    p.phase = Phase::Gamble;
    assert_eq!(key_action(b'r', &p), Some(KeyAction::GambleRed));
    assert_eq!(key_action(b'b', &p), Some(KeyAction::GambleBlack));
    assert_eq!(key_action(b'c', &p), Some(KeyAction::Cash));
    assert_eq!(key_action(b'd', &p), Some(KeyAction::Next));
    // Unknown keys do nothing.
    assert_eq!(key_action(b'?', &p), None);
}

#[test]
fn legend_shows_only_pressable_keys() {
    let mut p = Poker::new(5);
    assert_eq!(legend(&p).as_str(), "[D] DEAL   [+] BET UP   [M] MAX");
    // At the bet limit the bet keys disappear from the legend.
    p.bet = MAX_BET.min(p.credits);
    let l = legend(&p);
    assert!(!l.as_str().contains("[+] BET UP"), "bet up at max: {}", l.as_str());
    assert!(!l.as_str().contains("[M] MAX"), "max at max: {}", l.as_str());
    p.bet = MIN_BET;
    assert!(!legend(&p).as_str().contains("[-] BET DOWN"), "bet down at min");
    p.deal();
    assert_eq!(legend(&p).as_str(), "[1-5] HOLD/UNHOLD   [D] DRAW");
    p.draw();
    if p.win > 0 {
        assert_eq!(legend(&p).as_str(), "[C] CASH   [D] DOUBLE");
    } else {
        assert_eq!(legend(&p).as_str(), "[D] DEAL AGAIN");
    }
    p.phase = Phase::Gamble;
    assert_eq!(legend(&p).as_str(), "[R] RED   [B] BLACK   [C] CASH");
    // Every advertised key is pressable in that phase, for many states.
    for phase in [Phase::Betting, Phase::Dealt, Phase::Drawn, Phase::Gamble] {
        for win in [0, 100] {
            p.phase = phase;
            p.win = win;
            p.bet = 250;
            p.credits = 1000;
            let l = legend(&p);
            let s = l.as_str();
            for key in ['d', 'c', 'g', 'r', 'b', 'm', '+', '-', '1'] {
                let advertised = match key {
                    'd' => s.contains("[D]"),
                    'c' => s.contains("[C]"),
                    'g' => s.contains("[G]"),
                    'r' => s.contains("[R]"),
                    'b' => s.contains("[B]"),
                    'm' => s.contains("[M]"),
                    '+' => s.contains("[+]"),
                    '-' => s.contains("[-]"),
                    '1' => s.contains("[1-5]"),
                    _ => false,
                };
                if advertised {
                    assert!(key_action(key as u8, &p).is_some(),
                        "phase {:?} win {} advertises {:?} but it is disabled:\n{}", phase, win, key, s);
                }
            }
        }
    }
}

#[test]
fn double_round_returns_to_the_cards() {
    let mut p = Poker::new(11);
    p.deal();
    p.draw();
    p.win = 100;
    p.phase = Phase::Drawn;
    assert!(p.start_gamble());
    assert_eq!(p.phase, Phase::Gamble);
    let won = p.gamble(true);
    if won {
        // One double round, then back to the cards with the doubled pot
        // (not stuck in the gamble).
        assert_eq!(p.phase, Phase::Drawn, "a won double returns to the cards");
        assert_eq!(p.win, 200);
        assert!(key_action(b'd', &p) == Some(KeyAction::Double), "d doubles again");
    } else {
        assert_eq!(p.phase, Phase::Drawn);
        assert_eq!(p.win, 0);
    }
}

#[test]
fn bet_never_exceeds_credits() {
    for seed in [1u64, 5, 9, 77] {
        let mut p = Poker::new(seed);
        p.credits = 300;
        for _ in 0..20 { p.bet_up(); p.bet_max(); }
        assert!(p.bet <= p.credits, "bet {} > credits {}", p.bet, p.credits);
        p.bet_max();
        assert_eq!(p.bet, 20, "max bet is min(MAX_BET, credits)");
        for _ in 0..20 { p.bet_down(); }
        assert_eq!(p.bet, MIN_BET);
    }
}

#[test]
fn table_auto_plays_and_the_bridge_defers() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let shell = std::fs::read_to_string(root.join("src/shell.rs")).unwrap();
    for needle in [
        "static mut POKER_AUTO: bool = true;",
        "const POKER_AUTO_PERIOD: u64 = 45;",
        "fn poker_auto_tick()",
        "if POKER_AUTO {",
        "\"auto on\" => { unsafe { POKER_AUTO = true; } }",
        "\"auto off\" => { unsafe { POKER_AUTO = false; } }",
        "if p.phase != Phase::Gamble { poker_step(p); }",
    ] {
        assert!(shell.contains(needle), "shell.rs missing auto-play wiring {:?}", needle);
    }
    // A manual command restarts the countdown instead of fighting the user.
    let pc = &shell[shell.find("fn poker_command").expect("poker_command")..];
    assert!(pc.contains("POKER_AUTO_TICKS = 0;"), "manual commands must reset the auto clock");
    // The receipt tells the bridge the kernel is driving.
    assert!(shell.contains("serial::puts(\"[POKER] auto=\")"));
    let bridge = std::fs::read_to_string(root.join("src/bin/temple_bridge.rs")).unwrap();
    assert!(bridge.contains("stig_send(stream_lock, \"poker status\")"),
        "bridge must only refresh the mirror while the kernel auto-plays");
}

#[test]
fn poker_static_persists_across_commands() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let shell = std::fs::read_to_string(root.join("src/shell.rs")).unwrap();
    assert!(shell.contains("static mut POKER: Option<crate::videopoker::Poker> = None;"),
        "the table must be one static per boot");
    let with = &shell[shell.find("pub fn with_poker").expect("with_poker")..];
    let with = &with[..with.find("\n}").expect("with_poker end")];
    assert!(with.contains("if (*q).is_none()"), "the table initializes only when absent");
    assert_eq!(with.matches("Poker::new").count(), 1,
        "exactly one construction site, inside the is_none guard");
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
    assert!(r.texts.iter().any(|t| t.2 == "RED OR BLACK TO DOUBLE - COLLECT TO KEEP"),
        "the 90s machine's wording: {:?}", r.texts.iter().map(|t| &t.2).collect::<Vec<_>>());
    assert!(r.texts.iter().any(|t| t.2 == "?"), "face-down card before the guess");
    // After the guess the card is revealed and stays visible on the cards.
    p.gamble(true);
    let r2 = render_to(&p);
    assert_eq!(p.phase, Phase::Drawn, "one double round returns to the cards");
    assert!(!r2.texts.iter().any(|t| t.2 == "?"), "revealed card replaces the face-down one");
    assert!(r2.texts.iter().any(|t| t.2.starts_with("LAST ")), "the revealed card is labelled");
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
fn continuous_card_shimmer_advances_without_changing_card_content() {
    let mut p = Poker::new(42);
    p.deal();

    let mut frame0 = Recorder::new();
    render_cards(&p, &mut frame0, true, 0);
    let texts0 = frame0.texts.clone();
    let rects0 = frame0.rects.clone();
    let fills0 = frame0.fills.clone();

    let mut frame1 = Recorder::new();
    render_cards(&p, &mut frame1, true, 1);
    let mut frame2 = Recorder::new();
    render_cards(&p, &mut frame2, true, 2);

    assert_eq!(frame0.texts, frame1.texts, "rank/suit glyphs must not change");
    assert_eq!(frame1.texts, frame2.texts);
    assert_eq!(frame0.rects, frame1.rects, "card outlines must not change");
    assert_eq!(frame1.rects, frame2.rects);
    assert_eq!(frame1.fills.len(), fills0.len() + N_CARDS, "one moving scanline per card");
    assert_ne!(frame1.fills, frame2.fills, "shimmer advances every frame");
    assert_eq!(frame0.fills, fills0);

    // Convenience checks on immutable source-rendering data.
    assert_eq!(texts0, frame1.texts);
    assert_eq!(rects0, frame1.rects);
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
        "poker_key_command(b' ')",
        "poker_key_command(ch)",
        "ch == b' ' || ch == b'd' || ch == b'D'",
        "\"gamble red\" => { p.gamble(true); }",
        "\"gamble black\" => { p.gamble(false); }",
        "crate::videopoker::render",
        "fn render_poker_cards_tick()",
        "render_poker_cards_tick();",
        "crate::videopoker::render_cards",
        "crate::afteregypt::god_seed()",
        "BODY_POKER",
        // The bridge mirrors this receipt to close the body-awareness loop.
        "hand=",
        "held=",
        "rank=",
        // Live panel pong + gutters in babel mode.
        "fn pong_demo_tick()",
        "fn draw_gutters()",
        // Continuous layers on the shell clock.
        "fn fractal_animate_tick()",
        "fn poker_blink_tick()",
        "fn egypt_strip_tick()",
        "fn bricks_demo_tick()",
        "fn poker_pulse_tick()",
        "god_word_at",
    ] {
        assert!(shell.contains(needle), "shell.rs missing poker wiring {:?}", needle);
    }
    let creature = std::fs::read_to_string(root.join("src/creature.rs")).unwrap();
    for needle in [
        "BODY_POKER",
        "\"poker\" => Some(BODY_POKER)",
        "BODY_POKER => \"poker\"",
        "strip_prefix(\"body \")",
        "body: BODY_ALL",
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
