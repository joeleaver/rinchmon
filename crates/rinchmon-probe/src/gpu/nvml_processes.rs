//! The processes NVML lists on a GPU, and the GPU memory it says each uses:
//! `nvmlDeviceGetComputeRunningProcesses_v3` (CUDA and other compute
//! contexts) and `nvmlDeviceGetGraphicsRunningProcesses_v3` (OpenGL,
//! Vulkan). `nvml-wrapper` returns these only in a new `Vec` on every
//! call, so they are read here through its raw bindings into a buffer kept
//! between samples, which grows only when more processes run than before.
//!
//! A process in both lists, or listed twice in one, is counted once for
//! each GPU instance and compute instance it runs on (MIG); its memory is
//! the sum over those. NVML gives `NVML_VALUE_NOT_AVAILABLE` for a figure
//! it does not know, which is unavailable here, never 0; a sum with one
//! unknown is unknown.

use std::os::raw::c_uint;

use nvml_wrapper::error::NvmlError;
use nvml_wrapper_sys::bindings::{
    nvmlDevice_t, nvmlProcessInfo_t, nvmlReturn_enum_NVML_ERROR_INSUFFICIENT_SIZE,
    nvmlReturn_enum_NVML_SUCCESS, nvmlReturn_t,
};

use super::nvml::{Failure, failure};

/// What NVML gives for a figure it does not know (`NVML_VALUE_NOT_AVAILABLE`,
/// `-1` as an `unsigned long long`).
const NOT_AVAILABLE: u64 = u64::MAX;

/// What NVML gives for an instance id that does not apply: the GPU is not
/// split into instances (MIG).
const NO_INSTANCE: u32 = u32::MAX;

/// How many times a list is asked for again when more processes started
/// than the buffer had room for since the last ask.
const ATTEMPTS: usize = 3;

/// Room asked for beyond the processes NVML said there are, for those that
/// start before the next ask.
const HEADROOM: usize = 4;

/// One process NVML lists on a GPU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LibraryProcess {
    /// Its pid, in the initial pid namespace.
    pub(crate) pid: u32,
    /// The GPU instance and compute instance it runs on, when the GPU is
    /// split into instances (MIG).
    pub(crate) instance: (Option<u32>, Option<u32>),
    /// The GPU memory it uses, in bytes; `None` when NVML does not know.
    pub(crate) used: Option<u64>,
}

impl LibraryProcess {
    /// The entry NVML wrote.
    fn of(info: &nvmlProcessInfo_t) -> Self {
        let instance = |id: c_uint| Some(id).filter(|id| *id != NO_INSTANCE);
        Self {
            pid: info.pid,
            instance: (instance(info.gpuInstanceId), instance(info.computeInstanceId)),
            used: Some(info.usedGpuMemory).filter(|used| *used != NOT_AVAILABLE),
        }
    }
}

/// One of NVML's process list functions.
pub(crate) type ListFn =
    unsafe extern "C" fn(nvmlDevice_t, *mut c_uint, *mut nvmlProcessInfo_t) -> nvmlReturn_t;

/// Appends to `into` the processes `list` gives for `device`, read through
/// `scratch`, which keeps its room for the next call.
pub(crate) fn append(
    list: ListFn,
    device: nvmlDevice_t,
    scratch: &mut Vec<nvmlProcessInfo_t>,
    into: &mut Vec<LibraryProcess>,
) -> Result<(), Failure> {
    for _ in 0..ATTEMPTS {
        scratch.clear();
        let mut count = c_uint::try_from(scratch.capacity()).unwrap_or(c_uint::MAX);
        let infos = if scratch.capacity() == 0 {
            std::ptr::null_mut()
        } else {
            scratch.as_mut_ptr()
        };
        // SAFETY: `list` is one of the two process list functions the
        // library exports, with the signature of `nvml.h`: it writes at
        // most `count` entries to `infos` (`count` is the buffer's
        // capacity, so they fit; a null pointer with a count of 0 asks
        // only for the count), and then sets `count` to how many it wrote,
        // or to how many there are when it returns
        // `NVML_ERROR_INSUFFICIENT_SIZE`. `device` is a handle the
        // library gave and that stays valid while it is open, which it is
        // for the whole call.
        #[expect(unsafe_code, reason = "a call into the library, as nvml.h gives it")]
        let code = unsafe { list(device, &raw mut count, infos) };
        #[expect(
            non_upper_case_globals,
            reason = "the binding's constants keep NVML's names"
        )]
        match code {
            nvmlReturn_enum_NVML_SUCCESS => {
                let written = usize::try_from(count)
                    .unwrap_or(usize::MAX)
                    .min(scratch.capacity());
                // SAFETY: the library wrote `written` entries, no more than
                // the capacity, from the buffer's start, and an
                // `nvmlProcessInfo_t` is plain integers, valid for any bits.
                #[expect(unsafe_code, reason = "the entries the library wrote")]
                unsafe {
                    scratch.set_len(written);
                }
                into.extend(scratch.iter().map(LibraryProcess::of));
                return Ok(());
            }
            nvmlReturn_enum_NVML_ERROR_INSUFFICIENT_SIZE => {
                let needed = usize::try_from(count).unwrap_or(0);
                scratch.reserve(needed + HEADROOM);
            }
            other => return Err(failure(&NvmlError::from(other))),
        }
    }
    // Processes kept starting faster than they could be listed.
    Err(Failure::Failed(crate::error::Unavailable::Unreadable(
        std::io::ErrorKind::Interrupted,
    )))
}

/// Makes `list` one entry per process, its memory the sum over the
/// instances it runs on: a process listed twice for one instance (in both
/// lists) is counted once, with the larger figure. Sorted by pid. Allocates
/// nothing.
pub(crate) fn by_process(list: &mut Vec<LibraryProcess>) {
    list.sort_unstable_by_key(|process| (process.pid, process.instance));
    list.dedup_by(|later, kept| {
        let same = (later.pid, later.instance) == (kept.pid, kept.instance);
        if same {
            kept.used = match (kept.used, later.used) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (a, b) => a.or(b),
            };
        }
        same
    });
    list.dedup_by(|later, kept| {
        let same = later.pid == kept.pid;
        if same {
            kept.used = kept
                .used
                .zip(later.used)
                .map(|(a, b)| a.saturating_add(b));
            kept.instance = (None, None);
        }
        same
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(pid: u32, instance: Option<u32>, used: Option<u64>) -> LibraryProcess {
        LibraryProcess {
            pid,
            instance: (instance, instance),
            used,
        }
    }

    #[test]
    fn an_entry_is_read_as_nvml_writes_it() {
        let info = nvmlProcessInfo_t {
            pid: 4242,
            usedGpuMemory: 1_073_741_824,
            gpuInstanceId: NO_INSTANCE,
            computeInstanceId: NO_INSTANCE,
        };
        assert_eq!(
            LibraryProcess::of(&info),
            process(4242, None, Some(1_073_741_824))
        );
        let unknown = nvmlProcessInfo_t {
            usedGpuMemory: NOT_AVAILABLE,
            gpuInstanceId: 2,
            computeInstanceId: 2,
            ..info
        };
        assert_eq!(
            LibraryProcess::of(&unknown),
            process(4242, Some(2), None),
            "not 0 bytes"
        );
    }

    /// A stand-in for a process list function with three processes: it
    /// asks for room as the library does when given too little.
    #[expect(unsafe_code, reason = "a stand-in for the library's C function")]
    unsafe extern "C" fn three(
        _device: nvmlDevice_t,
        count: *mut c_uint,
        infos: *mut nvmlProcessInfo_t,
    ) -> nvmlReturn_t {
        const THERE: c_uint = 3;
        // SAFETY: `append` passes a pointer to its own count.
        let room = unsafe { *count };
        if room < THERE {
            // SAFETY: as above.
            unsafe { *count = THERE };
            return nvmlReturn_enum_NVML_ERROR_INSUFFICIENT_SIZE;
        }
        for (at, pid) in (0..THERE).zip([10, 20, 30]) {
            let info = nvmlProcessInfo_t {
                pid,
                usedGpuMemory: u64::from(pid) << 20,
                gpuInstanceId: NO_INSTANCE,
                computeInstanceId: NO_INSTANCE,
            };
            let slot = infos.wrapping_add(usize::try_from(at).unwrap_or(usize::MAX));
            // SAFETY: `infos` has room for `room` entries, at least three,
            // so `slot` is one of them.
            unsafe { slot.write(info) };
        }
        // SAFETY: as above.
        unsafe { *count = THERE };
        nvmlReturn_enum_NVML_SUCCESS
    }

    #[test]
    fn a_list_grows_its_buffer_once_and_then_reuses_it() {
        let mut scratch = Vec::new();
        let mut into = Vec::new();
        append(three, std::ptr::null_mut(), &mut scratch, &mut into).unwrap();
        let pids: Vec<u32> = into.iter().map(|p| p.pid).collect();
        assert_eq!(pids, [10, 20, 30]);
        assert_eq!(into[1].used, Some(20 << 20));
        let room = scratch.capacity();
        into.clear();
        append(three, std::ptr::null_mut(), &mut scratch, &mut into).unwrap();
        assert_eq!(into.len(), 3);
        assert_eq!(scratch.capacity(), room, "no new buffer");
    }

    #[test]
    fn a_process_in_both_lists_is_counted_once() {
        // A game: its graphics context and a CUDA context, listed in both.
        let mut list = vec![
            process(900, None, Some(300)),
            process(12, None, Some(5)),
            process(900, None, Some(300)),
        ];
        by_process(&mut list);
        assert_eq!(
            list,
            [process(12, None, Some(5)), process(900, None, Some(300))]
        );
    }

    #[test]
    fn a_process_on_several_instances_is_summed() {
        let mut list = vec![
            process(7, Some(1), Some(100)),
            process(7, Some(2), Some(50)),
            process(8, Some(1), Some(10)),
            process(8, Some(2), None),
        ];
        by_process(&mut list);
        assert_eq!(
            list,
            [
                LibraryProcess {
                    pid: 7,
                    instance: (None, None),
                    used: Some(150)
                },
                LibraryProcess {
                    pid: 8,
                    instance: (None, None),
                    used: None
                },
            ],
            "a sum with an unknown part is unknown"
        );
    }
}
