#!/usr/bin/env python3
"""Record real terminal sessions as byte streams for donut-term's golden replay tests.

Each session runs a real program (vim, top, tmux, git, less, a shell, a Claude Code-like TUI) in a
pseudo-terminal on this machine, types scripted keys, and writes what the program printed to
core/donut-term/tests/golden/<name>.rec:

    donut-rec 1 <cols> <rows>\n          header: the pty size the program started with
    o <len>\n<len raw bytes>             output, one record per read() from the pty master
    r <cols> <rows>\n                    the pty was resized here (TIOCSWINSZ; the kernel sends SIGWINCH)
    m <label>\n                          checkpoint: the golden snapshots the screen here

Sessions run with an empty environment, a throwaway HOME and cwd, fixed git identities and dates,
so no personal paths or names reach the recording. As a last line of defence the stream is
scanned for the login name, host name and home path: the login and host names are replaced with
same-length placeholders (layout stays intact), and a recording that still mentions a home or temp
path is refused.

Usage: record.py [--out DIR] [session ...]     (default: every session)
"""

import os
import pty
import re
import select
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
import fcntl
import termios

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", ".."))
DEFAULT_OUT = os.path.join(REPO, "core", "donut-term", "tests", "golden")

ESC = b"\x1b"
ENTER = b"\r"
DOWN = b"\x1b[B"
UP = b"\x1b[A"


class Rec:
    """A child on a pty plus the record stream of what it printed."""

    def __init__(self, argv, env, cwd, cols, rows):
        self.records = [f"donut-rec 1 {cols} {rows}\n".encode()]
        self.cols, self.rows = cols, rows
        pid, fd = pty.fork()
        if pid == 0:  # child: the pty slave is stdin/stdout/stderr and the controlling tty
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
            os.chdir(cwd)
            try:
                os.execve(argv[0], argv, env)
            finally:
                os._exit(127)
        self.pid, self.fd = pid, fd
        self.alive = True

    def pump(self, quiet=0.4, limit=10.0, until=None):
        """Read output until `quiet` seconds pass with none (or `until` appears), at most `limit`."""
        start = time.monotonic()
        last = start
        seen = b""
        while self.alive:
            now = time.monotonic()
            if now - start > limit:
                break
            if until is None and now - last > quiet:
                break
            r, _, _ = select.select([self.fd], [], [], 0.05)
            if not r:
                continue
            try:
                data = os.read(self.fd, 65536)
            except OSError:
                data = b""
            if not data:
                self.alive = False
                break
            self.records.append(f"o {len(data)}\n".encode() + data)
            last = time.monotonic()
            if until is not None:
                seen = (seen + data)[-4096:]
                if until in seen:
                    until = None  # found: now wait for quiet
        return self

    def send(self, data, quiet=0.4, limit=10.0, until=None):
        os.write(self.fd, data)
        return self.pump(quiet, limit, until)

    def type(self, text, delay=0.02):
        """Type key by key, like a person (programs see separate reads)."""
        for ch in text:
            os.write(self.fd, ch.encode())
            time.sleep(delay)
            self.pump(quiet=0.01, limit=0.2)
        return self

    def resize(self, cols, rows):
        fcntl.ioctl(self.fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
        self.records.append(f"r {cols} {rows}\n".encode())
        self.cols, self.rows = cols, rows
        return self

    def mark(self, label):
        assert re.fullmatch(r"[a-z0-9-]+", label) and label != "end", label  # "end" is the final screen
        self.records.append(f"m {label}\n".encode())
        return self

    def finish(self, grace=3.0):
        deadline = time.monotonic() + grace
        while self.alive and time.monotonic() < deadline:
            self.pump(quiet=0.2, limit=0.5)
            pid, _ = os.waitpid(self.pid, os.WNOHANG)
            if pid:
                break
        try:
            os.kill(self.pid, signal.SIGKILL)  # only the child this recorder forked
        except ProcessLookupError:
            pass
        try:
            os.waitpid(self.pid, 0)
        except ChildProcessError:
            pass
        os.close(self.fd)
        return b"".join(self.records)


# ---- environment ----------------------------------------------------------------------------

def base_env(home, extra=None):
    env = {
        "PATH": "/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin",
        "HOME": home,
        "TERM": "xterm-256color",
        "LANG": "en_US.UTF-8",
        "LC_ALL": "en_US.UTF-8",
        "USER": "donut",
        "LOGNAME": "donut",
        "SHELL": "/bin/sh",
        "PS1": "$ ",
        "BASH_SILENCE_DEPRECATION_WARNING": "1",
        "GIT_CONFIG_NOSYSTEM": "1",
        "GIT_CONFIG_GLOBAL": os.path.join(home, ".gitconfig"),
        "LESSHISTFILE": "-",
        "TZ": "UTC",
    }
    env.update(extra or {})
    return env


def shell(work, home, cols=80, rows=24):
    return Rec(["/bin/sh", "-i"], base_env(home), work, cols, rows).pump()


def git(work, *args, date="2026-01-05T09:00:00Z"):
    env = base_env(os.path.join(work, ".."), {
        "GIT_AUTHOR_NAME": "Donut Test", "GIT_AUTHOR_EMAIL": "test@example.invalid",
        "GIT_COMMITTER_NAME": "Donut Test", "GIT_COMMITTER_EMAIL": "test@example.invalid",
        "GIT_AUTHOR_DATE": date, "GIT_COMMITTER_DATE": date,
    })
    subprocess.run(["git", *args], cwd=work, env=env, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def make_repo(work):
    """A small repo with branches and merges, so `git log --graph` draws real lanes."""
    os.makedirs(work)
    git(work, "init", "-q", "-b", "main")
    day = [0]

    def commit(msg, path, text):
        day[0] += 1
        with open(os.path.join(work, path), "a") as f:
            f.write(text + "\n")
        git(work, "add", path)
        git(work, "commit", "-q", "-m", msg, date=f"2026-01-{day[0]:02d}T09:00:00Z")

    commit("init: empty terminal core", "README.md", "# donut")
    commit("feat: vt parser", "term.rs", "parser")
    git(work, "switch", "-q", "-c", "feat/sftp")
    commit("feat: sftp browser", "sftp.rs", "browse")
    commit("fix: sftp symlink loop", "sftp.rs", "loop")
    git(work, "switch", "-q", "main")
    commit("feat: mosh transport", "mosh.rs", "mosh")
    git(work, "switch", "-q", "-c", "feat/keys")
    commit("feat: key bar", "keys.rs", "esc ctrl tab")
    git(work, "switch", "-q", "main")
    day[0] += 1
    git(work, "merge", "-q", "--no-ff", "-m", "merge: feat/sftp", "feat/sftp", date=f"2026-01-{day[0]:02d}T09:00:00Z")
    commit("docs: layouts", "README.md", "layouts")
    day[0] += 1
    git(work, "merge", "-q", "--no-ff", "-m", "merge: feat/keys", "feat/keys", date=f"2026-01-{day[0]:02d}T09:00:00Z")
    git(work, "tag", "v0.1.0")
    commit("fix: wide chars at the right margin", "term.rs", "wide")


UNICODE = """\
emoji: 😀 🎉 👍🏽 🇺🇸 ✅ ❤️ ⭐ end
cjk:   日本語のテキスト 中文字符 한국어 ｆｕｌｌｗｉｄｔｈ end
comb:  e\u0301 a\u0308 n\u0303 Z\u0335\u0321 o\u0302\u0323 q\u0307 end
zwj:   👨\u200d👩\u200d👧\u200d👦 🏳\ufe0f\u200d🌈 👩🏽\u200d💻 🧑\u200d🚀 end
rtl:   שלום עולם · مرحبا بالعالم · abc אבג 123 end
bidi:  \u202eevil\u202c \u2066iso\u2069 \u200bzero\u200bwidth end
box:   ┌─┬─┐ ╭──╮ ═══ ▁▂▃▄▅▆▇█ ⠿⣿ end
math:  ∀x∈ℝ: x²≥0 · ∑ ∫ √ ∞ ≠ ≤ end
wrap:  あいうえおかきくけこさしすせそたちつてとなにぬねのはひふへほまみむめもやゆよらりるれろわをん end
odd:   x日本語のテキストが右端でちょうど折り返されるかどうかを確かめるための長い行です end
"""

COLORS = r"""
for i in 0 1 2 3 4 5 6 7; do printf '\033[3%dm fg%d \033[0m' $i $i; done; echo
for i in 0 1 2 3 4 5 6 7; do printf '\033[9%dm br%d \033[0m' $i $i; done; echo
for i in 0 1 2 3 4 5 6 7; do printf '\033[4%dm bg%d \033[0m' $i $i; done; echo
i=16; while [ $i -lt 232 ]; do printf '\033[48;5;%dm \033[0m' $i; i=$((i+3)); done; echo
i=232; while [ $i -lt 256 ]; do printf '\033[38;5;%dm#\033[0m' $i; i=$((i+1)); done; echo
i=0; while [ $i -lt 64 ]; do printf '\033[38;2;%d;%d;200m█' $((i*4)) $((255-i*4)); i=$((i+1)); done; printf '\033[0m\n'
printf '\033[1mbold\033[0m \033[2mdim\033[0m \033[3mitalic\033[0m \033[4munder\033[0m \033[4:3mcurly\033[0m \033[9mstrike\033[0m \033[7minverse\033[0m [\033[8mhidden\033[0m] \033[1;3;4;31mall\033[0m\n'
printf '\033[38:2::255:128:0mcolon-rgb\033[0m \033[58;5;196m\033[4mul-color\033[0m \033[53mover\033[0m \033[21mdouble\033[0m\n'
printf 'tab\there\tand\there\n'
printf 'erase-me-please\r\033[Kkept\n'
printf 'ABCDEFGHIJ\033[5D\033[1@\033[2P\033[3X!\n'
printf '\033[2;1H\033[1;31mOVERWRITE\033[0m\033[20;1H'
"""


def fake_claude():
    return [sys.executable, "-I", os.path.join(HERE, "fake_claude.py")]


# ---- sessions --------------------------------------------------------------------------------
# Each takes (work, home) and returns the recording bytes.

def s_vim(work, home):
    with open(os.path.join(work, "main.rs"), "w") as f:
        f.write('// donut\nfn main() {\n    let greeting = "hello";\n    println!("{greeting}, world");\n}\n')
    r = Rec(["/usr/bin/vim", "-u", "NONE", "-N", "-i", "NONE", "-c", "syntax on", "-c", "set number ruler laststatus=2",
             "main.rs"], base_env(home), work, 80, 24).pump(quiet=0.8)
    r.mark("opened")
    r.send(b"3G").type("A // edited")
    r.send(ESC).mark("edited")
    r.send(b":split\r").send(b":set cursorline\r").mark("split")
    r.send(b":qa!\r", quiet=0.6)
    r.mark("quit")
    return r.finish()


def s_vim_resize(work, home):
    with open(os.path.join(work, "notes.txt"), "w") as f:
        for i in range(1, 61):
            f.write(f"line {i:02d}: the quick brown fox jumps over the lazy dog {'#' * (i % 17)}\n")
    r = Rec(["/usr/bin/vim", "-u", "NONE", "-N", "-i", "NONE", "-c", "set number wrap laststatus=2", "notes.txt"],
            base_env(home), work, 80, 24).pump(quiet=0.8)
    r.mark("opened")
    r.resize(50, 30).pump().mark("narrow")
    r.resize(100, 12).pump().mark("wide")
    r.send(b"G").mark("bottom")
    r.send(b":q!\r").mark("quit")
    return r.finish()


def s_top(work, home):
    sleeper = subprocess.Popen(["/bin/sleep", "60"])
    try:
        r = Rec(["/usr/bin/top", "-pid", str(sleeper.pid), "-s", "1", "-o", "pid", "-stats", "pid,command,cpu,time,threads,state"],
                base_env(home), work, 80, 24).pump(limit=5, until=b"sleep")
        r.mark("first")
        r.pump(quiet=5, limit=2.2).mark("refreshed")
        r.send(b"q").mark("quit")
        return r.finish()
    finally:
        sleeper.kill()
        sleeper.wait()


def s_tmux(work, home):
    tmp = os.path.join(home, "tmux")
    os.makedirs(tmp)
    conf = os.path.join(home, "tmux.conf")
    with open(conf, "w") as f:
        f.write('set -g status-right "donut"\nset -g status-left "[golden] "\nset -g default-shell /bin/sh\nset -g default-command "/bin/sh -i"\n'
                'set -g escape-time 0\nset -g pane-border-status off\nset -g automatic-rename off\n')
    sock = f"donut-golden-{os.getpid()}"
    env = base_env(home, {"TMUX_TMPDIR": tmp})
    r = Rec(["/opt/homebrew/bin/tmux", "-L", sock, "-f", conf, "new-session", "-s", "g", "-n", "main"],
            env, work, 80, 24).pump(quiet=1.0)
    try:
        r.send(b"printf 'left pane\\n'; ls -1\r").mark("one-pane")
        r.send(b"\x02%", quiet=0.8).send(b"printf '\\033[32mright pane\\033[0m\\n'; seq 1 30\r").mark("split")
        r.send(b"\x02\"", quiet=0.8).send(b"printf 'bottom \\xe6\\x97\\xa5\\xe6\\x9c\\xac\\n'\r").mark("three-panes")
        r.resize(100, 30).pump(quiet=0.8).mark("resized")
        r.send(b"\x02z", quiet=0.6).mark("zoomed")
        r.send(b"\x02d", quiet=0.8).mark("detached")
    finally:
        subprocess.run(["/opt/homebrew/bin/tmux", "-L", sock, "kill-server"], env=env,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    return r.finish()


def s_git_log(work, home):
    repo = os.path.join(work, "repo")
    make_repo(repo)
    env = base_env(home, {"GIT_PAGER": "cat", "PAGER": "cat"})
    r = Rec(["/bin/sh", "-i"], env, repo, 80, 24).pump()
    prompt = b"\r\n$ "  # the prompt after the output (the command echo is not preceded by one)
    r.send(b"git log --graph --oneline --decorate --all --color=always\r", until=prompt).mark("oneline")
    r.send(b"clear; git log --graph --color=always --format='%C(yellow)%h%C(reset) %C(bold blue)%an%C(reset) %ad%n  %s' --date=short -6\r",
           until=prompt).mark("full")
    r.send(b"exit\r")
    return r.finish()


def s_less(work, home):
    repo = os.path.join(work, "repo")
    make_repo(repo)
    env = base_env(home, {"GIT_PAGER": "less -R", "LESS": "-R"})
    r = Rec(["/bin/sh", "-i"], env, repo, 80, 24).pump()
    r.send(b"echo before-pager\r")
    r.send(b"git log -p --color=always --stat\r", quiet=0.8).mark("pager")
    r.send(b"/wide\r").mark("search")
    r.send(b"G").mark("bottom")
    r.send(b"q").mark("back-to-shell")
    r.send(b"exit\r")
    return r.finish()


def s_unicode(work, home):
    with open(os.path.join(work, "unicode.txt"), "w") as f:
        f.write(UNICODE)
    r = shell(work, home)
    r.send(b"cat unicode.txt\r").mark("stress")
    r.resize(41, 24).pump().mark("narrow")
    r.send(b"exit\r")
    return r.finish()


def s_colors(work, home):
    with open(os.path.join(work, "colors.sh"), "w") as f:
        f.write(COLORS)
    r = shell(work, home)
    r.send(b"clear; sh colors.sh\r").mark("palette")
    r.send(b"exit\r")
    return r.finish()


def s_altscreen(work, home):
    r = shell(work, home)
    r.send(b"printf 'primary 1\\nprimary 2\\n'\r").mark("primary")
    r.send(b"printf '\\033[?1049h\\033[H\\033[2J\\033[7m ALT 1049 \\033[0m\\nfull screen app\\n'\r").mark("alt-1049")
    r.send(b"printf '\\033[?1049l'\r").mark("back-1049")
    r.send(b"printf '\\033[?47h\\033[2J\\033[Halt 47'\r").mark("alt-47")
    r.send(b"printf '\\033[?47l'\r").mark("back-47")
    r.send(b"printf '\\033[?1047h\\033[Halt 1047\\033[?1047l'; tput smcup; tput clear; echo tput-alt; tput rmcup\r").mark("nested")
    r.send(b"exit\r")
    return r.finish()


def s_flood_resize(work, home):
    r = shell(work, home)
    os.write(r.fd, b"seq 1 60000; echo flood-done\r")
    sizes = [(60, 20), (120, 40), (33, 10), (80, 24), (200, 50), (20, 5), (80, 24)]
    # Read in small bites so the pty buffer fills and seq blocks: resizes land mid-flood.
    i = reads = 0
    while r.alive and i < len(sizes) * 6:
        if not select.select([r.fd], [], [], 2.0)[0]:
            break
        data = os.read(r.fd, 4096)
        if not data:
            break
        r.records.append(f"o {len(data)}\n".encode() + data)
        reads += 1
        if reads % 50 == 0:
            r.resize(*sizes[i % len(sizes)])
            i += 1
            if i % 5 == 0:  # 5 and 7 are coprime: the checkpoints see every size
                r.mark(f"mid-flood-{i // 5}")
    r.pump().mark("after-flood")
    r.send(b"exit\r")
    return r.finish()


def s_claude_permission(work, home):
    r = Rec(fake_claude(), base_env(home), work, 80, 24).pump(quiet=0.6)
    r.mark("welcome")
    r.type("remove the build dir and rebuild")
    r.send(ENTER, quiet=0.8, until=b"Do you want to proceed?").mark("permission")
    r.send(DOWN, quiet=0.3).mark("option-2")
    r.send(UP, quiet=0.3).send(ENTER, quiet=0.8, until=b"Finished").mark("answered")
    r.send(b"\x04", quiet=0.4)
    return r.finish()


def s_claude_question(work, home):
    r = Rec(fake_claude() + ["--question"], base_env(home), work, 70, 20).pump(quiet=0.6)
    r.type("which transport?")
    r.send(ENTER, quiet=0.8, until=b"Enter to select").mark("question")
    r.resize(100, 20).pump(quiet=0.6).mark("resized")
    r.send(b"2", quiet=0.8, until=b"Finished").mark("answered")
    r.send(b"\x04", quiet=0.4)
    return r.finish()


SESSIONS = {
    "vim": s_vim,
    "vim-resize": s_vim_resize,
    "top": s_top,
    "tmux": s_tmux,
    "git-log-graph": s_git_log,
    "less-git-log": s_less,
    "unicode-stress": s_unicode,
    "colors-sgr": s_colors,
    "alt-screen": s_altscreen,
    "flood-resize": s_flood_resize,
    "claude-permission": s_claude_permission,
    "claude-question": s_claude_question,
}


# ---- sanitising --------------------------------------------------------------------------------

def same_length(word, filler="donut"):
    return (filler * (len(word) // len(filler) + 1))[: len(word)].encode()


def sanitise(data, scratch):
    secrets = {os.environ.get("USER", ""), os.getlogin() if hasattr(os, "getlogin") else ""}
    host = socket.gethostname()
    secrets |= {host, host.split(".")[0]}
    secrets = {s for s in secrets if len(s) >= 3}
    for s in sorted(secrets, key=len, reverse=True):
        data = data.replace(s.encode(), same_length(s))
    for bad in [os.path.expanduser("~").encode(), b"/Users/", b"/var/folders", b"/private/var", scratch.encode()]:
        if bad and bad in data:
            raise SystemExit(f"refusing to write a recording that mentions {bad!r}")
    return data


def main():
    args = sys.argv[1:]
    out = DEFAULT_OUT
    if args[:1] == ["--out"]:
        out, args = args[1], args[2:]
    names = args or list(SESSIONS)
    unknown = [n for n in names if n not in SESSIONS]
    if unknown:
        raise SystemExit(f"unknown session(s) {unknown}; known: {', '.join(SESSIONS)}")
    os.makedirs(out, exist_ok=True)
    for name in names:
        scratch = tempfile.mkdtemp(prefix="dg-")
        try:
            home, work = os.path.join(scratch, "h"), os.path.join(scratch, "w")
            os.makedirs(home)
            os.makedirs(work)
            data = sanitise(SESSIONS[name](work, home), os.path.realpath(scratch))
            # The relative layout under the scratch dir is ours; only the random prefix matters.
            with open(os.path.join(out, f"{name}.rec"), "wb") as f:
                f.write(data)
            print(f"recorded {name}: {len(data)} bytes")
        finally:
            shutil.rmtree(scratch, ignore_errors=True)


if __name__ == "__main__":
    main()
