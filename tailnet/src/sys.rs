//! Small SCE calls: auto-suspend inhibit, free-memory readout, and newlib heap counters.

pub struct FreeMemory {
    pub user_kb: i32,
    pub cdram_kb: i32,
    pub phycont_kb: i32,
}

#[cfg(target_os = "vita")]
mod ffi {
    #[repr(C)]
    pub struct SceKernelFreeMemorySizeInfo {
        pub size: i32,
        pub size_user: i32,
        pub size_cdram: i32,
        pub size_phycont: i32,
    }
    /// newlib's `struct mallinfo` (all `size_t`).
    #[repr(C)]
    pub struct MallInfo {
        pub arena: usize,
        pub ordblks: usize,
        pub smblks: usize,
        pub hblks: usize,
        pub hblkhd: usize,
        pub usmblks: usize,
        pub fsmblks: usize,
        pub uordblks: usize,
        pub fordblks: usize,
        pub keepcost: usize,
    }
    extern "C" {
        pub fn mallinfo() -> MallInfo;
        pub fn sceKernelPowerTick(tick_type: i32) -> i32;
        pub fn sceKernelGetFreeMemorySize(info: *mut SceKernelFreeMemorySizeInfo) -> i32;
        pub fn sceKernelExitProcess(status: i32) -> i32;
    }
    pub const SCE_KERNEL_POWER_TICK_DISABLE_AUTO_SUSPEND: i32 = 1;
}

/// End the process directly through the kernel, skipping newlib's exit
/// destructors so worker threads cannot fault on a freed heap.
#[cfg(target_os = "vita")]
pub fn exit_process(code: i32) -> ! {
    // SAFETY: plain syscall with an integer exit status.
    unsafe {
        ffi::sceKernelExitProcess(code);
    }
    loop {
        std::hint::spin_loop();
    }
}

#[cfg(not(target_os = "vita"))]
pub fn exit_process(code: i32) -> ! {
    std::process::exit(code);
}

/// Reset the auto-suspend timer. Call at least every few seconds.
#[cfg(target_os = "vita")]
pub fn power_tick() {
    // SAFETY: plain syscall with an integer argument.
    unsafe {
        ffi::sceKernelPowerTick(ffi::SCE_KERNEL_POWER_TICK_DISABLE_AUTO_SUSPEND);
    }
}

#[cfg(not(target_os = "vita"))]
pub fn power_tick() {}

/// Free memory in this process's budget, in KiB (-1 if the call fails).
#[cfg(target_os = "vita")]
pub fn free_memory() -> FreeMemory {
    let mut mi = ffi::SceKernelFreeMemorySizeInfo {
        size: std::mem::size_of::<ffi::SceKernelFreeMemorySizeInfo>() as i32,
        size_user: 0,
        size_cdram: 0,
        size_phycont: 0,
    };
    // SAFETY: `mi` is a valid, correctly sized out-parameter.
    let rc = unsafe { ffi::sceKernelGetFreeMemorySize(&mut mi) };
    if rc < 0 {
        return FreeMemory { user_kb: -1, cdram_kb: -1, phycont_kb: -1 };
    }
    FreeMemory { user_kb: mi.size_user / 1024, cdram_kb: mi.size_cdram / 1024, phycont_kb: mi.size_phycont / 1024 }
}

#[cfg(not(target_os = "vita"))]
pub fn free_memory() -> FreeMemory {
    FreeMemory { user_kb: -1, cdram_kb: -1, phycont_kb: -1 }
}

/// Whether the app with this title id runs, also while it is suspended.
/// True when the system can't say, so a user is never dropped by mistake.
#[cfg(all(target_os = "vita", feature = "daemon"))]
pub fn is_app_running(title_id: &str) -> bool {
    use std::ffi::{c_char, CString};
    extern "C" {
        fn sceAppMgrGetIdByName(pid: *mut i32, name: *const c_char) -> i32;
    }
    /// Answers that say nothing about the app: the system is busy, or this
    /// process may not ask.
    const NO_ANSWER: [u32; 2] = [0x8080_2000, 0x8080_201F];
    let Ok(name) = CString::new(title_id) else { return false };
    let mut pid = -1;
    // SAFETY: a valid out-parameter and a C string that outlives the call.
    let rc = unsafe { sceAppMgrGetIdByName(&mut pid, name.as_ptr()) };
    if NO_ANSWER.contains(&(rc as u32)) {
        use std::sync::atomic::{AtomicI32, Ordering};
        static LAST: AtomicI32 = AtomicI32::new(0);
        if LAST.swap(rc, Ordering::Relaxed) != rc {
            vita_log::warn!(title_id, rc = format!("{:08X}", rc as u32), "sys.app_running.unknown");
        }
        return true;
    }
    rc >= 0 && pid > 0
}

#[cfg(all(not(target_os = "vita"), feature = "daemon"))]
pub fn is_app_running(_title_id: &str) -> bool {
    true
}

/// newlib heap use, in KiB. Rust's allocator is newlib's malloc on the Vita,
/// so this covers every Rust and C allocation (not thread stacks).
#[derive(Clone, Copy, Default)]
pub struct HeapUse {
    /// Taken from the heap block so far (newlib's sbrk high-water, minus trims).
    pub arena_kb: usize,
    /// Handed out to callers right now.
    pub used_kb: usize,
}

#[cfg(target_os = "vita")]
pub fn heap_use() -> HeapUse {
    // SAFETY: mallinfo takes the malloc lock and returns a plain struct.
    let mi = unsafe { ffi::mallinfo() };
    HeapUse { arena_kb: mi.arena / 1024, used_kb: mi.uordblks / 1024 }
}

#[cfg(not(target_os = "vita"))]
pub fn heap_use() -> HeapUse {
    HeapUse::default()
}

/// Highest heap use seen across samples.
#[derive(Default)]
pub struct HeapPeak {
    pub arena_kb: usize,
    pub used_kb: usize,
}

impl HeapPeak {
    pub fn sample(&mut self, h: HeapUse) {
        self.arena_kb = self.arena_kb.max(h.arena_kb);
        self.used_kb = self.used_kb.max(h.used_kb);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heap_peak_keeps_the_highest_values() {
        let mut p = HeapPeak::default();
        p.sample(HeapUse { arena_kb: 100, used_kb: 80 });
        p.sample(HeapUse { arena_kb: 90, used_kb: 95 });
        assert_eq!((p.arena_kb, p.used_kb), (100, 95));
    }
}

/// Start-up markers that survive the Vita dying a moment later.
///
/// On 2026-11-24 the Vita rebooted within 5 s of the service being started,
/// three times, and the service's own log had no line from those starts: the
/// log writer is a thread with a queue, so nothing says how far start-up got.
/// `note` appends one line to the launcher's log with open, write and close
/// on the calling thread, the way the launcher writes its own lines, which
/// did survive those reboots. It uses no heap, no locks and no newlib calls.
pub mod trace {
    #[cfg(all(target_os = "vita", feature = "daemon"))]
    pub fn note(line: &'static [u8]) {
        use std::ffi::{c_char, c_void};
        extern "C" {
            fn sceIoOpen(path: *const c_char, flags: i32, mode: i32) -> i32;
            fn sceIoWrite(fd: i32, data: *const c_void, size: u32) -> i32;
            fn sceIoClose(fd: i32) -> i32;
        }
        const O_WRONLY_CREAT_APPEND: i32 = 0x0002 | 0x0200 | 0x0100;
        // SAFETY: plain syscalls; the path and the line are static.
        unsafe {
            let fd = sceIoOpen(c"ux0:data/tailnet-listener/launcher.log".as_ptr(), O_WRONLY_CREAT_APPEND, 0o666);
            if fd >= 0 {
                sceIoWrite(fd, line.as_ptr().cast(), line.len() as u32);
                sceIoClose(fd);
            }
        }
    }

    #[cfg(not(all(target_os = "vita", feature = "daemon")))]
    pub fn note(_line: &'static [u8]) {}

    /// Removes the launcher's count of opens that were not followed by a
    /// running service (`open-attempts`), and says so the first time.
    #[cfg(all(target_os = "vita", feature = "daemon"))]
    pub fn confirm_open() {
        use std::ffi::c_char;
        extern "C" {
            fn sceIoRemove(path: *const c_char) -> i32;
        }
        // SAFETY: plain syscall on a static path.
        if unsafe { sceIoRemove(c"ux0:data/tailnet-listener/open-attempts".as_ptr()) } >= 0 {
            note(b"service: has stayed up; open confirmed\n");
        }
    }

    #[cfg(not(all(target_os = "vita", feature = "daemon")))]
    pub fn confirm_open() {}
}

/// Watches the main loop from a thread that shares nothing with it.
///
/// On 2026-11-24 every thread made with `std::thread` went silent in the
/// same second (the main loop, the accept thread and a connection thread)
/// while the threads the runtime makes with `sceKernelCreateThread` (the log
/// writer, the packet pump) carried on, so the service answered pings and
/// accepted nothing. The cause is not known. This thread is made the second
/// way, at the log writer's priority, and uses no heap, no locks and no
/// newlib calls: when the main loop has not ticked for `limit_secs` it adds
/// a line to the launcher's log and ends the process, and the SceShell
/// watchdog starts a fresh service.
#[cfg(all(target_os = "vita", feature = "daemon"))]
pub mod stall {
    use std::ffi::{c_char, c_void};
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

    extern "C" {
        fn sceKernelCreateThread(
            name: *const c_char,
            entry: extern "C" fn(u32, *mut c_void) -> i32,
            priority: i32,
            stack_size: u32,
            attr: u32,
            cpu_affinity: i32,
            option: *const c_void,
        ) -> i32;
        fn sceKernelStartThread(thid: i32, arglen: u32, argp: *mut c_void) -> i32;
        fn sceKernelDelayThread(usec: u32) -> i32;
        fn sceKernelGetSystemTimeWide() -> u64;
        fn sceKernelExitProcess(status: i32) -> i32;
        fn sceIoOpen(path: *const c_char, flags: i32, mode: i32) -> i32;
        fn sceIoWrite(fd: i32, data: *const c_void, size: u32) -> i32;
        fn sceIoClose(fd: i32) -> i32;
    }

    /// The log writer's priority (vita-log); a lower number runs first.
    const PRIORITY: i32 = 0x40;
    const STACK: u32 = 16 * 1024;
    const O_WRONLY_CREAT_APPEND: i32 = 0x0002 | 0x0200 | 0x0100;
    const NOTE_PATH: &std::ffi::CStr = c"ux0:data/tailnet-listener/launcher.log";
    const NOTE: &[u8] = b"service: main loop silent; exiting so the watchdog starts a fresh service\n";

    /// System time of the main loop's last pass, in microseconds (0: none yet).
    static BEAT_US: AtomicU64 = AtomicU64::new(0);
    static LIMIT_SECS: AtomicU32 = AtomicU32::new(0);

    /// Call on every pass of the main loop.
    pub fn tick() {
        // SAFETY: plain syscall without arguments.
        BEAT_US.store(unsafe { sceKernelGetSystemTimeWide() }, Ordering::Release);
    }

    extern "C" fn entry(_args: u32, _argp: *mut c_void) -> i32 {
        loop {
            // SAFETY: plain syscalls; the path and the note are static.
            unsafe {
                sceKernelDelayThread(1_000_000);
                let last = BEAT_US.load(Ordering::Acquire);
                let limit = u64::from(LIMIT_SECS.load(Ordering::Acquire)) * 1_000_000;
                // The system time stands still while the Vita sleeps, so a
                // suspend does not look like a stall.
                if last != 0 && sceKernelGetSystemTimeWide().saturating_sub(last) >= limit {
                    let fd = sceIoOpen(NOTE_PATH.as_ptr(), O_WRONLY_CREAT_APPEND, 0o666);
                    if fd >= 0 {
                        sceIoWrite(fd, NOTE.as_ptr().cast(), NOTE.len() as u32);
                        sceIoClose(fd);
                    }
                    sceKernelExitProcess(1);
                }
            }
        }
    }

    /// Start the monitor. False if the thread could not be made.
    pub fn start(limit_secs: u32) -> bool {
        LIMIT_SECS.store(limit_secs, Ordering::Release);
        tick();
        // SAFETY: the name is a static C string and `entry` never returns.
        unsafe {
            let thid = sceKernelCreateThread(c"stall-monitor".as_ptr(), entry, PRIORITY, STACK, 0, 0, std::ptr::null());
            thid >= 0 && sceKernelStartThread(thid, 0, std::ptr::null_mut()) >= 0
        }
    }
}
