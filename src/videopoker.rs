//! Video poker for TempleRust (port of the React "$MPS Video Poker" app).
//! Pure integer game logic: deck, 5-card draw, pay table, credits, red/black
//! gamble. No I/O, no floats, no heap - the shell and creature render it.
//!
//! Move to `src/videopoker.rs`, add `mod videopoker;` to src/main.rs.
//! Wiring brief is in the conversation / templerust-ring0-games.md.

pub const STARTING_CREDITS: i32 = 20;
pub const MAX_BET: i32 = 20;
pub const MIN_BET: i32 = 5;
pub const MAX_GAMBLE_ATTEMPTS: u8 = 5;
pub const N_CARDS: usize = 5;
pub const DECK_LEN: usize = 53;
pub const HIST_LEN: usize = 12;
/// The single joker/wild card in the deck (American Poker II).
pub const JOKER: Card = Card { suit: 4, value: 0 };
pub const WILD: Card = Card { suit: 4, value: 0 };
pub const JOKER_CARD: Card = Card { suit: 4, value: 0 };

/// One gamble-history row (HistoryLog.tsx): outcome 0 = cashed out, 1 = lost.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct HistoryItem {
    pub outcome: u8,
    pub amount: i32,
    pub streak: u8,
    pub seq: u32,
    pub final_card: Option<Card>,
}

/// suit: 0 = S, 1 = H, 2 = D, 3 = C. value: 2..=14 (J=11, Q=12, K=13, A=14).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Card { pub suit: u8, pub value: u8 }

impl Card {
    pub fn is_joker(self) -> bool { self.suit >= 4 || self.value < 2 || self.value > 14 }
    pub fn is_red(self) -> bool { !self.is_joker() && (self.suit == 1 || self.suit == 2) }
    pub fn rank_char(self) -> u8 {
        if self.is_joker() { return b'N'; }
        match self.value {
            14 => b'A', 13 => b'K', 12 => b'Q', 11 => b'J', 10 => b'T',
            v => b'0' + v,
        }
    }
    pub fn suit_char(self) -> u8 {
        if self.is_joker() { return b'*'; }
        [b'S', b'H', b'D', b'C'][self.suit as usize]
    }
}

/// Deterministic LCG: same seed -> same deck -> same game, forever.
#[derive(Clone, Copy)]
pub struct Rng(u64);

impl Rng {
    pub const fn new(seed: u64) -> Self { Rng(seed | 1) }
    pub fn next_u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (self.0 >> 33) as u32
    }
    pub fn range(&mut self, n: u32) -> u32 { if n == 0 { 0 } else { self.next_u32() % n } }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HandRank {
    FiveOfAKind, RoyalFlush, StraightFlush, Four, FullHouse, Flush, Straight,
    Three, TwoPair, JacksOrBetter, None,
}

impl HandRank {
    /// Pay table from the React app (multiplied by the bet).
    pub fn payout(self) -> i32 {
        match self {
            HandRank::FiveOfAKind => 3000,
            HandRank::RoyalFlush => 1500,
            HandRank::StraightFlush => 400,
            HandRank::Four => 200,
            HandRank::FullHouse => 60,
            HandRank::Flush => 45,
            HandRank::Straight => 35,
            HandRank::Three => 25,
            HandRank::TwoPair => 15,
            HandRank::JacksOrBetter => 1,
            HandRank::None => 0,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            HandRank::FiveOfAKind => "FIVE OF A KIND",
            HandRank::RoyalFlush => "ROYAL FLUSH",
            HandRank::StraightFlush => "STRAIGHT FLUSH",
            HandRank::Four => "FOUR OF A KIND",
            HandRank::FullHouse => "FULL HOUSE",
            HandRank::Flush => "FLUSH",
            HandRank::Straight => "STRAIGHT",
            HandRank::Three => "THREE OF A KIND",
            HandRank::TwoPair => "TWO PAIR",
            HandRank::JacksOrBetter => "JACKS OR BETTER",
            HandRank::None => "NO WIN",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Phase { Betting, Dealt, Drawn, Gamble }

pub struct GambleRound { pub bet_win: i32, pub streak: u8, pub last_card: Option<Card> }

pub struct Poker {
    pub credits: i32,
    pub bet: i32,
    pub hand: [Card; N_CARDS],
    pub held: [bool; N_CARDS],
    pub winning: [bool; N_CARDS],
    pub deck: [Card; DECK_LEN],
    pub deck_pos: usize,
    pub phase: Phase,
    pub win: i32,
    pub streak: u8,
    pub rank: HandRank,
    pub rng: Rng,
    pub last_revealed: Option<Card>,
    /// true = smart hold (TempleRust), false = faithful React strategy.
    pub smart: bool,
    pub history: [HistoryItem; HIST_LEN],
    pub hist_n: usize,
    pub hist_head: usize,
    pub seq: u32,
}

impl Poker {
    pub fn new(seed: u64) -> Self {
        let mut p = Poker {
            credits: STARTING_CREDITS,
            bet: 5,
            hand: [Card { suit: 0, value: 2 }; N_CARDS],
            held: [false; N_CARDS],
            winning: [false; N_CARDS],
            deck: [Card { suit: 0, value: 2 }; DECK_LEN],
            deck_pos: 0,
            phase: Phase::Betting,
            win: 0,
            streak: 0,
            rank: HandRank::None,
            rng: Rng::new(seed),
            last_revealed: None,
            smart: true,
            history: [HistoryItem { outcome: 0, amount: 0, streak: 0, seq: 0, final_card: None }; HIST_LEN],
            hist_n: 0,
            hist_head: 0,
            seq: 0,
        };
        p.fill_deck();
        p
    }

    fn fill_deck(&mut self) {
        let mut i = 0usize;
        for suit in 0..4u8 {
            for value in 2..=14u8 {
                self.deck[i] = Card { suit, value };
                i += 1;
            }
        }
        // One joker (wild) in the deck, per American Poker II.
        self.deck[i] = Card { suit: 4, value: 0 };
        i += 1;
        let _ = i;
        self.deck_pos = 0;
    }

    fn shuffle(&mut self) {
        self.fill_deck();
        let mut i = DECK_LEN;
        while i > 1 {
            i -= 1;
            let j = self.rng.range(i as u32 + 1) as usize;
            self.deck.swap(i, j);
        }
        self.deck_pos = 0;
    }

    fn next_card(&mut self) -> Card {
        if self.deck_pos >= DECK_LEN { self.shuffle(); }
        let c = self.deck[self.deck_pos];
        self.deck_pos += 1;
        c
    }

    /// Start a hand: charges the bet and deals 5 cards.
    pub fn deal(&mut self) -> bool {
        if self.phase != Phase::Betting || self.bet <= 0 || self.credits < self.bet {
            return false;
        }
        self.credits -= self.bet;
        self.shuffle();
        for i in 0..N_CARDS { self.hand[i] = self.next_card(); }
        self.held = if self.smart { auto_hold_smart(&self.hand) } else { auto_hold_faithful(&self.hand) };
        self.winning = [false; N_CARDS];
        self.win = 0;
        self.rank = HandRank::None;
        self.phase = Phase::Dealt;
        true
    }

    pub fn toggle_hold(&mut self, i: usize) {
        if self.phase == Phase::Dealt && i < N_CARDS { self.held[i] = !self.held[i]; }
    }

    /// Replace unheld cards, evaluate, set the win.
    pub fn draw(&mut self) -> bool {
        if self.phase != Phase::Dealt { return false; }
        for i in 0..N_CARDS {
            if !self.held[i] { self.hand[i] = self.next_card(); }
        }
        self.rank = evaluate(&self.hand);
        self.win = self.rank.payout() * self.bet;
        for i in 0..N_CARDS { self.winning[i] = self.rank != HandRank::None; }
        self.phase = Phase::Drawn;
        true
    }

    fn push_history(&mut self, outcome: u8, amount: i32, streak: u8, final_card: Option<Card>) {
        self.history[self.hist_head] = HistoryItem { outcome, amount, streak, seq: self.seq, final_card };
        self.seq += 1;
        self.hist_head = (self.hist_head + 1) % HIST_LEN;
        if self.hist_n < HIST_LEN { self.hist_n += 1; }
    }

    /// Newest-first history item `i` (0 = most recent), for rendering.
    pub fn history_at(&self, i: usize) -> Option<HistoryItem> {
        if i >= self.hist_n { return None; }
        let idx = (self.hist_head + HIST_LEN - 1 - i) % HIST_LEN;
        Some(self.history[idx])
    }

    /// Bank the win.
    pub fn cash_out(&mut self) {
        if self.win > 0 || self.streak > 0 {
            let (amt, st) = (self.win, self.streak);
            self.push_history(0, amt, st, None);
        }
        self.credits += self.win;
        self.win = 0;
        self.streak = 0;
        self.phase = Phase::Betting;
        self.last_revealed = None;
    }

    /// Enter red/black gamble with a pending win.
    pub fn start_gamble(&mut self) -> bool {
        if self.phase != Phase::Drawn || self.win <= 0 { return false; }
        self.phase = Phase::Gamble;
        true
    }

    /// One gamble round. `guess_red` picks red, else black.
    /// Returns true if the player won (win doubled).
    pub fn gamble(&mut self, guess_red: bool) -> bool {
        if self.phase != Phase::Gamble { return false; }
        // Reveal from a fresh shuffle so the deck is not correlated with the hand.
        let mut r = [(Card { suit: 0, value: 2 }); DECK_LEN];
        self.fill_deck();
        for i in 0..DECK_LEN { r[i] = self.deck[i]; }
        let j = self.rng.range(DECK_LEN as u32) as usize;
        let card = r[j];
        self.last_revealed = Some(card);
        let won = card.is_red() == guess_red;
        if won {
            self.win = self.win.saturating_mul(2);
            self.streak += 1;
            if self.streak >= MAX_GAMBLE_ATTEMPTS {
                self.cash_out();
            } else {
                // Back to the cards: the doubled pot is shown on the drawn
                // hand, and another `d`/`g` starts the next double.
                self.phase = Phase::Drawn;
            }
        } else {
            let lost = self.win;
            let streak = self.streak + 1;
            self.push_history(1, lost, streak, Some(card));
            self.win = 0;
            self.streak = 0;
            self.phase = Phase::Drawn;
        }
        won
    }

    pub fn bet_up(&mut self) {
        if self.phase != Phase::Betting { return; }
        self.bet = (self.bet * 2).min(MAX_BET).min(self.credits.max(MIN_BET));
    }
    pub fn bet_down(&mut self) {
        if self.phase != Phase::Betting { return; }
        self.bet = (self.bet / 2).max(MIN_BET);
    }
    pub fn bet_max(&mut self) {
        if self.phase != Phase::Betting { return; }
        self.bet = MAX_BET.min(self.credits);
    }

    /// One autonomous turn: deal -> auto-hold -> draw. Used when the creature
    /// wants to show a new hand every LLM turn.
    pub fn auto_turn(&mut self) {
        match self.phase {
            Phase::Betting => { if self.credits < self.bet { self.credits = STARTING_CREDITS; self.bet = 5; } self.deal(); }
            Phase::Dealt => { self.draw(); }
            Phase::Drawn | Phase::Gamble => { self.cash_out(); }
        }
    }
}

/// UI actions from Controls.tsx / GambleView.tsx, as a state machine.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action { Deal, Draw, CashOut, Double, BetUp, BetDown, BetMax }

impl Poker {
    /// Mirrors the React Controls disabled logic.
    pub fn enabled(&self, a: Action) -> bool {
        let max_bet = MAX_BET.min(self.credits);
        match a {
            Action::Deal => self.phase != Phase::Dealt && self.bet > 0 && self.credits >= self.bet,
            Action::Draw => self.phase == Phase::Dealt,
            Action::CashOut => self.phase == Phase::Gamble || self.win > 0,
            Action::Double => self.phase == Phase::Drawn && self.win > 0,
            Action::BetUp => self.phase == Phase::Betting && self.bet < max_bet,
            Action::BetDown => self.phase == Phase::Betting && self.bet > MIN_BET,
            Action::BetMax => self.phase == Phase::Betting && self.bet != max_bet,
        }
    }
}

fn is_joker_card(c: Card) -> bool { c.is_joker() }

/// Rank a 5-card hand with no wild cards.
fn evaluate_plain(hand: &[Card; N_CARDS]) -> HandRank {
    let mut counts = [0u8; 15];
    for c in hand { if !is_joker_card(*c) { counts[c.value as usize] += 1; } }
    // Flush: all non-joker? For plain, all cards same suit.
    let flush = hand.iter().all(|c| c.suit == hand[0].suit);
    let mut vs: [u8; N_CARDS] = [0; N_CARDS];
    for i in 0..N_CARDS { vs[i] = hand[i].value; }
    vs.sort_unstable();
    let mut uniq = 1usize;
    for i in 1..N_CARDS { if vs[i] != vs[i - 1] { uniq += 1; } }
    let straight = uniq == 5 && (vs[4] - vs[0] == 4 || (vs[4] == 14 && vs[3] == 5 && vs[0] == 2));

    let mut four = false; let mut three = false; let mut pairs = 0;
    for v in 2..=14 {
        match counts[v] {
            4 => four = true,
            3 => three = true,
            2 => pairs += 1,
            _ => {}
        }
    }
    let has_jacks_pair = (11..=14).any(|v| counts[v] == 2);

    if flush && straight && vs[4] == 14 && vs[0] == 10 { return HandRank::RoyalFlush; }
    if flush && straight { return HandRank::StraightFlush; }
    if four { return HandRank::Four; }
    if three && pairs == 1 { return HandRank::FullHouse; }
    if flush { return HandRank::Flush; }
    if straight { return HandRank::Straight; }
    if three { return HandRank::Three; }
    if pairs == 2 { return HandRank::TwoPair; }
    if pairs == 1 && has_jacks_pair { return HandRank::JacksOrBetter; }
    HandRank::None
}

fn rank_score(r: HandRank) -> i32 { r.payout() }

/// Rank a 5-card hand (handles the single joker as a wild).
pub fn evaluate(hand: &[Card; N_CARDS]) -> HandRank {
    let joker_idx = hand.iter().position(|c| is_joker_card(*c));
    let Some(idx) = joker_idx else { return evaluate_plain(hand); };
    // Replace the joker with every possible card and keep the best rank.
    let mut best = HandRank::None;
    for suit in 0..4u8 {
        for value in 2..=14u8 {
            let mut h = *hand;
            h[idx] = Card { suit, value };
            let r = evaluate_plain(&h);
            if rank_score(r) > rank_score(best) { best = r; }
        }
    }
    // Also allow five of a kind: handled by replacement matching existing rank.
    // But five of a kind needs 4 same + joker; replacement candidate equal to
    // that rank yields four->? Actually evaluate_plain counts 4 of a rank as Four,
    // not Five. Need special-case: if any rank has 4 copies among non-jokers,
    // the joker makes five of a kind.
    let mut counts = [0u8; 15];
    for (i, c) in hand.iter().enumerate() {
        if i == idx { continue; }
        counts[c.value as usize] += 1;
    }
    if counts.iter().any(|&n| n == 4) { 
        if HandRank::FiveOfAKind.payout() > best.payout() { best = HandRank::FiveOfAKind; }
    }
    best
}

/// Faithful port of the React `autoHoldStrategy`: keep exactly the winning
/// cards of a made hand, otherwise discard everything.
pub fn auto_hold_faithful(hand: &[Card; N_CARDS]) -> [bool; N_CARDS] {
    let rank = evaluate(hand);
    if rank != HandRank::None { winning_cards(hand, rank) } else { [false; N_CARDS] }
}

/// Per-card winning flags, port of `getWinningCards`.
pub fn winning_cards(hand: &[Card; N_CARDS], rank: HandRank) -> [bool; N_CARDS] {
    let mut w = [false; N_CARDS];
    match rank {
        HandRank::FiveOfAKind | HandRank::RoyalFlush | HandRank::StraightFlush | HandRank::Flush | HandRank::Straight => {
            w = [true; N_CARDS];
        }
        HandRank::Four | HandRank::FullHouse | HandRank::Three
        | HandRank::TwoPair | HandRank::JacksOrBetter => {
            let targets: &[u8] = match rank {
                HandRank::Four => &[4],
                HandRank::FullHouse => &[3, 2],
                HandRank::Three => &[3],
                HandRank::TwoPair | HandRank::JacksOrBetter => &[2],
                _ => &[],
            };
            for v in 2..=14u8 {
                let n = hand.iter().filter(|c| c.value == v).count() as u8;
                if targets.contains(&n) {
                    if rank == HandRank::JacksOrBetter && v < 11 { continue; }
                    for i in 0..N_CARDS { if hand[i].value == v { w[i] = true; } }
                }
            }
        }
        HandRank::None => {}
    }
    if rank != HandRank::None {
        for i in 0..N_CARDS { if hand[i].is_joker() { w[i] = true; } }
    }
    w
}

/// Smarter hold strategy (TempleRust addition): keep pairs, trips, fours, any
/// flush draw of 4+, and the highest J+ card. Better EV than the original,
/// which discards a low pair.
pub fn auto_hold_smart(hand: &[Card; N_CARDS]) -> [bool; N_CARDS] {
    let mut held = [false; N_CARDS];
    let mut counts = [0u8; 15];
    for c in hand { if !c.is_joker() { counts[c.value as usize] += 1; } }

    // Always keep the joker.
    for i in 0..N_CARDS { if hand[i].is_joker() { held[i] = true; } }

    // Keep any value that appears 2+ times.
    for i in 0..N_CARDS { if counts[hand[i].value as usize] >= 2 { held[i] = true; } }
    if held.iter().any(|&h| h) { return held; }

    // 4-card flush draw.
    for suit in 0..4u8 {
        let n = hand.iter().filter(|c| c.suit == suit).count();
        if n >= 4 { for i in 0..N_CARDS { if hand[i].suit == suit { held[i] = true; } } return held; }
    }

    // Keep the highest J+ card.
    let mut best = usize::MAX; let mut best_v = 0u8;
    for i in 0..N_CARDS { if hand[i].value >= 11 && hand[i].value > best_v { best_v = hand[i].value; best = i; } }
    if best != usize::MAX { held[best] = true; }
    held
}

// ---- render layout (body band y 308..676) ---------------------------------
// The table owns the body band only: the creature's head stays in the head
// band (y 8..136) and the reply text in the text band (y 144..300). The
// kernel implements PokerCanvas on the framebuffer console; the gate
// implements it as a recorder, so the layout is testable without a screen.
//
// Every element fills exactly its own region before drawing. Clearing the
// whole body band per frame (459k pixels) was a visible flash under QEMU;
// targeted fills keep redraws to what actually changed size.

pub const CARD_W: i32 = 100;
pub const CARD_H: i32 = 140;
pub const CARD_Y: i32 = 380;
pub const CARD_GAP: i32 = 40;
pub const CARD_X0: i32 = 302;
pub const STATUS_Y: i32 = 330;
pub const BOTTOM_Y: i32 = 560;
pub const HINT_Y: i32 = 600;
/// Body band bounds (mirrors console::BODY_BAND_*).
pub const BAND_Y0: i32 = 308;
pub const BAND_Y1: i32 = 676;
/// Width of the right-hand column (revealed gamble card / LAST label).
pub const SIDE_X: i32 = 1080;
/// Compact centre panel (BODY_ALL): mirrors console::BODY_C_*.
pub const CENTER_X0: i32 = 432;
pub const CENTER_W: i32 = 408;
pub const COMPACT_CARD_W: i32 = 64;
pub const COMPACT_CARD_H: i32 = 96;
pub const COMPACT_CARD_Y: i32 = 400;
pub const COMPACT_CARD_GAP: i32 = 12;
pub const COMPACT_CARD_X0: i32 = 452;

pub fn card_x(i: usize) -> i32 { CARD_X0 + i as i32 * (CARD_W + CARD_GAP) }

/// Minimal drawing surface used by `render`: a solid fill, a rectangle
/// outline and one text row.
pub trait PokerCanvas {
    fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, color: u8);
    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: u8);
    fn text(&mut self, x: i32, y: i32, s: &str, color: u8);
}

fn push_str(buf: &mut [u8], n: &mut usize, s: &str) {
    for b in s.bytes() {
        if *n < buf.len() { buf[*n] = b; *n += 1; }
    }
}

fn push_int(buf: &mut [u8], n: &mut usize, v: i32) {
    let mut tmp = [0u8; 12];
    let mut len = 0usize;
    let mut v = v.max(0) as u32;
    if v == 0 { tmp[0] = b'0'; len = 1; }
    while v > 0 { tmp[len] = b'0' + (v % 10) as u8; v /= 10; len += 1; }
    while len > 0 { len -= 1; if *n < buf.len() { buf[*n] = tmp[len]; *n += 1; } }
}

fn emit(buf: &[u8], n: usize) -> &str {
    core::str::from_utf8(&buf[..n]).unwrap_or("?")
}

/// A fixed-capacity rendered text line (no heap in ring-0).
#[derive(Clone, Copy)]
pub struct Line { buf: [u8; 72], len: usize }

impl Line {
    pub fn as_str(&self) -> &str { emit(&self.buf, self.len) }
}

/// Persistent info row: `CREDITS 1000  BET 250  POT 0  STREAK 0`.
/// POT is the pending win, STREAK the consecutive doubles won.
pub fn info_line(p: &Poker) -> Line {
    let mut l = Line { buf: [0u8; 72], len: 0 };
    push_str(&mut l.buf, &mut l.len, "CREDITS ");
    push_int(&mut l.buf, &mut l.len, p.credits);
    push_str(&mut l.buf, &mut l.len, "  BET ");
    push_int(&mut l.buf, &mut l.len, p.bet);
    push_str(&mut l.buf, &mut l.len, "  POT ");
    push_int(&mut l.buf, &mut l.len, p.win);
    push_str(&mut l.buf, &mut l.len, "  STREAK ");
    push_int(&mut l.buf, &mut l.len, p.streak as i32);
    l
}

/// Phase-specific key legend listing only actions that can be pressed right
/// now (a bet key disappears at its limit, double only with a win, red/black
/// only while the double is pending).
pub fn legend(p: &Poker) -> Line {
    let mut l = Line { buf: [0u8; 72], len: 0 };
    let (b, n) = (&mut l.buf, &mut l.len);
    match p.phase {
        Phase::Betting => {
            push_str(b, n, "[D] DEAL");
            if p.enabled(Action::BetDown) { push_str(b, n, "   [-] BET DOWN"); }
            if p.enabled(Action::BetUp) { push_str(b, n, "   [+] BET UP"); }
            if p.enabled(Action::BetMax) { push_str(b, n, "   [M] MAX"); }
        }
        Phase::Dealt => push_str(b, n, "[1-5] HOLD/UNHOLD   [D] DRAW"),
        Phase::Drawn => {
            if p.win > 0 { push_str(b, n, "[C] CASH   [D] DOUBLE"); }
            else { push_str(b, n, "[D] DEAL AGAIN"); }
        }
        Phase::Gamble => push_str(b, n, "[R] RED   [B] BLACK   [C] CASH"),
    }
    l
}

/// One-key table actions. Phase-aware: a key only maps when its action is
/// actually available (r/b only while a gamble is pending, holds only while
/// dealt, double only on a drawn win).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum KeyAction {
    Deal, Draw, DealAgain, Next, Hold(usize),
    BetUp, BetDown, BetMax, Cash, Double, GambleRed, GambleBlack, Leave,
}

pub fn key_action(key: u8, p: &Poker) -> Option<KeyAction> {
    match key {
        b'd' | b'D' | b' ' => Some(match p.phase {
            Phase::Betting => KeyAction::Deal,
            Phase::Dealt => KeyAction::Draw,
            // After a win `d` doubles (the next step); after a loss it deals
            // again. `g` stays as an explicit double alias.
            Phase::Drawn => if p.win > 0 { KeyAction::Double } else { KeyAction::DealAgain },
            Phase::Gamble => KeyAction::Next,
        }),
        b'1'..=b'5' => if p.phase == Phase::Dealt {
            Some(KeyAction::Hold((key - b'1') as usize))
        } else {
            None
        },
        b'+' => Some(KeyAction::BetUp),
        b'-' => Some(KeyAction::BetDown),
        b'm' | b'M' => Some(KeyAction::BetMax),
        b'c' | b'C' => Some(KeyAction::Cash),
        b'g' | b'G' => if p.phase == Phase::Drawn && p.win > 0 { Some(KeyAction::Double) } else { None },
        b'r' | b'R' => if p.phase == Phase::Gamble { Some(KeyAction::GambleRed) } else { None },
        b'b' | b'B' => if p.phase == Phase::Gamble { Some(KeyAction::GambleBlack) } else { None },
        b'q' | b'Q' => Some(KeyAction::Leave),
        _ => None,
    }
}

/// Draw the whole poker body: info row, five cards (or backs), rank / gamble
/// prompt, key legend. Card outline: held = YELLOW, winning = LIGHT_GREEN,
/// else the suit colour (red suits LIGHT_RED, black LIGHT_GRAY); glyphs use
/// the same suit colour. Each element fills only its own region first.
pub fn render(p: &Poker, c: &mut impl PokerCanvas) { render_layout(p, c, false); }

/// Compact centre-panel legend (fits the 408px panel).
pub fn legend_compact(p: &Poker) -> &'static str {
    match p.phase {
        Phase::Betting => "[D] DEAL [+/-] BET [M] MAX",
        Phase::Dealt => "[1-5] HOLD [D] DRAW",
        Phase::Drawn => if p.win > 0 { "[C] CASH [D] DOUBLE" } else { "[D] DEAL AGAIN" },
        Phase::Gamble => "[R] RED [B] BLACK [C] CASH",
    }
}

/// Render just the five cards. `frame=0` preserves the original static
/// output; positive frames add a per-card moving scanline + shimmer inside
/// each card. Rank/suit, holds, winning, phase and card state are unchanged.
/// Rank/suit glyphs are drawn after shimmer so animation never hides them.
pub fn render_cards(p: &Poker, c: &mut impl PokerCanvas, compact: bool, frame: u32) {
    let (cw, chh, cy, x0, gap) = if compact {
        (COMPACT_CARD_W, COMPACT_CARD_H, COMPACT_CARD_Y, COMPACT_CARD_X0, COMPACT_CARD_GAP)
    } else {
        (CARD_W, CARD_H, CARD_Y, CARD_X0, CARD_GAP)
    };
    let card_x = |i: usize| x0 + i as i32 * (cw + gap);
    let shimmer_col = |i: usize| if (frame as usize + i) % 2 == 0 { 15 } else { 8 };

    if p.phase == Phase::Betting {
        // Nothing was dealt: the hand array is the 2S placeholder. Show five
        // card backs instead of fake cards.
        let inset = if compact { 6 } else { 8 };
        for i in 0..N_CARDS {
            let x = card_x(i);
            c.fill(x - 1, cy - 1, cw + 2, chh + 2, 0);
            c.rect(x, cy, cw, chh, 9);
            c.rect(x + inset, cy + inset, cw - 2 * inset, chh - 2 * inset, 1);
            if frame > 0 && cw - 2 * inset - 2 > 0 {
                let room = (chh - 2 * inset - 2).max(1);
                let scan = inset + 1 + (frame as i32 + i as i32 * 7).rem_euclid(room);
                c.fill(x + inset + 1, cy + scan, cw - 2 * inset - 2, 1, shimmer_col(i));
            }
        }
    } else {
        let (rank_dy, suit_dy) = if compact { (18, 54) } else { (30, 80) };
        for i in 0..N_CARDS {
            let x = card_x(i);
            let card = p.hand[i];
            // Half the deck is red (hearts and diamonds): the outline carries the
            // suit colour, except when held (YELLOW) or winning (LIGHT_GREEN)
            // must stand out. Rank and suit glyphs use the same suit colour.
            let suit_col = if card.is_red() { 12 } else { 7 };
            let outline = if p.winning[i] { 10 } else if p.held[i] { 14 } else { suit_col };
            c.fill(x - 1, cy - 1, cw + 2, chh + 2, 0);
            c.rect(x, cy, cw, chh, outline);
            if frame > 0 && cw > 4 {
                let room = (chh - 4).max(1);
                let scan = 1 + (frame as i32 + i as i32 * 7).rem_euclid(room);
                c.fill(x + 1, cy + scan, cw - 2, 1, shimmer_col(i));
            }
            let r = [card.rank_char()];
            let s = [card.suit_char()];
            if let Ok(t) = core::str::from_utf8(&r) { c.text(x + cw / 2 - 8, cy + rank_dy, t, suit_col); }
            if let Ok(t) = core::str::from_utf8(&s) { c.text(x + cw / 2 - 8, cy + suit_dy, t, suit_col); }
        }
    }
}

/// Draw the whole poker body. `compact` is the BODY_ALL centre-panel layout
/// (64x96 cards at y400 inside x432..840); otherwise the full table.
/// Card outline: held = YELLOW, winning = LIGHT_GREEN, else the suit colour
/// (red suits LIGHT_RED, black LIGHT_GRAY); glyphs use the same suit colour.
/// Each element fills only its own region first.
pub fn render_layout(p: &Poker, c: &mut impl PokerCanvas, compact: bool) {
    let left = if compact { CENTER_X0 + 8 } else { 24 };

    // Info row.
    if compact {
        // No panel fill: in babel mode the fractal and drawing underneath
        // must stay visible. Only each element's own line/cell is filled
        // before it redraws, so old glyphs never ghost.
        let mut b = [0u8; 48];
        let mut n = 0usize;
        push_str(&mut b, &mut n, "CR ");
        push_int(&mut b, &mut n, p.credits);
        push_str(&mut b, &mut n, " BET ");
        push_int(&mut b, &mut n, p.bet);
        push_str(&mut b, &mut n, " POT ");
        push_int(&mut b, &mut n, p.win);
        c.text(left, STATUS_Y, emit(&b, n), if p.win > 0 { 10 } else { 14 });
    } else {
        c.fill(16, STATUS_Y, 1232, 18, 0);
        c.text(24, STATUS_Y, info_line(p).as_str(), if p.win > 0 { 10 } else { 14 });
    }

    render_cards(p, c, compact, 0);
    if p.phase == Phase::Betting {
        // Bible table + title inside the poker panel (rewritten by Babel).
        let pd_x = if compact { CENTER_X0 + CENTER_W / 2 - 80 } else { 552 };
        let pd_y = if compact { COMPACT_CARD_Y + 40 } else { CARD_Y + 62 };
        c.fill(pd_x - 8, pd_y - 8, 240, 20, 0);
        c.text(pd_x, pd_y, "TOWER OF BABEL", 15);
    }

    if !compact {
        // Right column: the double-up card. Face-down while the choice is
        // pending, face-up once revealed (and it stays visible afterwards,
        // like the 90s machine).
        c.fill(SIDE_X - 10, CARD_Y - 1, CARD_W + 22, CARD_H + 2, 0);
        if p.phase == Phase::Gamble || p.last_revealed.is_some() {
            c.rect(SIDE_X, CARD_Y, CARD_W, CARD_H, 15);
            match p.last_revealed {
                Some(card) => {
                    let col = if card.is_red() { 12 } else { 7 };
                    let r = [card.rank_char()];
                    let s = [card.suit_char()];
                    if let Ok(t) = core::str::from_utf8(&r) { c.text(SIDE_X + CARD_W / 2 - 8, CARD_Y + 30, t, col); }
                    if let Ok(t) = core::str::from_utf8(&s) { c.text(SIDE_X + CARD_W / 2 - 8, CARD_Y + 80, t, col); }
                }
                None => c.text(SIDE_X + CARD_W / 2 - 8, CARD_Y + 60, "?", 15),
            }
        }
    }

    // Bottom line: rank / prompt, plus the LAST card where it fits.
    if compact {
        c.fill(CENTER_X0, BOTTOM_Y, CENTER_W, 18, 0);
        if p.phase == Phase::Gamble {
            c.text(left, BOTTOM_Y, "BET RED OR BLACK?", 13);
        } else {
            let col = if p.win > 0 { 10 } else { 15 };
            c.text(left, BOTTOM_Y, p.rank.name(), col);
            if let Some(card) = p.last_revealed {
                let mut b = [0u8; 32];
                let mut k = 0usize;
                push_str(&mut b, &mut k, "LAST ");
                push_str(&mut b, &mut k, core::str::from_utf8(&[card.rank_char()]).unwrap_or("?"));
                push_str(&mut b, &mut k, " ");
                push_str(&mut b, &mut k, core::str::from_utf8(&[card.suit_char()]).unwrap_or("?"));
                c.text(CENTER_X0 + CENTER_W - 120, BOTTOM_Y, emit(&b, k), 7);
            }
        }
    } else {
        c.fill(16, BOTTOM_Y, 1040, 18, 0);
        c.fill(SIDE_X, BOTTOM_Y, 176, 18, 0);
        if p.phase == Phase::Gamble {
            // The 1990s machine's wording: doubling is optional, keeping is one key.
            c.text(24, BOTTOM_Y, "RED OR BLACK TO DOUBLE - COLLECT TO KEEP", 13);
        } else {
            let col = if p.win > 0 { 10 } else { 15 };
            c.text(24, BOTTOM_Y, p.rank.name(), col);
            if let Some(card) = p.last_revealed {
                let mut b = [0u8; 32];
                let mut k = 0usize;
                push_str(&mut b, &mut k, "LAST ");
                push_str(&mut b, &mut k, core::str::from_utf8(&[card.rank_char()]).unwrap_or("?"));
                push_str(&mut b, &mut k, " ");
                push_str(&mut b, &mut k, core::str::from_utf8(&[card.suit_char()]).unwrap_or("?"));
                c.text(SIDE_X + 20, BOTTOM_Y, emit(&b, k), 7);
            }
        }
    }

    // Legend.
    if compact {
        c.fill(CENTER_X0, HINT_Y, CENTER_W, 18, 0);
        c.text(left, HINT_Y, legend_compact(p), 8);
    } else {
        c.fill(16, HINT_Y, 1240, 18, 0);
        c.text(24, HINT_Y, legend(p).as_str(), 8);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(suit: u8, value: u8) -> Card { Card { suit, value } }

    #[test]
    fn royal_flush_is_top() {
        let h = [card(0,10), card(0,11), card(0,12), card(0,13), card(0,14)];
        assert_eq!(evaluate(&h), HandRank::RoyalFlush);
        assert_eq!(evaluate(&h).payout(), 1500);
    }

    #[test]
    fn wheel_is_a_straight() {
        let h = [card(0,14), card(1,2), card(2,3), card(3,4), card(0,5)];
        assert_eq!(evaluate(&h), HandRank::Straight);
    }

    #[test]
    fn pairs_and_friends() {
        let two_pair = [card(0,2), card(1,2), card(2,9), card(3,9), card(0,14)];
        assert_eq!(evaluate(&two_pair), HandRank::TwoPair);
        let low_pair = [card(0,2), card(1,2), card(2,9), card(3,10), card(0,14)];
        assert_eq!(evaluate(&low_pair), HandRank::None, "pair of 2s pays nothing");
        let jacks = [card(0,11), card(1,11), card(2,9), card(3,10), card(0,14)];
        assert_eq!(evaluate(&jacks), HandRank::JacksOrBetter);
        let full = [card(0,4), card(1,4), card(2,4), card(3,8), card(0,8)];
        assert_eq!(evaluate(&full), HandRank::FullHouse);
    }

    #[test]
    fn deal_draw_cash_flow_is_bounded() {
        let mut p = Poker::new(7);
        let before = p.credits;
        assert!(p.deal());
        assert_eq!(p.credits, before - p.bet);
        assert!(p.draw());
        p.cash_out();
        assert_eq!(p.phase, Phase::Betting);
        assert!(p.credits >= before - p.bet, "cash-out never loses more than the bet");
    }

    #[test]
    fn same_seed_same_deck() {
        let mut a = Poker::new(42);
        let mut b = Poker::new(42);
        a.deal(); b.deal();
        assert_eq!(a.hand, b.hand, "deterministic deck per seed");
    }

    #[test]
    fn auto_turn_cycles_phases() {
        let mut p = Poker::new(9);
        assert_eq!(p.phase, Phase::Betting);
        p.auto_turn();               // deal
        assert_eq!(p.phase, Phase::Dealt);
        p.auto_turn();               // draw
        assert_eq!(p.phase, Phase::Drawn);
        p.auto_turn();               // cash
        assert_eq!(p.phase, Phase::Betting);
    }

    #[test]
    fn bet_bounds_are_clamped() {
        let mut p = Poker::new(3);
        for _ in 0..20 { p.bet_up(); }
        assert!(p.bet <= MAX_BET);
        for _ in 0..20 { p.bet_down(); }
        assert_eq!(p.bet, MIN_BET);
    }

    #[test]
    fn smart_hold_keeps_made_pairs() {
        let h = [card(0,5), card(1,5), card(2,9), card(3,10), card(0,13)];
        let held = auto_hold_smart(&h);
        assert!(held[0] && held[1], "pair kept");
        assert!(!held[2] && !held[3], "junk discarded");
    }

    #[test]
    fn faithful_hold_discards_a_low_pair() {
        let h = [card(0,5), card(1,5), card(2,9), card(3,10), card(0,13)];
        assert_eq!(auto_hold_faithful(&h), [false; 5], "React strategy discards a low pair");
    }

    #[test]
    fn winning_cards_mark_only_the_paying_group() {
        let two_pair = [card(0,2), card(1,2), card(2,9), card(3,9), card(0,14)];
        let w = winning_cards(&two_pair, HandRank::TwoPair);
        assert!(w[0] && w[1] && w[2] && w[3] && !w[4]);
        let low_pair = [card(0,2), card(1,2), card(2,9), card(3,10), card(0,14)];
        assert_eq!(winning_cards(&low_pair, HandRank::None), [false; 5]);
        let jacks = [card(0,11), card(1,11), card(2,9), card(3,10), card(0,14)];
        let w = winning_cards(&jacks, HandRank::JacksOrBetter);
        assert!(w[0] && w[1] && !w[2] && !w[3] && !w[4]);
    }

    #[test]
    fn controls_enable_by_phase() {
        let mut p = Poker::new(5);
        assert!(p.enabled(Action::Deal));
        assert!(!p.enabled(Action::Draw));
        assert!(p.enabled(Action::BetUp) || p.bet >= MAX_BET.min(p.credits));
        p.deal();
        assert!(!p.enabled(Action::Deal));
        assert!(!p.enabled(Action::BetUp));
        assert!(p.enabled(Action::Draw));
        p.draw();
        if p.win > 0 { assert!(p.enabled(Action::CashOut)); assert!(p.enabled(Action::Double)); }
        else { assert!(p.enabled(Action::Deal), "deal again after a loss"); }
    }

    #[test]
    fn history_rings_newest_first() {
        let mut p = Poker::new(13);
        for _ in 0..3 {
            p.deal(); p.draw();
            p.win = 10; p.streak = 1; p.phase = Phase::Drawn;
            p.cash_out();
        }
        assert_eq!(p.hist_n, 3);
        let newest = p.history_at(0).unwrap();
        let oldest = p.history_at(2).unwrap();
        assert!(newest.seq > oldest.seq, "newest first");
        assert_eq!(p.history_at(3), None);
        for _ in 0..20 { p.deal(); p.draw(); p.win = 10; p.cash_out(); }
        assert_eq!(p.hist_n, HIST_LEN, "ring is bounded");
    }

    #[test]
    fn gamble_doubles_or_zeroes() {
        let mut p = Poker::new(11);
        p.deal(); p.draw();
        if p.win == 0 { p.win = 100; p.phase = Phase::Drawn; }
        assert!(p.start_gamble());
        let w = p.win;
        let won = p.gamble(true);
        if won { assert_eq!(p.win, w * 2); } else { assert_eq!(p.win, 0); }
        assert!(p.last_revealed.is_some());
    }
}
