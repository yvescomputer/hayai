//! What a normal program may do to be on time while others keep the processors busy.

/// The scheduler deals out turns of about 3 ms, and whoever asks for shorter ones gets the next one sooner. That fits
/// threads that sleep most of the time and then have a frame to finish. From Linux 6.12 on; before, nothing happens.
pub fn short_turns() {
    #[repr(C)]
    #[derive(Default)]
    struct Attr { size: u32, policy: u32, flags: u64, nice: i32, priority: u32, runtime: u64, deadline: u64, period: u64 }
    unsafe {
        let mut a = Attr { size: size_of::<Attr>() as u32, ..Default::default() };
        let got = libc::syscall(libc::SYS_sched_getattr, 0, &mut a, size_of::<Attr>(), 0) == 0;
        // Only for those that nobody gave a priority of its own.
        if got && a.policy == libc::SCHED_OTHER as u32 {
            a.runtime = 100_000;
            libc::syscall(libc::SYS_sched_setattr, 0, &a, 0);
        }
    }
}
