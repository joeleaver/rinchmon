A two-thread virtual machine, built by hand in the kernel's documented
formats (proc(5), Documentation/block/stat.rst, Documentation/accounting/psi.rst):
no GPU, no hwmon sensors, no swap or zram, one virtio disk with one partition,
and one wired interface besides loopback. `proc/vmstat` and `proc/pressure` are
copied from the probe's desktop fixture.
