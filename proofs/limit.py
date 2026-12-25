#!/usr/bin/env python3
"""Runs a command and stops it when it and its children use too much memory.

usage: limit.py MEGABYTES COMMAND...
Exit 99 when it stopped the command, else the exit code of the command.

A checker can take all the memory of a laptop within minutes. On macOS this
reads `top`, because `ps` leaves out memory that is compressed or swapped.
"""
import os, re, signal, subprocess, sys, time

EVERY = 2  # seconds
UNIT = {"B": 1 / 1024 / 1024, "K": 1 / 1024, "M": 1, "G": 1024, "T": 1024 * 1024}


def processes():
    """pid -> (parent, megabytes)"""
    if sys.platform == "darwin":
        text = subprocess.run(["top", "-l", "1", "-stats", "pid,ppid,mem"], capture_output=True, text=True).stdout
        rows = re.findall(r"^(\d+)\*?\s+(\d+)\s+([\d.]+)([BKMGT])", text, re.M)
        return {int(p): (int(q), float(size) * UNIT[unit]) for p, q, size, unit in rows}
    text = subprocess.run(["ps", "-Ao", "pid=,ppid=,rss="], capture_output=True, text=True).stdout
    return {int(p): (int(q), int(size) / 1024) for p, q, size in map(str.split, text.splitlines())}


def in_group(pid, group):
    try:
        return os.getpgid(pid) == group
    except OSError:
        return False


def tree(all_processes, root):
    """The command, its children, and what they left behind in its group."""
    found = {p for p in all_processes if p == root or in_group(p, root)}
    while True:
        more = {p for p, (parent, _) in all_processes.items() if parent in found} - found
        if not more:
            return found
        found |= more


def stop(pids, root):
    for pid in pids:
        try:
            os.kill(pid, signal.SIGKILL)
        except OSError:
            pass
    try:
        os.killpg(root, signal.SIGKILL)
    except OSError:
        pass


def main():
    limit, command = int(sys.argv[1]), sys.argv[2:]
    child = subprocess.Popen(command, start_new_session=True)
    seen, most = {child.pid}, 0

    def interrupted(*_):
        stop(seen, child.pid)
        sys.exit(130)

    signal.signal(signal.SIGINT, interrupted)
    signal.signal(signal.SIGTERM, interrupted)
    pause = 0.5  # `top` does not list a program that has just started
    while child.poll() is None:
        try:
            child.wait(pause)
            break
        except subprocess.TimeoutExpired:
            pause = EVERY
        now = processes()
        seen = tree(now, child.pid)
        used = sum(now[p][1] for p in seen)
        most = max(most, used)
        if used > limit or (not seen and child.poll() is None):
            stop(seen, child.pid)
            child.wait()
            why = f"it used {used:.0f} MB, the limit is {limit} MB" if seen else "its memory could not be read"
            print(f"limit.py: stopped the command: {why}", file=sys.stderr)
            sys.exit(99)
    stop(tree(processes(), child.pid) - {child.pid}, child.pid)
    print(f"limit.py: at most {most:.0f} MB", file=sys.stderr)
    sys.exit(child.returncode if child.returncode >= 0 else 128 - child.returncode)


main()
