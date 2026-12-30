//! What this process costs the PC.

use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::GetCurrentProcess;

/// Private working set, its highest total working set, and committed bytes.
pub fn now() -> (usize, usize, usize) {
    let mut c = PROCESS_MEMORY_COUNTERS_EX2::default();
    unsafe {
        let n = std::mem::size_of_val(&c) as u32;
        let _ = K32GetProcessMemoryInfo(GetCurrentProcess(), (&mut c as *mut PROCESS_MEMORY_COUNTERS_EX2).cast(), n);
    }
    (c.PrivateWorkingSetSize, c.PeakWorkingSetSize, c.PrivateUsage)
}

/// Gives memory freed after a page was made back to Windows now, instead of when it runs short.
pub fn tidy() {
    use windows::Win32::System::Memory::*;
    unsafe {
        if let Ok(h) = GetProcessHeap() {
            HeapCompact(h, HEAP_FLAGS(0));
        }
    }
}
