//! Сколько оперативной памяти занимает сам процесс игры: для отчётов (`vram_report.rs`) и
//! для журнала, когда памяти становится подозрительно много.
//!
//! Windows: рабочий набор и частная память (`PrivateUsage`, то, что считается в лимит
//! выделения системы: когда он кончается, падают и выделения драйвера видеокарты).
//! Linux: VmRSS и резидентная анонимная память из `/proc/self/status`.

pub struct ProcessMemory {
    /// Сколько процесс держит в физической памяти, байт.
    pub working_set: u64,
    /// Частная память процесса, байт.
    pub private: u64,
}

pub fn process() -> Option<ProcessMemory> {
    imp::process()
}

#[cfg(windows)]
mod imp {
    use super::ProcessMemory;

    /// `PROCESS_MEMORY_COUNTERS_EX` из psapi.h.
    #[repr(C)]
    #[derive(Default)]
    struct Counters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
        private_usage: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
        fn K32GetProcessMemoryInfo(process: *mut core::ffi::c_void, counters: *mut Counters, cb: u32) -> i32;
    }

    pub fn process() -> Option<ProcessMemory> {
        let mut c = Counters { cb: std::mem::size_of::<Counters>() as u32, ..Default::default() };
        // SAFETY: псевдодескриптор текущего процесса и структура нужного размера на стеке.
        let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
        (ok != 0).then(|| ProcessMemory { working_set: c.working_set_size as u64, private: c.private_usage as u64 })
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::ProcessMemory;

    pub fn process() -> Option<ProcessMemory> {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let field = |name: &str| -> Option<u64> {
            let line = status.lines().find(|l| l.starts_with(name))?;
            let kb: u64 = line[name.len()..].trim().trim_end_matches("kB").trim().parse().ok()?;
            Some(kb * 1024)
        };
        Some(ProcessMemory { working_set: field("VmRSS:")?, private: field("RssAnon:")? })
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod imp {
    pub fn process() -> Option<super::ProcessMemory> {
        None
    }
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(any(windows, target_os = "linux"))]
    fn reads_own_memory() {
        let m = super::process().expect("память процесса");
        assert!(m.working_set > 1 << 20, "рабочий набор {}", m.working_set);
        assert!(m.private > 0);
    }
}
