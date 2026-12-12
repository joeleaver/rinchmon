# doc-detail

Not captured: built by hand from kernel documentation, for the detail of
one process in cases the capture machine can't show (`detail-own-process`
is the captured one). Layouts are those of `proc(5)`; numbers are the
kernel's own (`include/net/tcp_states.h`, `include/uapi/linux/netlink.h`,
`include/linux/net.h`).

- `proc/5000`: a service on cgroup v1 with systemd's hierarchy, on a
  kernel before 5.9 (its `smaps_rollup` has no `Pss_Anon`). Its sockets: a
  TCP listener, a TCP connection in close-wait, a TCP6 connection between
  `2001:db8::1` and `2001:db8::10` (documentation addresses), a raw ICMP
  socket, a listening Unix seqpacket socket and a connected unnamed one, a
  netlink `kobject_uevent` socket, and a socket in no table (`9999`); the
  Unix stream and the close-wait connection are open on a second
  descriptor too (`15`, `16`), as stdout and stderr on one socket are. Its
  namespace has no `raw6` table, as a kernel without IPv6. Its mappings
  include a deleted `memfd`, a named anonymous mapping, a path with a space
  and the `[vdso]`.
- `proc/4242`: a kernel thread: empty `smaps`, `environ` and `fd/`, as
  root reads them; no `smaps_rollup`, which a real kernel refuses for a
  kernel thread (ESRCH); one thread, itself, and the default limits a
  kernel thread has.
- `proc/6000`: a zombie, which has ended though its pid is still listed.
