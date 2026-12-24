"""Runs the real binary in a real terminal (pty, or ConPTY through pywinpty) and checks that it
draws, survives a resize and mode switches, and hands the terminal back.

Usage: python scripts/smoke.py path/to/cyberpsych
"""
import os
import subprocess
import sys
import threading
import time

BINARY = os.path.abspath(sys.argv[1])
LINUX = sys.platform == "linux"
output = []


def pump(read):
    while True:
        try:
            chunk = read()
        except (EOFError, OSError):
            return
        if not chunk:
            return
        output.append(chunk)


if os.name == "nt":
    from winpty import PtyProcess

    def start(args):
        p = PtyProcess.spawn([BINARY, *args], dimensions=(24, 80))
        return (lambda: p.read(65536)), p.write, p.setwinsize, p.wait, None
else:
    import fcntl
    import pty
    import struct
    import termios

    def start(args):
        pid, fd = pty.fork()
        if pid == 0:
            os.environ["TERM"] = "xterm-256color"
            os.execv(BINARY, [BINARY, *args])

        def resize(rows, cols):
            fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

        resize(24, 80)
        return (
            (lambda: os.read(fd, 65536).decode("utf-8", "replace")),
            (lambda s: os.write(fd, s.encode())),
            resize,
            (lambda: os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1])),
            # Only Linux lets the controlling side read the line settings after the exit.
            (lambda: not termios.tcgetattr(fd)[3] & termios.ICANON) if LINUX else None,
        )


def session(name, args, steps, quit_key):
    output.clear()
    read, write, resize, wait, is_raw = start(args)
    reader = threading.Thread(target=pump, args=(read,), daemon=True)
    reader.start()
    time.sleep(2.5)
    for step in steps:
        resize(*step) if isinstance(step, tuple) else write(step)
        time.sleep(1.2)
    raw_while_running = is_raw is None or is_raw()
    write(quit_key)
    code = [None]
    waiter = threading.Thread(target=lambda: code.__setitem__(0, wait()), daemon=True)
    waiter.start()
    waiter.join(10)
    reader.join(2)
    text = "".join(output)
    checks = {
        "exits with 0": code[0] == 0,
        "raw mode only while running": raw_while_running and not (is_raw and is_raw()),
        "enters the alternate screen": "\x1b[?1049h" in text,
        "draws the footer": "CPU" in text,
        "leaves the alternate screen": text.rfind("\x1b[?1049l") > text.rfind("\x1b[?1049h"),
        "shows the cursor again": text.rfind("\x1b[?25h") > text.rfind("\x1b[?25l"),
        "does not panic": "panicked" not in text,
    }
    failed = [c for c, ok in checks.items() if not ok]
    print(f"{name}: {'ok' if not failed else 'FAILED ' + ', '.join(failed)} (exit {code[0]})")
    if failed:
        print(repr(text[-1500:]))
    return not failed


ok = session("demo", ["--demo"], [" ", "j", "\x1b", "/", "r", "\x1b", "?", "\x1b"], "q")
ok &= session("live", [], ["t", (16, 60), (10, 40), (48, 160), "d", "d", "p"], "\x03")

piped = subprocess.run([BINARY], stdin=subprocess.DEVNULL, capture_output=True, text=True)
refused = piped.returncode != 0 and "interactive" in piped.stderr and "\x1b" not in piped.stdout
print(f"non-interactive: {'ok' if refused else 'FAILED'} (exit {piped.returncode})")
sys.exit(0 if ok and refused else 1)
