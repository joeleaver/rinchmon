# Recording the kernel's run-delay over-count

Linux reports how long each thread has waited, runnable, for a CPU (its
run delay, the second field of `/proc/<pid>/task/<tid>/schedstat`). Kernels
with EEVDF's delayed dequeue (6.12 and later, 7.0 included) can over-count
it. A thread that is going to sleep can be migrated to another CPU while
its dequeue is delayed. It then keeps a "queued" stamp while it sleeps, and
when it wakes, its whole sleep is added as run delay. Wei Yang's patch,
"sched/stats: Fix `run_delay` over-count" (LKML, September 2026), fixes
this. It is not merged as of v7.0.

rinchmon's app tree bounds this in its Waiting column (see the rustdoc of
`rinchmon_probe::process::run_delay`). The recorder captures the cases
that bound catches on a real machine, so they can be studied and checked
against the fix.

## Running it

From a checkout of rinchmon, start it before the workload and leave it
running:

```bash
cargo run --release -p rinchmon-probe --example run_delay_recorder | tee run-delay.log
```

Then do whatever showed the problem, such as a `docker build` of a large
image, and stop the recorder with Ctrl-C when it is over.

- The first argument is the interval in milliseconds (default 1000, the
  app's own). The second is how many seconds to run (default 0, which
  means until stopped). For example, `-- 1000 600` records for ten minutes.
- It needs no root. A process another user owns is read as far as the
  kernel lets an ordinary user read it, which includes `schedstat` and
  `stat`.
- It reads every thread on every interval, which costs several percent of
  one CPU on a busy machine. That cost is why it is a separate tool and not
  part of the app.
- A kernel built without `CONFIG_SCHEDSTATS` has no `schedstat`, and the
  recorder finds nothing.

## Reading the log

The first line gives the kernel release, the uptime in seconds, and the
interval. Then, for each interval in which a process's threads reported more
run delay than they could have had (more than threads × interval), there is
one line for the process:

```text
1765712345.120 pid 48211 dockerd threads 3 reported 143166.412 s bound 1.400 s
  tid 48230 grew 143166.012 s state S -> R
  tid 48219 grew 0.300 s state R -> R
  tid 48211 grew 0.100 s state R -> S
```

- `reported` is what the threads' run delays grew by. `bound` is what the
  Waiting column counts instead: each thread capped at the interval.
- Each thread that waited follows, the largest first. It shows how much
  its run delay grew, and its state at the read before and at this one
  (`R` running or ready, `S` asleep, `D` in uninterruptible sleep, `new`
  for a thread that started since).
- A thread that was asleep (`S` or `D`) at the read before, and grew by
  more than the interval, is the over-count: it was not waiting for a CPU
  for that time. A growth close to the uptime, or to how long the thread
  has existed, is its whole sleep.

The log has process names and pids, and nothing else about the machine.
