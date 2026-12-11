//! The heap's settings: what is freed goes back to the machine.

/// The size from which an allocation is given memory of its own, and how much free memory
/// the heap keeps at its end, in bytes.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const LARGE: i32 = 1 << 20;

/// Has large allocations go back to the machine when freed, from now on. glibc raises the
/// size it does that from to 32 MiB as a program frees large ones, and keeps the rest: after
/// a race's load, 300 MiB that nothing used, and as much again as zones came. Elsewhere
/// the heap is left as it is.
pub fn give_back() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // malloc.h's.
        const M_TRIM_THRESHOLD: i32 = -1;
        const M_MMAP_THRESHOLD: i32 = -3;
        unsafe extern "C" {
            fn mallopt(param: i32, value: i32) -> i32;
        }
        // SAFETY: glibc's own function, as malloc.h declares it; it takes any values and
        // locks the heap itself.
        unsafe {
            mallopt(M_TRIM_THRESHOLD, LARGE);
            mallopt(M_MMAP_THRESHOLD, LARGE);
        }
    }
}
