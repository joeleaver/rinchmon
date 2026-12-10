A two-thread virtual machine, built by hand in the kernel's documented
formats (proc(5), Documentation/block/stat.rst,
Documentation/accounting/psi.rst, Documentation/scheduler/sched-stats.rst,
Documentation/ABI/testing/sysfs-devices-system-cpu): no GPU, no hwmon
sensors, no swap or zram, one virtio disk with one partition, and one wired
interface besides loopback. Its host name is `vm`; its root is an ext4
filesystem on the partition, whose usage is that of wherever the fixture
sits; `proc/schedstat` is version 15, with both CPUs. `proc/vmstat` and
`proc/pressure` are copied from the probe's desktop fixture.
