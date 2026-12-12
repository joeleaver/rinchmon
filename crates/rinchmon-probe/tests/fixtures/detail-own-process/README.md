# detail-own-process

Captured on the dev desktop (Linux 7.0, x86_64, little-endian) on
2026-12-12: one Python process started for the capture, with a chosen
environment (`env -i`), so that it holds one of each thing the process
detail shows: a TCP listener and both ends of a TCP connection on
`127.0.0.1`, a UDP socket, a TCP6 listener and a connected UDP6 socket on
`::1`, a listening Unix socket bound to a path, one bound to an abstract
name, a connected pair, a netlink route socket, a pipe, an eventfd and a
deleted file, and three threads (one spinning).

`fd/` holds the links as the kernel wrote them. The tables under `net/` are
the namespace's, cut to their header and the process's own sockets: the
rest were the machine's other connections.
