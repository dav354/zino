"""Run a command on its own terminal, as an operator would.

SIGUSR1 types Ctrl-C. Killing this script closes the terminal.
"""

import contextlib
import os
import pty
import signal
import sys

pid, terminal = pty.fork()
if pid == 0:
    # A background process may inherit ignored signals; an operator's shell does not.
    for name in (signal.SIGINT, signal.SIGQUIT, signal.SIGHUP, signal.SIGTERM):
        signal.signal(name, signal.SIG_DFL)
    os.execvp(sys.argv[1], sys.argv[1:])
signal.signal(signal.SIGUSR1, lambda *_: os.write(terminal, b"\x03"))
# Reading fails once the command and its terminal are gone.
with contextlib.suppress(OSError):
    while data := os.read(terminal, 4096):
        os.write(1, data)
os.waitpid(pid, 0)
