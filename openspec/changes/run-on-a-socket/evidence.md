# Evidence

"Guest" is `e2e-socket` on Debian 13, Ubuntu 26.04 and Debian with the kernel and ZFS packages of Proxmox VE 9: `alice` logs in through `sshd`, starts `serve` and runs the printed command unchanged on the same machine, whose name stands in the configuration of `ssh`. "Socket" is `crates/web/tests/socket.rs`, "suite" is `crates/zino/tests/suite/web.rs`.

| Scenario                 | Proof                                                                                                                                                                                                                  |
| ------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Another account          | Guest: `bob` cannot connect. With directory and socket opened to everybody he connects, gets no answer and is named in the log, while `alice` and root are answered. While `serve` is stopped, he cannot take the path |
| Left over                | Guest, after SIGKILL and with the same tunnel; socket                                                                                                                                                                  |
| Already running          | Guest, with the process ID, and the first goes on answering. A process with a full queue and two starts at once: socket only                                                                                           |
| No runtime directory     | Guest, before the first login of `alice`                                                                                                                                                                               |
| Sign in through a tunnel | Guest: sign-in, a scrub that appears and ends without a new page, and a snapshot                                                                                                                                       |
| Any local port           | Guest: the browser uses another port than the tunnel. Suite: three ports with a cookie each, other names and origins refused                                                                                           |
| Explicit port            | Guest, with the line about the risk. Suite: on a port, any other one is refused as before                                                                                                                              |
| Invalid options          | Unit tests in `crates/zino/src/options.rs`, unchanged                                                                                                                                                                  |

Also refused, and left as they are: a link, a file or a socket of root in place of the socket, and a runtime directory of another account (guest and socket), a directory that others can write to and one that is a link (socket only).

Every guest scenario with a `serve` by hand now reaches it over its socket. `e2e-service` and `e2e-sign-in` show that the installed service keeps its port.

Not tested: an SSH client on another machine or another system, and a tunnel whose browser stops reading. The kernel ends such a connection on a port after 30 seconds, but not on a socket.
