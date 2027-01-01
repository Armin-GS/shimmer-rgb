//! Diagnostics: allocation counting for tests, and this process's memory, CPU and handle use.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local!(static ALLOCS: Cell<usize> = const { Cell::new(0) });

/// System allocator that counts allocations per thread; install it with `#[global_allocator]`.
pub struct CountingAlloc;

fn count() {
    let _ = ALLOCS.try_with(|c| c.set(c.get() + 1)); // not counted during thread teardown
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count();
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        count();
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// Allocations and reallocations by the current thread (0 without `CountingAlloc`).
pub fn allocations() -> usize {
    ALLOCS.with(Cell::get)
}

/// Committed private memory of this process in bytes.
#[cfg(windows)]
pub fn private_bytes() -> Option<usize> {
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set: usize,
        working_set: usize,
        quota_peak_paged_pool: usize,
        quota_paged_pool: usize,
        quota_peak_non_paged_pool: usize,
        quota_non_paged_pool: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn K32GetProcessMemoryInfo(process: isize, counters: *mut Counters, cb: u32) -> i32;
    }
    let mut c = Counters {
        cb: size_of::<Counters>() as u32,
        ..Default::default()
    };
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (ok != 0).then_some(c.private_usage)
}

/// CPU time this process has used (kernel and user, all threads).
#[cfg(windows)]
pub fn cpu_time() -> Option<std::time::Duration> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessTimes(
            process: isize,
            created: *mut u64,
            exited: *mut u64,
            kernel: *mut u64,
            user: *mut u64,
        ) -> i32;
    }
    let (mut created, mut exited, mut kernel, mut user) = (0, 0, 0, 0);
    // SAFETY: the four out-pointers are valid FILETIME-sized u64s for the call
    let ok = unsafe {
        GetProcessTimes(
            GetCurrentProcess(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    (ok != 0).then(|| std::time::Duration::from_nanos((kernel + user) * 100)) // FILETIME counts 100 ns
}

/// Open handles of this process.
#[cfg(windows)]
pub fn handles() -> Option<u32> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> isize;
        fn GetProcessHandleCount(process: isize, count: *mut u32) -> i32;
    }
    let mut count = 0;
    // SAFETY: a valid u32 for the call to fill
    let ok = unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) };
    (ok != 0).then_some(count)
}

/// Least-squares slope of `(hours, megabytes)` samples, in MB per hour; `None` without two distinct
/// times.
pub fn slope_per_hour(samples: &[(f64, f64)]) -> Option<f64> {
    let n = samples.len() as f64;
    let (mt, mv) = samples
        .iter()
        .fold((0.0, 0.0), |a, (t, v)| (a.0 + t / n, a.1 + v / n));
    let (num, den) = samples.iter().fold((0.0, 0.0), |a, (t, v)| {
        (a.0 + (t - mt) * (v - mv), a.1 + (t - mt).powi(2))
    });
    (den > 0.0).then(|| num / den)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::hint::black_box;

    #[global_allocator]
    static A: CountingAlloc = CountingAlloc;

    #[test]
    fn counts_this_threads_allocations() {
        let before = allocations();
        black_box(Vec::<u8>::with_capacity(16));
        assert_eq!(allocations(), before + 1);
        let before = allocations();
        let mut sum = 0u64;
        for i in 0..1000u64 {
            sum = sum.wrapping_add(black_box(i));
        }
        black_box(sum);
        assert_eq!(allocations(), before);
    }

    #[cfg(windows)]
    #[test]
    fn private_bytes_follow_commits() {
        let before = private_bytes().unwrap();
        let block = black_box(vec![1u8; 64 << 20]);
        assert!(private_bytes().unwrap() >= before + (60 << 20));
        drop(block);
    }

    #[cfg(windows)]
    #[test]
    fn handles_count_open_files() {
        let before = handles().unwrap();
        // tests on other threads open and close handles meanwhile
        let files: Vec<_> = (0..32)
            .map(|_| std::fs::File::open(std::env::current_exe().unwrap()).unwrap())
            .collect();
        assert!(handles().unwrap() >= before + 24);
        drop(files);
    }

    #[test]
    fn cpu_time_grows_with_work() {
        let before = cpu_time().unwrap();
        let start = std::time::Instant::now();
        let mut x = 0u64;
        while start.elapsed().as_millis() < 100 {
            x = black_box(x.wrapping_add(1));
        }
        assert!(cpu_time().unwrap() > before);
    }

    #[test]
    fn slope() {
        assert_eq!(
            slope_per_hour(&[(0.0, 10.0), (1.0, 11.0), (2.0, 12.0)]),
            Some(1.0)
        );
        assert_eq!(slope_per_hour(&[(0.0, 5.0), (1.0, 5.0)]), Some(0.0));
        assert_eq!(slope_per_hour(&[(1.0, 5.0)]), None);
    }
}
