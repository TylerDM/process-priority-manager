//! Reads and writes rules in the registry.
//!
//! Windows reads launch priorities from
//! `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options\<name>.exe\PerfOptions`
//! when it creates a process. The `<name>.exe` keys are shared with other
//! settings (debuggers, mitigation policies, ...), so the store only ever
//! touches the `PerfOptions` values it owns, and removes a key only once it
//! is completely empty.

use crate::priority::{CpuPriority, IoPriority, Rule};
use windows_registry::{Key, LOCAL_MACHINE};

pub const IFEO_PATH: &str =
    r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";
const PERF_OPTIONS: &str = "PerfOptions";
const CPU_VALUE: &str = "CpuPriorityClass";
const IO_VALUE: &str = "IoPriority";

const E_FILE_NOT_FOUND: i32 = 0x8007_0002_u32 as i32;
const E_ACCESS_DENIED: i32 = 0x8007_0005_u32 as i32;

pub type Error = windows::core::Error;
pub type Result<T> = windows::core::Result<T>;

pub fn is_not_found(error: &Error) -> bool {
    error.code().0 == E_FILE_NOT_FOUND
}

pub fn is_access_denied(error: &Error) -> bool {
    error.code().0 == E_ACCESS_DENIED
}

/// Where rules live: the real IFEO key, or a scratch key under HKCU in tests.
pub struct Store {
    root: &'static Key,
    path: String,
}

impl Store {
    /// The machine-wide key Windows actually reads.
    pub fn system() -> Self {
        Self::at(LOCAL_MACHINE, IFEO_PATH)
    }

    pub fn at(root: &'static Key, path: impl Into<String>) -> Self {
        Self {
            root,
            path: path.into(),
        }
    }

    /// Every program with at least one priority this app understands, sorted
    /// by name.
    pub fn load(&self) -> Result<Vec<Rule>> {
        let base = match self.root.open(&self.path) {
            Ok(base) => base,
            Err(e) if is_not_found(&e) => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut rules: Vec<Rule> = base
            .keys()?
            .filter_map(|image| {
                // A key we can't open is someone else's business; skip it.
                let perf = base.open(format!(r"{image}\{PERF_OPTIONS}")).ok()?;
                let rule = Rule {
                    cpu: perf.get_u32(CPU_VALUE).ok().and_then(CpuPriority::from_raw),
                    io: perf.get_u32(IO_VALUE).ok().and_then(IoPriority::from_raw),
                    image,
                };
                (!rule.is_empty()).then_some(rule)
            })
            .collect();
        rules.sort_by_key(|r| r.image.to_lowercase());
        Ok(rules)
    }

    /// Writes `rule`, creating its keys as needed. A rule with no priorities
    /// is removed instead.
    pub fn save(&self, rule: &Rule) -> Result<()> {
        if rule.is_empty() {
            return self.remove(&rule.image);
        }
        let perf = self
            .root
            .create(format!(r"{}\{}\{PERF_OPTIONS}", self.path, rule.image))?;
        set_or_remove(&perf, CPU_VALUE, rule.cpu.map(CpuPriority::raw))?;
        set_or_remove(&perf, IO_VALUE, rule.io.map(IoPriority::raw))
    }

    /// Removes the priorities for `image`, then any key left empty by that.
    /// Other settings on the same program are kept.
    pub fn remove(&self, image: &str) -> Result<()> {
        let image_path = format!(r"{}\{image}", self.path);
        let image_key = match self.root.options().read().write().open(&image_path) {
            Ok(key) => key,
            Err(e) if is_not_found(&e) => return Ok(()),
            Err(e) => return Err(e),
        };
        match image_key.options().read().write().open(PERF_OPTIONS) {
            Ok(perf) => {
                set_or_remove(&perf, CPU_VALUE, None)?;
                set_or_remove(&perf, IO_VALUE, None)?;
                if is_empty(&perf)? {
                    drop(perf);
                    image_key.remove_tree(PERF_OPTIONS)?;
                }
            }
            Err(e) if is_not_found(&e) => {}
            Err(e) => return Err(e),
        }
        if is_empty(&image_key)? {
            drop(image_key);
            self.root
                .options()
                .read()
                .write()
                .open(&self.path)?
                .remove_tree(image)?;
        }
        Ok(())
    }
}

fn set_or_remove(key: &Key, name: &str, value: Option<u32>) -> Result<()> {
    match value {
        Some(value) => key.set_u32(name, value),
        None => match key.remove_value(name) {
            Err(e) if is_not_found(&e) => Ok(()),
            other => other,
        },
    }
}

fn is_empty(key: &Key) -> Result<bool> {
    Ok(key.keys()?.next().is_none() && key.values()?.next().is_none())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_registry::CURRENT_USER;

    const TEST_ROOT: &str = r"Software\process-priority-manager-tests";

    /// A scratch store under HKCU, deleted when the test ends.
    struct Scratch {
        store: Store,
        name: String,
    }

    impl Scratch {
        fn new(test: &str) -> Self {
            let name = format!("{test}-{}", std::process::id());
            let path = format!(r"{TEST_ROOT}\{name}");
            CURRENT_USER.create(&path).unwrap();
            Self {
                store: Store::at(CURRENT_USER, path),
                name,
            }
        }

        fn key(&self, sub: &str) -> Result<Key> {
            CURRENT_USER.open(format!(r"{}\{sub}", self.store.path))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            if let Ok(root) = CURRENT_USER.options().read().write().open(TEST_ROOT) {
                _ = root.remove_tree(&self.name);
            }
        }
    }

    fn rule(image: &str, cpu: Option<CpuPriority>, io: Option<IoPriority>) -> Rule {
        Rule {
            image: image.into(),
            cpu,
            io,
        }
    }

    #[test]
    fn missing_base_key_loads_empty() {
        let store = Store::at(
            CURRENT_USER,
            r"Software\process-priority-manager-tests\nope",
        );
        assert!(store.load().unwrap().is_empty());
    }

    #[test]
    fn save_then_load_round_trips() {
        let s = Scratch::new("round-trip");
        let cargo = rule(
            "cargo.exe",
            Some(CpuPriority::BelowNormal),
            Some(IoPriority::Low),
        );
        let rustc = rule("rustc.exe", Some(CpuPriority::Low), None);
        s.store.save(&rustc).unwrap();
        s.store.save(&cargo).unwrap();
        assert_eq!(s.store.load().unwrap(), vec![cargo, rustc]);

        let perf = s.key(r"cargo.exe\PerfOptions").unwrap();
        assert_eq!(perf.get_u32("CpuPriorityClass").unwrap(), 5);
        assert_eq!(perf.get_u32("IoPriority").unwrap(), 1);
    }

    #[test]
    fn save_clears_a_priority_set_to_default() {
        let s = Scratch::new("clear-one");
        let mut r = rule(
            "cargo.exe",
            Some(CpuPriority::BelowNormal),
            Some(IoPriority::Low),
        );
        s.store.save(&r).unwrap();
        r.io = None;
        s.store.save(&r).unwrap();
        let perf = s.key(r"cargo.exe\PerfOptions").unwrap();
        assert!(perf.get_u32("IoPriority").is_err());
        assert_eq!(s.store.load().unwrap(), vec![r]);
    }

    #[test]
    fn programs_without_priorities_are_not_listed() {
        let s = Scratch::new("unrelated");
        // Another tool's setting, and a PerfOptions with only an unknown value.
        s.store
            .root
            .create(format!(r"{}\debugme.exe", s.store.path))
            .unwrap()
            .set_string("Debugger", "vsjitdebugger.exe")
            .unwrap();
        s.store
            .root
            .create(format!(r"{}\realtime.exe\PerfOptions", s.store.path))
            .unwrap()
            .set_u32("CpuPriorityClass", 4)
            .unwrap();
        assert!(s.store.load().unwrap().is_empty());
    }

    #[test]
    fn remove_deletes_keys_it_empties() {
        let s = Scratch::new("remove-empty");
        s.store
            .save(&rule("cargo.exe", Some(CpuPriority::Low), None))
            .unwrap();
        s.store.remove("cargo.exe").unwrap();
        assert!(s.key("cargo.exe").is_err());
        assert!(s.store.load().unwrap().is_empty());
    }

    #[test]
    fn remove_keeps_other_settings() {
        let s = Scratch::new("remove-shared");
        s.store
            .save(&rule("game.exe", Some(CpuPriority::High), None))
            .unwrap();
        s.store
            .root
            .create(format!(r"{}\game.exe", s.store.path))
            .unwrap()
            .set_u32("MitigationOptions", 1)
            .unwrap();
        s.store
            .root
            .create(format!(r"{}\game.exe\PerfOptions", s.store.path))
            .unwrap()
            .set_u32("PagePriority", 1)
            .unwrap();

        s.store.remove("game.exe").unwrap();

        let image = s.key("game.exe").unwrap();
        assert_eq!(image.get_u32("MitigationOptions").unwrap(), 1);
        let perf = s.key(r"game.exe\PerfOptions").unwrap();
        assert_eq!(perf.get_u32("PagePriority").unwrap(), 1);
        assert!(perf.get_u32("CpuPriorityClass").is_err());
    }

    #[test]
    fn saving_an_empty_rule_removes_it() {
        let s = Scratch::new("save-empty");
        s.store
            .save(&rule("cargo.exe", None, Some(IoPriority::VeryLow)))
            .unwrap();
        s.store.save(&rule("cargo.exe", None, None)).unwrap();
        assert!(s.key("cargo.exe").is_err());
    }

    #[test]
    fn removing_a_missing_program_is_fine() {
        let s = Scratch::new("remove-missing");
        s.store.remove("never.exe").unwrap();
    }
}
