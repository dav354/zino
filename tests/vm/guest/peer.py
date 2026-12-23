"""Say hello on the helper socket and print the answer, or why it could not connect."""

import os
import socket
import sys

with socket.socket(socket.AF_UNIX, socket.SOCK_STREAM) as peer:
    peer.settimeout(5)
    try:
        peer.connect(sys.argv[1])
    except OSError as error:
        print(f"connect failed: {error.strerror}")
        sys.exit(1)
    if os.getuid() != 0:
        peer.sendall(b'{"version":1,"op":"hello"}\n')
    print(peer.recv(4096).decode().strip())
