#!/usr/bin/env python3
"""Gate: TICTACTOE renders, keys change it, kernel state intact, minimax unbeatable."""
import hashlib
import os
import random
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)
sys.path.insert(0, ROOT)

from engine import autonomous as au  # noqa: E402
from engine import protocol as proto  # noqa: E402
from engine import vlm_agent as va  # noqa: E402

SOCK = "/tmp/temple-tictactoe.sock"
MON = "/tmp/temple-tictactoe-mon.sock"

LINES = ((0, 1, 2), (3, 4, 5), (6, 7, 8), (0, 3, 6),
         (1, 4, 7), (2, 5, 8), (0, 4, 8), (2, 4, 6))


def winner(b):
    for a, c, d in LINES:
        if b[a] and b[a] == b[c] == b[d]:
            return b[a]
    return 0


def full(b):
    return 0 not in b


def minimax(b, turn, me, depth):
    """Pure-Python mirror of src/tictactoe.rs (full 9-ply, depth only weights score)."""
    w = winner(b)
    if w:
        return 10 - depth if w == me else depth - 10
    if full(b):
        return 0
    best = -100 if turn == me else 100
    for i in range(9):
        if b[i] == 0:
            nb = list(b)
            nb[i] = turn
            s = minimax(nb, 2 if turn == 1 else 1, me, depth + 1)
            best = max(best, s) if turn == me else min(best, s)
    return best


def ai_move(board):
    best_s, best_i = -100, 0
    for i in range(9):
        if board[i] == 0:
            nb = list(board)
            nb[i] = 2
            s = minimax(nb, 1, 2, 1)
            if s > best_s:
                best_s, best_i = s, i
    return best_i


def exhaustive() -> tuple:
    """Enumerate every human strategy against the deterministic kernel policy."""
    stack = [[0] * 9]
    games = human_wins = kernel_wins = draws = 0
    while stack:
        b = stack.pop()
        if winner(b) or full(b):
            games += 1
            w = winner(b)
            if w == 1:
                human_wins += 1
            elif w == 2:
                kernel_wins += 1
            else:
                draws += 1
            continue
        for i in range(9):
            if b[i] == 0:
                nb = list(b)
                nb[i] = 1
                if not winner(nb) and not full(nb):
                    nb[ai_move(nb)] = 2
                stack.append(nb)
    return games, human_wins, kernel_wins, draws


def play_live(session, opener: int, rng: random.Random) -> int:
    """Play one game against the live QEMU kernel; return mirror's final winner."""
    board = [0] * 9
    session.send_key("n")  # kernel has no auto-reset between games
    board[opener] = 1
    session.send_key(str(opener + 1))
    while not winner(board) and not full(board):
        board[ai_move(board)] = 2
        legal = [i for i in range(9) if board[i] == 0]
        if not legal:
            break
        h = rng.choice(legal)
        board[h] = 1
        session.send_key(str(h + 1))
    return winner(board)


def main() -> int:
    results = []
    games, hw, kw, dr = exhaustive()
    print(f"EXHAUSTIVE games={games} human_wins={hw} kernel_wins={kw} draws={dr}")
    results.append(("exhaustive_no_human_win", hw == 0 and games > 0))

    with tempfile.TemporaryDirectory() as tmp:
        session = va.QemuGameSession("tictactoe", serial_path=SOCK, monitor_path=MON)
        try:
            png = session.frame_png()
            results.append(("real_png_frame", png[:8] == b"\x89PNG\r\n\x1a\n"))
            results.append(("frame_has_content", len(png) > 1000))

            hashes = [hashlib.sha256(png).hexdigest()]
            for key in ("1", "4", "9", "2"):
                session.send_key(key)
                hashes.append(hashlib.sha256(session.frame_png()).hexdigest())
            results.append(("keys_change_frames", len(set(hashes)) >= 2))

            session.send_key("n")
            time.sleep(0.3)
            results.append(("new_game_renders", len(session.frame_png()) > 1000))

            # Live scripted games: all nine openings, then random legal replies.
            rng = random.Random(0xC0FFEE)
            live = [play_live(session, opener, rng) for opener in range(9)]
            print(f"LIVE mirror results: {live}")
            session.send_key("q")
            time.sleep(0.4)
            st = session.stats()
            print(f"LIVE kernel counters: {st}")
            results.append(("live_kernel_zero_human_wins", st.get("ttt_wins") == 0))
            results.append(("live_host_table_has_putc", st.get("host_table_entries") == 11))
        finally:
            session.close()

    results.append(("kernel_image_new_anchor", au.sha256_file(va.IMAGE) == au.RELEASE_IMAGE_SHA256))
    for name, passed in results:
        print(f"{'PASS' if passed else 'FAIL'}  {name}")
    ok = all(passed for _, passed in results)
    print("TICTACTOE_MILESTONE5:", "ALL_PASS" if ok else "FAILURES_PRESENT")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
