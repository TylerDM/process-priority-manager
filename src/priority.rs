//! The priorities Windows can apply when it starts a program, and the rule
//! that ties a set of them to a program's file name.
//!
//! The raw numbers are the `REG_DWORD` values Windows reads from
//! `Image File Execution Options\<name>.exe\PerfOptions`. They are not the
//! `*_PRIORITY_CLASS` flags `SetPriorityClass` takes.

/// `CpuPriorityClass`. Realtime (4) is left out: Windows ignores it here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CpuPriority {
    Low,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
}

impl CpuPriority {
    /// In the order the UI lists them, lowest first.
    pub const ALL: [Self; 5] = [
        Self::Low,
        Self::BelowNormal,
        Self::Normal,
        Self::AboveNormal,
        Self::High,
    ];

    pub const fn raw(self) -> u32 {
        match self {
            Self::Low => 1,
            Self::Normal => 2,
            Self::High => 3,
            Self::BelowNormal => 5,
            Self::AboveNormal => 6,
        }
    }

    pub fn from_raw(raw: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.raw() == raw)
    }

    /// Task Manager's names, so the two tools agree. Task Manager calls the
    /// idle class "Low".
    pub const fn label(self) -> &'static str {
        match self {
            Self::Low => "Low",
            Self::BelowNormal => "Below normal",
            Self::Normal => "Normal",
            Self::AboveNormal => "Above normal",
            Self::High => "High",
        }
    }
}

/// `IoPriority`. Windows only honours priorities up to Normal here.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IoPriority {
    VeryLow,
    Low,
    Normal,
}

impl IoPriority {
    pub const ALL: [Self; 3] = [Self::VeryLow, Self::Low, Self::Normal];

    pub const fn raw(self) -> u32 {
        match self {
            Self::VeryLow => 0,
            Self::Low => 1,
            Self::Normal => 2,
        }
    }

    pub fn from_raw(raw: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.raw() == raw)
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::VeryLow => "Very low",
            Self::Low => "Low",
            Self::Normal => "Normal",
        }
    }
}

/// One program's launch priorities. `None` means "leave it to Windows": the
/// value is absent from the registry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Rule {
    /// The file name the rule matches, such as `cargo.exe`. Windows matches it
    /// case-insensitively and wherever the program lives.
    pub image: String,
    pub cpu: Option<CpuPriority>,
    pub io: Option<IoPriority>,
}

impl Rule {
    pub fn is_empty(&self) -> bool {
        self.cpu.is_none() && self.io.is_none()
    }
}

/// Turns what someone typed into the file name a rule matches on.
///
/// Accepts a bare name (`cargo`), a file name (`cargo.exe`) or a full path
/// (`C:\Users\me\.cargo\bin\cargo.exe`), since Windows only looks at the
/// file name. Adds `.exe` when there is no extension.
pub fn normalize_image(input: &str) -> Result<String, &'static str> {
    let trimmed = input.trim().trim_matches('"').trim();
    let name = trimmed
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .trim();
    if name.is_empty() {
        return Err("Enter a program name, such as cargo.exe.");
    }
    if name
        .chars()
        .any(|c| c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return Err("A file name can't contain < > : \" | ? or *.");
    }
    if name.ends_with('.') || name.ends_with(' ') {
        return Err("A file name can't end with a dot or a space.");
    }
    let has_extension = name
        .rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && !ext.is_empty());
    Ok(if has_extension {
        name.to_string()
    } else {
        format!("{name}.exe")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_values_round_trip() {
        for p in CpuPriority::ALL {
            assert_eq!(CpuPriority::from_raw(p.raw()), Some(p));
        }
        for p in IoPriority::ALL {
            assert_eq!(IoPriority::from_raw(p.raw()), Some(p));
        }
    }

    #[test]
    fn raw_values_match_windows() {
        assert_eq!(CpuPriority::Low.raw(), 1);
        assert_eq!(CpuPriority::Normal.raw(), 2);
        assert_eq!(CpuPriority::High.raw(), 3);
        assert_eq!(CpuPriority::BelowNormal.raw(), 5);
        assert_eq!(CpuPriority::AboveNormal.raw(), 6);
        assert_eq!(IoPriority::VeryLow.raw(), 0);
        assert_eq!(IoPriority::Normal.raw(), 2);
    }

    #[test]
    fn unknown_raw_values_are_none() {
        assert_eq!(CpuPriority::from_raw(4), None); // realtime
        assert_eq!(CpuPriority::from_raw(0), None);
        assert_eq!(IoPriority::from_raw(3), None); // high
    }

    #[test]
    fn normalizes_names() {
        assert_eq!(normalize_image("cargo").unwrap(), "cargo.exe");
        assert_eq!(normalize_image("  rustc.exe ").unwrap(), "rustc.exe");
        assert_eq!(
            normalize_image(r#""C:\Users\me\.cargo\bin\cargo.exe""#).unwrap(),
            "cargo.exe"
        );
        assert_eq!(normalize_image("tool.com").unwrap(), "tool.com");
        assert_eq!(normalize_image(".hidden").unwrap(), ".hidden.exe");
    }

    #[test]
    fn rejects_bad_names() {
        assert!(normalize_image("").is_err());
        assert!(normalize_image("   ").is_err());
        assert!(normalize_image(r"C:\tools\").is_err());
        assert!(normalize_image("a*b.exe").is_err());
        assert!(normalize_image("name.").is_err());
    }

    #[test]
    fn empty_means_no_priorities() {
        let mut rule = Rule {
            image: "cargo.exe".into(),
            cpu: None,
            io: Some(IoPriority::Low),
        };
        assert!(!rule.is_empty());
        rule.io = None;
        assert!(rule.is_empty());
    }
}
