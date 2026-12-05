#!/usr/bin/env python3
"""A Claude Code-like TUI for recording golden byte streams (record.py runs it on a pty).

Draws the way Claude Code's Ink renderer does: inline (no alternate screen), static lines printed
once above a dynamic region that is erased line by line (ESC[2K ESC[1A …) and redrawn on every
change, truecolor accents, a hidden cursor with an inverse-video caret, bracketed paste and focus
reporting turned on. Its permission dialog and AskUserQuestion list copy Claude Code 2.x's wording
and layout (see core/donut-hc/tests/fixtures/prompts/*.recorded.txt), so a replayed screen can be
fed to donut-hc's prompt parser. Deterministic: no clocks or random content on screen.

  fake_claude.py              permission flow:  type a request, Enter, Bash permission dialog
  fake_claude.py --question   AskUserQuestion flow
"""

import fcntl
import os
import signal
import struct
import sys
import termios
import time
import tty

ORANGE = "\x1b[38;2;215;119;87m"
BLUE = "\x1b[38;2;177;185;249m"
GRAY = "\x1b[38;2;153;153;153m"
GREEN = "\x1b[38;2;78;186;101m"
DIM = "\x1b[2m"
BOLD = "\x1b[1m"
INV = "\x1b[7m"
RST = "\x1b[0m"

QUESTION = "--question" in sys.argv


def out(s):
    os.write(1, s.encode())


def width():
    try:
        _, cols, _, _ = struct.unpack("HHHH", fcntl.ioctl(1, termios.TIOCGWINSZ, b"\0" * 8))
        return max(cols, 20)
    except OSError:
        return 80


class Ui:
    def __init__(self):
        self.height = 0  # lines the dynamic region took last time
        self.input = ""
        self.mode = "input"  # input | spinner | permission | question
        self.spin = 0
        self.sel = 0

    def static(self, lines):
        self.erase()
        out("".join(line + "\r\n" for line in lines))
        self.draw()

    def erase(self):
        if self.height:
            out("\x1b[2K\x1b[1A" * (self.height - 1) + "\x1b[2K\x1b[G")
        self.height = 0

    def frame(self):
        w = width()
        rule = GRAY + "─" * w + RST
        if self.mode == "input":
            return [rule, f"> {self.input}{INV} {RST}", rule, f"  {GRAY}? for shortcuts{RST}"]
        if self.mode == "spinner":
            glyph = "·✢✳✶✻✽"[self.spin % 6]
            dots = "." * (self.spin % 3 + 1)
            return [f"{ORANGE}{glyph} Pondering{dots}{RST} {GRAY}(esc to interrupt){RST}", "", rule,
                    f"> {INV} {RST}", rule]
        if self.mode == "permission":
            opts = ["Yes", "Yes, and don't ask again for rm commands in this project",
                    "No, and tell Claude what to do differently (esc)"]
            lines = [BLUE + "─" * w + RST, f" {BOLD}{BLUE}Bash command{RST}", "",
                     "   rm -rf build && cargo build", f"   {GRAY}Remove the build directory and rebuild{RST}", "",
                     " Do you want to proceed?"]
            for i, o in enumerate(opts):
                if i == self.sel:
                    lines.append(f" {BLUE}❯ {i + 1}. {o}{RST}")
                else:
                    lines.append(f"   {i + 1}. {o}")
            return lines + ["", f" {GRAY}Esc to cancel · Tab to amend{RST}"]
        # question
        opts = [("mosh", "Survives roaming and sleep"), ("ssh", "Plain PTY over SSH"), ("Type something.", None)]
        lines = [GRAY + "─" * w + RST, f" {INV} ☐ Transport {RST}", "", f"{BOLD}Which transport should the session use?{RST}", ""]
        for i, (o, d) in enumerate(opts):
            lines.append(f"{BLUE}❯ {i + 1}. {o}{RST}" if i == self.sel else f"  {i + 1}. {o}")
            if d:
                lines.append(f"     {GRAY}{d}{RST}")
        return lines + ["", f"{GRAY}Enter to select · ↑/↓ to navigate · Esc to cancel{RST}"]

    def draw(self):
        self.erase()
        w = width()
        lines = [clip(line, w) for line in self.frame()]
        out("\r\n".join(lines))
        self.height = len(lines)


def clip(line, w):
    """Cut a styled line to w columns (escape sequences cost nothing; our glyphs are 1 column)."""
    res, n, i = "", 0, 0
    while i < len(line):
        if line[i] == "\x1b":
            j = line.index("m", i) + 1
            res, i = res + line[i:j], j
            continue
        if n == w:
            break
        res, n, i = res + line[i], n + 1, i + 1
    return res + (RST if "\x1b" in line else "")


def main():
    ui = Ui()
    fd = 0
    saved = termios.tcgetattr(fd)
    tty.setraw(fd)
    signal.signal(signal.SIGWINCH, lambda *_: ui.draw())
    try:
        out("\x1b]0;✳ Claude Code\x07\x1b[?25l\x1b[?2004h\x1b[?1004h")
        w = min(width(), 58)
        bar = "─" * (w - 2)
        pad = lambda s: f"{ORANGE}│{RST} {s}{' ' * (w - 4 - len(s))} {ORANGE}│{RST}"
        ui.static([f"{ORANGE}╭{bar}╮{RST}", pad("✻ Welcome to Claude Code!"),
                   pad(""), pad("/help for help, /status for your current setup"), pad(""), pad("cwd: ~/project"),
                   f"{ORANGE}╰{bar}╯{RST}", ""])
        while True:
            try:
                data = os.read(fd, 64).decode(errors="replace")
            except InterruptedError:
                continue
            if not data or "\x04" in data:
                break
            handle(ui, data)
    finally:
        ui.erase()
        out("\x1b[?1004l\x1b[?2004l\x1b[?25h")
        termios.tcsetattr(fd, termios.TCSADRAIN, saved)


def handle(ui, data):
    if ui.mode == "input":
        if data == "\r":
            request = ui.input
            ui.input = ""
            ui.static([f"{DIM}> {request}{RST}", ""])
            ui.mode = "spinner"
            for ui.spin in range(8):
                ui.draw()
                time.sleep(0.08)
            if QUESTION:
                ui.mode, ui.sel = "question", 0
                ui.static([f"{GREEN}⏺{RST} I need one decision before I open the session.", ""])
            else:
                ui.mode, ui.sel = "permission", 0
                ui.static([f"{GREEN}⏺{RST} I'll remove the build directory and rebuild.", "",
                           f"{GREEN}⏺{RST} {BOLD}Bash{RST}(rm -rf build && cargo build)", f"  ⎿  {GRAY}Running…{RST}", ""])
        elif data == "\x7f":
            ui.input = ui.input[:-1]
            ui.draw()
        elif data.isprintable():
            ui.input += data
            ui.draw()
        return
    if data in ("\x1b[A", "\x1bOA"):
        ui.sel = max(0, ui.sel - 1)
    elif data in ("\x1b[B", "\x1bOB"):
        ui.sel = min(2, ui.sel + 1)
    elif data.isdigit() and 1 <= int(data) <= 3:
        ui.sel = int(data) - 1
        data = "\r"
    if data != "\r":
        ui.draw()
        return
    mode, ui.mode = ui.mode, "input"
    if mode == "question":
        choice = ["mosh", "ssh", "something else"][ui.sel]
        ui.static([f"{GRAY}  ⎿  User answered: {choice}{RST}", "", f"{GREEN}⏺{RST} Finished: the session uses {choice}.", ""])
    elif ui.sel == 2:
        ui.static([f"{GRAY}  ⎿  Interrupted by user{RST}", ""])
    else:
        ui.static([f"{GREEN}⏺{RST} {BOLD}Bash{RST}(rm -rf build && cargo build)", "  ⎿  Removed build/",
                   "     Compiling donut v0.1.0", "     \x1b[1;32mFinished\x1b[0m `dev` profile [unoptimized] target(s)",
                   "", f"{GREEN}⏺{RST} Done: the build directory was removed and the project rebuilt.", ""])


if __name__ == "__main__":
    main()
