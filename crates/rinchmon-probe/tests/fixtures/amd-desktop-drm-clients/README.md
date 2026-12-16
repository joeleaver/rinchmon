# amd-desktop-drm-clients

Captured on 2026-12-15 from the machine `desktop-32-threads` was captured
on (Linux 7.0, two GPUs on `amdgpu`): the DRM files of three processes of
the user who ran the capture, as `proc/<pid>/fd/<fd>` (the link) and
`proc/<pid>/fdinfo/<fd>` (copied verbatim). Only the DRM descriptors were
kept, and one `/dev/null` to show a descriptor that is not one.

The cards: `card1` with render node `renderD128`, a discrete GPU; and
`card0` with `renderD129`, the processor's integrated GPU.

- 1112010 (`Discord`): two clients on `renderD128`, 737 (fds 22, 23 and 24,
  one file `dup`ed) and 738 (fds 39, 40, 41).
- 3113 (`Xwayland`): client 45 on `renderD128` (fds 4 to 7) and client 46
  on `card1` (fd 10): two files of one GPU.
- 4308 (`chrome`): client 171 on `renderD129` (the integrated GPU) and
  client 173 on `renderD128` (fds 53 to 55): one process on both GPUs.

amdgpu writes every key of `Documentation/gpu/drm-usage-stats.rst`'s
memory section for each of its placements (`cpu`, `gtt`, `vram`, `gds`,
`gws`, `oa`, `doorbell`, `mmioremap`), the deprecated `drm-memory-` for
`vram`, `gtt` and `cpu` beside them, and keys of its own (`amd-`).
