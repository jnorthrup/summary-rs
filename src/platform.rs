//! Platform detection module for summarize2-rs.

use std::env;
use std::fmt;

/// Supported operating systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Linux,
    MacOS,
    Unknown,
}

impl fmt::Display for Os {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Os::Linux => write!(f, "linux"),
            Os::MacOS => write!(f, "macos"),
            Os::Unknown => write!(f, "unknown"),
        }
    }
}

/// CPU architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    Aarch64,
    Arm64,
    Unknown,
}

impl fmt::Display for Arch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Arch::X86_64 => write!(f, "x86_64"),
            Arch::Aarch64 => write!(f, "aarch64"),
            Arch::Arm64 => write!(f, "arm64"),
            Arch::Unknown => write!(f, "unknown"),
        }
    }
}

/// Detected platform information.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Platform {
    pub os: Os,
    pub arch: Arch,
}

impl Platform {
    /// Detect the current platform.
    pub fn detect() -> Self {
        let os = match env::consts::OS {
            "linux" => Os::Linux,
            "macos" => Os::MacOS,
            _ => Os::Unknown,
        };
        let arch = match env::consts::ARCH {
            "x86_64" => Arch::X86_64,
            "aarch64" => Arch::Aarch64,
            "arm64" => Arch::Arm64, // unlikely on rust but possible
            _ => Arch::Unknown,
        };
        Platform { os, arch }
    }

    /// Returns the default cache directory for this platform.
    pub fn cache_dir(&self) -> String {
        let home = env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
        match self.os {
            Os::Linux => {
                let xdg = env::var("XDG_CACHE_HOME").unwrap_or_else(|_| format!("{home}/.cache"));
                format!("{xdg}/summary")
            }
            Os::MacOS => format!("{home}/Library/Caches/summary"),
            Os::Unknown => format!("{home}/.cache/summary"),
        }
    }

    /// Returns the platform-specific package manager command.
    /// Matches bash PLATFORM_CONFIG: linux uses "apt" (not "apt-get").
    pub fn pkg_manager(&self) -> &'static str {
        match self.os {
            Os::Linux => "apt",
            Os::MacOS => "brew",
            Os::Unknown => "unknown",
        }
    }

    /// Returns the bash path for this platform.
    #[allow(dead_code)]
    pub fn bash_path(&self) -> &'static str {
        match self.os {
            Os::Linux => "/bin/bash",
            Os::MacOS => "/usr/local/bin/bash",
            Os::Unknown => "/bin/bash",
        }
    }

    /// Returns whisper.cpp build flags for the current architecture.
    pub fn whisper_build_flags(&self) -> &'static str {
        match (self.os, self.arch) {
            (Os::MacOS, Arch::Arm64 | Arch::Aarch64) => "WHISPER_METAL=1 WHISPER_COREML=1",
            (Os::MacOS, Arch::X86_64) => "WHISPER_COREML=1",
            (_, Arch::X86_64) => "WHISPER_CUBLAS=1",
            (_, Arch::Arm64) => "WHISPER_METAL=1",
            (_, Arch::Aarch64) => "WHISPER_COREML=1",
            (_, Arch::Unknown) => "WHISPER_NO_ACCELERATE=1",
        }
    }
}

impl fmt::Display for Platform {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}-{}", self.os, self.arch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_detect_runs() {
        let p = Platform::detect();
        // On any reasonable CI or dev machine, OS should be known
        assert_ne!(p.os, Os::Unknown, "OS should be detected on a real machine");
        assert_ne!(
            p.arch,
            Arch::Unknown,
            "Arch should be detected on a real machine"
        );
    }

    #[test]
    fn test_cache_dir_linux() {
        let p = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        let dir = p.cache_dir();
        // Should end with /summarize2
        assert!(
            dir.ends_with("/summary"),
            "cache dir should end with /summary, got: {dir}"
        );
    }

    #[test]
    fn test_cache_dir_macos() {
        let p = Platform {
            os: Os::MacOS,
            arch: Arch::Arm64,
        };
        let dir = p.cache_dir();
        assert!(
            dir.ends_with("/summary"),
            "cache dir should end with /summary, got: {dir}"
        );
    }

    #[test]
    fn test_pkg_manager() {
        assert_eq!(
            Platform {
                os: Os::Linux,
                arch: Arch::X86_64
            }
            .pkg_manager(),
            "apt"
        );
        assert_eq!(
            Platform {
                os: Os::MacOS,
                arch: Arch::Arm64
            }
            .pkg_manager(),
            "brew"
        );
    }

    #[test]
    fn test_whisper_build_flags() {
        assert_eq!(
            Platform {
                os: Os::Linux,
                arch: Arch::X86_64
            }
            .whisper_build_flags(),
            "WHISPER_CUBLAS=1"
        );
        assert_eq!(
            Platform {
                os: Os::MacOS,
                arch: Arch::Arm64
            }
            .whisper_build_flags(),
            "WHISPER_METAL=1 WHISPER_COREML=1"
        );
        assert_eq!(
            Platform {
                os: Os::MacOS,
                arch: Arch::Aarch64
            }
            .whisper_build_flags(),
            "WHISPER_METAL=1 WHISPER_COREML=1"
        );
        assert_eq!(
            Platform {
                os: Os::Linux,
                arch: Arch::Aarch64
            }
            .whisper_build_flags(),
            "WHISPER_COREML=1"
        );
    }

    #[test]
    fn test_display() {
        let p = Platform {
            os: Os::Linux,
            arch: Arch::X86_64,
        };
        assert_eq!(format!("{p}"), "linux-x86_64");
    }
}
