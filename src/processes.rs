//! The programs running now: where their files are, and how much CPU each is
//! using, for the picker.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    ALL_PROCESSOR_GROUPS, GetActiveProcessorCount, GetProcessTimes, OpenProcess,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

/// How long CPU use is measured for. About what Task Manager averages over.
const SAMPLE: Duration = Duration::from_secs(1);

/// A running program: every process with the same file name, taken together,
/// because that is what a rule applies to.
#[derive(Clone, Debug, PartialEq)]
pub struct Program {
    pub image: String,
    pub processes: usize,
    /// Share of the whole machine's CPU, 0 to 100, as Task Manager shows it.
    pub cpu_percent: f64,
    /// CPU time used since starting, in FILETIME units (100 ns).
    cpu_time: u64,
}

struct Process {
    pid: u32,
    image: String,
    /// `None` if Windows won't let this user look.
    times: Option<Times>,
}

#[derive(Clone, Copy)]
struct Times {
    /// With the pid, identifies the process: Windows reuses pids.
    created: u64,
    /// Kernel and user time used so far, in FILETIME units.
    cpu: u64,
}

/// The running programs, the ones using the most CPU first.
///
/// Blocking for `SAMPLE`: call it from a background task.
pub fn by_cpu_use() -> Vec<Program> {
    let before = sample();
    let start = Instant::now();
    std::thread::sleep(SAMPLE);
    let after = sample();
    // SAFETY: takes no pointers.
    let processors = unsafe { GetActiveProcessorCount(ALL_PROCESSOR_GROUPS) };
    rank(&before, after, start.elapsed(), processors)
}

fn sample() -> Vec<Process> {
    list()
        .into_iter()
        .map(|(pid, image)| Process {
            pid,
            image,
            times: process_times(pid),
        })
        .collect()
}

/// Totals CPU use between the two samples by program. Programs that were idle
/// throughout are ordered by the CPU time they have used since starting.
fn rank(
    before: &[Process],
    after: Vec<Process>,
    elapsed: Duration,
    processors: u32,
) -> Vec<Program> {
    let earlier: HashMap<(u32, u64), u64> = before
        .iter()
        .filter_map(|p| p.times.map(|t| ((p.pid, t.created), t.cpu)))
        .collect();
    let capacity = elapsed.as_nanos() as f64 / 100.0 * f64::from(processors.max(1));

    let mut programs: HashMap<String, Program> = HashMap::new();
    for process in after {
        // Windows' own pseudo-processes (System, Registry, Memory
        // Compression) have no file, so no rule can apply to them.
        if Path::new(&process.image).extension().is_none() {
            continue;
        }
        let program = programs
            .entry(process.image.to_lowercase())
            .or_insert_with(|| Program {
                image: process.image,
                processes: 0,
                cpu_percent: 0.0,
                cpu_time: 0,
            });
        program.processes += 1;
        if let Some(times) = process.times {
            // One that started since the first sample used all its time since.
            let used = earlier.get(&(process.pid, times.created)).unwrap_or(&0);
            program.cpu_percent += times.cpu.saturating_sub(*used) as f64 / capacity * 100.0;
            program.cpu_time += times.cpu;
        }
    }

    let mut programs: Vec<Program> = programs.into_values().collect();
    programs.sort_by(|a, b| {
        b.cpu_percent
            .total_cmp(&a.cpu_percent)
            .then(b.cpu_time.cmp(&a.cpu_time))
            .then_with(|| a.image.to_lowercase().cmp(&b.image.to_lowercase()))
    });
    programs
}

/// The full path of every running program this user can see, by lowercase
/// file name.
pub fn paths() -> HashMap<String, PathBuf> {
    let mut programs = HashMap::new();
    for (pid, image) in list() {
        let name = image.to_lowercase();
        if !programs.contains_key(&name)
            && let Some(path) = process_path(pid)
        {
            programs.insert(name, path);
        }
    }
    programs
}

/// The id and file name of every running process.
fn list() -> Vec<(u32, String)> {
    let mut processes = Vec::new();
    // SAFETY: the snapshot handle is closed below; the entry is sized as the
    // API requires.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return processes;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut next = Process32FirstW(snapshot, &mut entry);
        while next.is_ok() {
            processes.push((entry.th32ProcessID, wide_str(&entry.szExeFile)));
            next = Process32NextW(snapshot, &mut entry);
        }
        _ = CloseHandle(snapshot);
    }
    processes
}

fn process_times(pid: u32) -> Option<Times> {
    let (mut created, mut exited, mut kernel, mut user) = Default::default();
    // SAFETY: the handle is closed before returning; the times outlive the
    // call that fills them in.
    unsafe {
        let process: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let result = GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user);
        _ = CloseHandle(process);
        result.ok()?;
    }
    Some(Times {
        created: ticks(created),
        cpu: ticks(kernel) + ticks(user),
    })
}

fn ticks(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

fn process_path(pid: u32) -> Option<PathBuf> {
    // SAFETY: the handle is closed before returning; the buffer outlives the
    // call and its length is passed in.
    unsafe {
        let process: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buffer = [0u16; 1024];
        let mut len = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buffer.as_mut_ptr()),
            &mut len,
        );
        _ = CloseHandle(process);
        result.ok()?;
        Some(PathBuf::from(OsString::from_wide(&buffer[..len as usize])))
    }
}

fn wide_str(buffer: &[u16]) -> String {
    let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..len])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second of one processor's time, in FILETIME units.
    const SECOND: u64 = 10_000_000;

    fn process(pid: u32, image: &str, created: u64, cpu: u64) -> Process {
        Process {
            pid,
            image: image.to_string(),
            times: Some(Times { created, cpu }),
        }
    }

    fn rank_one_second(before: &[Process], after: Vec<Process>) -> Vec<Program> {
        rank(before, after, Duration::from_secs(1), 4)
    }

    #[test]
    fn busiest_first_with_processes_added_up() {
        let before = [
            process(1, "idle.exe", 1, 50 * SECOND),
            process(2, "Build.exe", 1, 0),
            process(3, "build.exe", 1, 0),
            process(4, "game.exe", 1, 0),
        ];
        let after = vec![
            process(1, "idle.exe", 1, 50 * SECOND),
            process(2, "Build.exe", 1, SECOND),
            process(3, "build.exe", 1, SECOND),
            process(4, "game.exe", 1, SECOND),
        ];
        let programs = rank_one_second(&before, after);
        let names: Vec<_> = programs.iter().map(|p| p.image.as_str()).collect();
        assert_eq!(names, ["Build.exe", "game.exe", "idle.exe"]);
        assert_eq!(programs[0].processes, 2);
        assert!((programs[0].cpu_percent - 50.0).abs() < 0.001);
        assert_eq!(programs[2].cpu_percent, 0.0);
    }

    #[test]
    fn counts_processes_started_between_samples() {
        // Pid 1 was reused: the new process has a later creation time.
        let before = [process(1, "old.exe", 1, 90 * SECOND)];
        let after = vec![process(1, "rustc.exe", 2, SECOND)];
        let programs = rank_one_second(&before, after);
        assert!((programs[0].cpu_percent - 25.0).abs() < 0.001);
    }

    #[test]
    fn idle_programs_are_ordered_by_time_used() {
        let sample = || {
            vec![
                process(1, "a.exe", 1, SECOND),
                process(2, "b.exe", 1, 2 * SECOND),
            ]
        };
        let programs = rank_one_second(&sample(), sample());
        assert_eq!(programs[0].image, "b.exe");
    }

    #[test]
    fn leaves_out_processes_without_a_file() {
        let after = vec![
            process(4, "System", 1, SECOND),
            process(5, "Memory Compression", 1, SECOND),
        ];
        assert!(rank_one_second(&[], after).is_empty());
    }

    #[test]
    fn finds_this_process() {
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_str().unwrap().to_lowercase();
        assert!(paths().contains_key(&name));
        let programs = by_cpu_use();
        assert!(programs.iter().any(|p| p.image.to_lowercase() == name));
    }
}
