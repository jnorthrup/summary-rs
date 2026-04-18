//! Dependency installation and model download module for summarize2-rs.
//!
//! Ported from the bash summarize2 script's install_dependency() and download_model() functions.
//! Supports three dependency types:
//!   - pip: Python packages installed via `python3 -m pip install --user`
//!   - sys: System packages installed via apt (Linux) or brew (macOS)
//!   - src: Source builds via git clone + make (e.g., whisper.cpp)
//!
//! Model download uses a multi-tool fallback: aria2c -> curl -> wget,
//! with file-size validation (>= 10 MB) and automatic re-download on failure.

use std::collections::HashSet;
use std::env;
use std::path::{Path, PathBuf};
use std::process;

use crate::download::has_command;
use crate::platform::{Os, Platform};

/// Minimum acceptable model file size: 10 MB.
const MIN_MODEL_SIZE_BYTES: u64 = 10 * 1024 * 1024;

/// Default whisper model URL.
const MODEL_URL: &str =
    "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-tdrz.bin";

/// Default whisper model filename.
const MODEL_FILENAME: &str = "ggml-small.en-tdrz.bin";

// ---------------------------------------------------------------------------
// Dependency type enum
// ---------------------------------------------------------------------------

/// How a dependency can be installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DepSource {
    /// Python package installed via `python3 -m pip install --user <package>`.
    Pip { package: String },
    /// System package installed via the platform package manager.
    Sys { package: String },
    /// Source build: git clone + make.
    Src { url: String },
}

/// A single dependency entry.
#[derive(Debug, Clone)]
pub struct Dependency {
    /// Human-readable key / command name used to check existence (e.g. "yt-dlp", "ffmpeg").
    pub key: String,
    /// The command name used for `which` checks (may differ from key, e.g. "pip3" for key "pip").
    pub cmd_name: String,
    /// How to install this dependency.
    pub source: DepSource,
}

/// A validated whisper-cli runtime configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhisperCliRuntime {
    /// Absolute path to the usable whisper-cli binary.
    pub path: String,
    /// Optional DYLD library path needed to launch it on macOS.
    pub dyld_library_path: Option<String>,
}

// ---------------------------------------------------------------------------
// Dependency registry
// ---------------------------------------------------------------------------

/// Build the full list of dependencies for the given platform.
///
/// Mirrors the bash DEPENDENCIES associative array, including platform-specific
/// python3/pip entries.
pub fn build_dependencies(platform: &Platform) -> Vec<Dependency> {
    let mut deps: Vec<Dependency> = Vec::new();

    // pip-based dependencies
    deps.push(Dependency {
        key: "yt-dlp".into(),
        cmd_name: "yt-dlp".into(),
        source: DepSource::Pip {
            package: "yt-dlp".into(),
        },
    });
    deps.push(Dependency {
        key: "aria2p".into(),
        cmd_name: "aria2p".into(),
        source: DepSource::Pip {
            package: "aria2p".into(),
        },
    });

    // System packages
    deps.push(Dependency {
        key: "ffmpeg".into(),
        cmd_name: "ffmpeg".into(),
        source: DepSource::Sys {
            package: "ffmpeg".into(),
        },
    });
    deps.push(Dependency {
        key: "aria2c".into(),
        cmd_name: "aria2c".into(),
        source: DepSource::Sys {
            package: "aria2".into(),
        },
    });
    deps.push(Dependency {
        key: "git".into(),
        cmd_name: "git".into(),
        source: DepSource::Sys {
            package: "git".into(),
        },
    });
    deps.push(Dependency {
        key: "make".into(),
        cmd_name: "make".into(),
        source: DepSource::Sys {
            package: "make".into(),
        },
    });

    // Platform-specific python/pip system packages
    match platform.os {
        Os::Linux => {
            deps.push(Dependency {
                key: "python3".into(),
                cmd_name: "python3".into(),
                source: DepSource::Sys {
                    package: "python3".into(),
                },
            });
            deps.push(Dependency {
                key: "pip".into(),
                cmd_name: "pip3".into(),
                source: DepSource::Sys {
                    package: "python3-pip".into(),
                },
            });
        }
        Os::MacOS => {
            deps.push(Dependency {
                key: "python3".into(),
                cmd_name: "python3".into(),
                source: DepSource::Sys {
                    package: "python@3.9".into(),
                },
            });
            // pip comes with brew python on macOS
        }
        Os::Unknown => {}
    }

    // Source build: whisper.cpp
    deps.push(Dependency {
        key: "whisper-cli".into(),
        cmd_name: "whisper-cli".into(),
        source: DepSource::Src {
            url: "https://github.com/ggerganov/whisper.cpp".into(),
        },
    });

    deps
}

// ---------------------------------------------------------------------------
// PATH helpers
// ---------------------------------------------------------------------------

/// Ensure `~/.local/bin` is on PATH (pip --user installs there).
pub fn ensure_user_bin_in_path() {
    let home = env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let user_bin = format!("{home}/.local/bin");
    let path_var = env::var("PATH").unwrap_or_default();

    if Path::new(&user_bin).is_dir() && !path_var.split(':').any(|p| p == user_bin) {
        eprintln!("Adding {user_bin} to PATH");
        let new_path = format!("{user_bin}:{path_var}");
        env::set_var("PATH", &new_path);
    }
}

/// Ensure the whisper.cpp build directory is on PATH.
pub fn ensure_whisper_in_path(platform: &Platform) {
    let path_var = env::var("PATH").unwrap_or_default();
    let path_entries: HashSet<&str> = path_var.split(':').collect();
    let whisper_dirs = managed_whisper_dirs(platform);
    let missing_dirs: Vec<String> = whisper_dirs
        .iter()
        .filter(|dir| dir.join("whisper-cli").is_file())
        .filter_map(|dir| {
            let dir_str = dir.to_string_lossy().to_string();
            (!path_entries.contains(dir_str.as_str())).then_some(dir_str)
        })
        .collect();

    if !missing_dirs.is_empty() {
        eprintln!("Adding {} to PATH", missing_dirs.join(":"));
        let new_path = if path_var.is_empty() {
            missing_dirs.join(":")
        } else {
            format!("{}:{path_var}", missing_dirs.join(":"))
        };
        env::set_var("PATH", &new_path);
    }
}

fn managed_whisper_dirs(platform: &Platform) -> Vec<PathBuf> {
    let whisper_root = PathBuf::from(platform.cache_dir()).join("whisper.cpp");
    vec![whisper_root.join("build").join("bin"), whisper_root]
}

fn discover_command_paths(cmd: &str) -> Vec<PathBuf> {
    let path_var = env::var("PATH").unwrap_or_default();
    let mut seen = HashSet::new();
    let mut paths = Vec::new();

    for dir in path_var.split(':').filter(|dir| !dir.is_empty()) {
        let candidate = Path::new(dir).join(cmd);
        if !candidate.is_file() {
            continue;
        }

        let canonical = std::fs::canonicalize(&candidate).unwrap_or(candidate);
        let key = canonical.to_string_lossy().to_string();
        if seen.insert(key) {
            paths.push(canonical);
        }
    }

    paths
}

fn whisper_cli_candidates(platform: &Platform) -> Vec<PathBuf> {
    let mut seen = HashSet::new();
    let mut candidates = Vec::new();

    for managed_dir in managed_whisper_dirs(platform) {
        let candidate = managed_dir.join("whisper-cli");
        if candidate.is_file() {
            let canonical = std::fs::canonicalize(&candidate).unwrap_or(candidate);
            let key = canonical.to_string_lossy().to_string();
            if seen.insert(key) {
                candidates.push(canonical);
            }
        }
    }

    for candidate in discover_command_paths("whisper-cli") {
        let key = candidate.to_string_lossy().to_string();
        if seen.insert(key) {
            candidates.push(candidate);
        }
    }

    candidates
}

fn whisper_dyld_library_path(platform: &Platform, binary_path: &Path) -> Option<String> {
    if platform.os != Os::MacOS {
        return None;
    }

    let mut seen = HashSet::new();
    let mut dirs = Vec::new();
    let mut anchors = Vec::new();
    let mut cursor = binary_path.parent();

    // Cover both root-level builds (.../whisper.cpp/whisper-cli) and newer
    // build/bin layouts (.../whisper.cpp/build/bin/whisper-cli).
    for _ in 0..3 {
        if let Some(path) = cursor {
            anchors.push(path.to_path_buf());
            cursor = path.parent();
        } else {
            break;
        }
    }

    let suffixes = ["", "src", "ggml/src", "build/src", "build/ggml/src", "lib"];
    for anchor in anchors {
        for suffix in suffixes {
            let dir = if suffix.is_empty() {
                anchor.clone()
            } else {
                anchor.join(suffix)
            };
            if dir.is_dir() {
                let dir_str = dir.to_string_lossy().to_string();
                if seen.insert(dir_str.clone()) {
                    dirs.push(dir_str);
                }
            }
        }
    }

    for common_dir in ["/usr/local/lib", "/opt/homebrew/lib"] {
        if Path::new(common_dir).is_dir() && seen.insert(common_dir.to_string()) {
            dirs.push(common_dir.to_string());
        }
    }

    if let Ok(existing) = env::var("DYLD_LIBRARY_PATH") {
        for dir in existing.split(':').filter(|dir| !dir.is_empty()) {
            if Path::new(dir).is_dir() && seen.insert(dir.to_string()) {
                dirs.push(dir.to_string());
            }
        }
    }

    (!dirs.is_empty()).then_some(dirs.join(":"))
}

fn probe_whisper_cli(binary_path: &Path, platform: &Platform) -> Result<WhisperCliRuntime, String> {
    let path_str = binary_path.to_string_lossy().to_string();
    let dyld_library_path = whisper_dyld_library_path(platform, binary_path);

    let mut command = process::Command::new(binary_path);
    command
        .arg("--help")
        .stdout(process::Stdio::piped())
        .stderr(process::Stdio::piped());

    if let Some(path) = &dyld_library_path {
        command.env("DYLD_LIBRARY_PATH", path);
    }

    let output = command.output().map_err(|e| format!("{path_str}: {e}"))?;

    if output.status.success() {
        return Ok(WhisperCliRuntime {
            path: path_str,
            dyld_library_path,
        });
    }

    let combined = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let preview = combined.lines().take(8).collect::<Vec<_>>().join("\n");
    let detail = if preview.trim().is_empty() {
        format!("exit status {}", output.status)
    } else {
        preview
    };

    Err(format!("{path_str}: {detail}"))
}

/// Resolve a working whisper-cli binary for the current environment.
pub fn resolve_whisper_cli(platform: &Platform) -> Result<WhisperCliRuntime, String> {
    ensure_user_bin_in_path();
    ensure_whisper_in_path(platform);

    let candidates = whisper_cli_candidates(platform);
    if candidates.is_empty() {
        return Err("whisper-cli was not found on PATH or in the managed cache".to_string());
    }

    let mut failures = Vec::new();
    for candidate in candidates {
        match probe_whisper_cli(&candidate, platform) {
            Ok(runtime) => return Ok(runtime),
            Err(err) => failures.push(err),
        }
    }

    Err(format!(
        "no usable whisper-cli found:\n{}",
        failures.join("\n")
    ))
}

// ---------------------------------------------------------------------------
// Command execution helpers
// ---------------------------------------------------------------------------

/// Run a command and return whether it succeeded.
fn run_cmd(program: &str, args: &[&str]) -> bool {
    eprintln!("Running: {program} {}", args.join(" "));
    let status = process::Command::new(program)
        .args(args)
        .stdout(process::Stdio::inherit())
        .stderr(process::Stdio::inherit())
        .status();

    match status {
        Ok(s) => s.success(),
        Err(e) => {
            eprintln!("Error running {program}: {e}");
            false
        }
    }
}

/// Run a command, capture output, return success and combined stdout+stderr.
fn run_cmd_capture(program: &str, args: &[&str]) -> (bool, String) {
    let output = process::Command::new(program)
        .args(args)
        .stdout(process::Stdio::piped())
        .stderr(process::Stdio::piped())
        .output();

    match output {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).to_string();
            let stderr = String::from_utf8_lossy(&out.stderr).to_string();
            (out.status.success(), format!("{stdout}{stderr}"))
        }
        Err(e) => (false, format!("Error running {program}: {e}")),
    }
}

// ---------------------------------------------------------------------------
// Dependency installation
// ---------------------------------------------------------------------------

/// Install a single dependency according to its source type.
///
/// Returns Ok(()) on success, Err with a message on failure.
pub fn install_dependency(
    dep: &Dependency,
    platform: &Platform,
    all_deps: &[Dependency],
) -> Result<(), String> {
    eprintln!("Attempting to install {}...", dep.key);

    match &dep.source {
        DepSource::Pip { package } => install_pip(dep, package, platform),
        DepSource::Sys { package } => install_sys(dep, package, platform),
        DepSource::Src { url } => install_src(dep, url, platform, all_deps),
    }
}

/// Install a pip-based dependency.
fn install_pip(dep: &Dependency, package: &str, platform: &Platform) -> Result<(), String> {
    eprintln!("Installing {} via pip...", dep.key);

    // Ensure python3 and pip are available
    if !has_command("python3") || !has_pip() {
        eprintln!("python3 or pip not found; attempting system install...");
        match platform.os {
            Os::Linux => {
                run_cmd("sudo", &["apt-get", "update"]);
                run_cmd(
                    "sudo",
                    &["apt-get", "install", "-y", "python3", "python3-pip"],
                );
            }
            Os::MacOS => {
                run_cmd("brew", &["install", "python@3.9"]);
            }
            Os::Unknown => {}
        }
        if !has_command("python3") || !has_pip() {
            return Err(format!(
                "Failed to ensure python3 and pip installation for {}",
                dep.key
            ));
        }
    }

    // Attempt pip install
    if run_cmd("python3", &["-m", "pip", "install", "--user", package]) {
        eprintln!("{} installed via pip.", dep.key);
    } else {
        // Check if command exists anyway (maybe installed previously)
        ensure_user_bin_in_path();
        if !has_command(&dep.cmd_name) {
            return Err(format!("Failed to install {} via pip.", dep.key));
        } else {
            eprintln!(
                "Warning: pip install command failed, but {} seems to be available.",
                dep.cmd_name
            );
        }
    }

    ensure_user_bin_in_path();
    Ok(())
}

/// Check whether pip is functional.
fn has_pip() -> bool {
    let (ok, _) = run_cmd_capture("python3", &["-m", "pip", "--version"]);
    ok
}

/// Install a system package using the platform package manager.
fn install_sys(dep: &Dependency, package: &str, platform: &Platform) -> Result<(), String> {
    eprintln!("Installing system package {} for {}...", package, dep.key);

    let success = match platform.pkg_manager() {
        "apt" => {
            run_cmd("sudo", &["apt-get", "update"]);
            run_cmd("sudo", &["apt-get", "install", "-y", package])
        }
        "brew" => run_cmd("brew", &["install", package]),
        _ => {
            return Err(format!(
                "Unknown package manager for platform; cannot install {}",
                package
            ));
        }
    };

    if !success {
        return Err(format!(
            "Failed to install system package {} for {}",
            package, dep.key
        ));
    }

    // Verify pip command works after installing python3-pip on Linux
    if dep.key == "pip" && platform.os == Os::Linux {
        if !has_pip() {
            return Err("Installed python3-pip but pip command still not found.".to_string());
        }
    }

    Ok(())
}

/// Install a source-based dependency (git clone + make).
fn install_src(
    dep: &Dependency,
    url: &str,
    platform: &Platform,
    all_deps: &[Dependency],
) -> Result<(), String> {
    eprintln!("Building {} ({}) from source...", dep.key, url);

    // Need git and make
    if !has_command("git") {
        if let Some(git_dep) = all_deps.iter().find(|d| d.key == "git") {
            install_dependency(git_dep, platform, all_deps)?;
        }
    }
    if !has_command("make") {
        if let Some(make_dep) = all_deps.iter().find(|d| d.key == "make") {
            install_dependency(make_dep, platform, all_deps)?;
        }
    }

    if !has_command("git") || !has_command("make") {
        return Err(
            "git or make command not found after installation attempt. Cannot build from source."
                .to_string(),
        );
    }

    let srcdir = format!(
        "{}/{}",
        platform.cache_dir(),
        Path::new(url)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
    );

    if Path::new(&srcdir).is_dir() {
        eprintln!(
            "Source directory {} already exists. Pulling latest changes.",
            srcdir
        );
        run_cmd("git", &["-C", &srcdir, "pull"]);
    } else {
        eprintln!("Cloning {} into {}...", url, srcdir);
        if !run_cmd("git", &["clone", "--depth", "1", url, &srcdir]) {
            return Err(format!("Failed to clone {}.", url));
        }
    }

    // Build
    let build_flags = platform.whisper_build_flags();
    let build_flags_display = if build_flags.is_empty() {
        "(default)".to_string()
    } else {
        build_flags.to_string()
    };
    eprintln!(
        "Building in {} with flags: {}...",
        srcdir, build_flags_display
    );

    // Determine parallel jobs
    let cores = num_cpus();
    let cores_str = cores.to_string();

    // make clean
    run_cmd("make", &["-C", &srcdir, "clean"]);

    // make with build flags and whisper-cli target
    let mut make_args = vec!["-C".to_string(), srcdir.clone()];
    make_args.extend(build_flags.split_whitespace().map(str::to_string));
    make_args.push("-j".to_string());
    make_args.push(cores_str.clone());
    make_args.push("whisper-cli".to_string());
    let make_args_ref: Vec<&str> = make_args.iter().map(|arg| arg.as_str()).collect();
    let make_success = run_cmd("make", &make_args_ref);

    if !make_success {
        return Err(format!("Failed to build {} from source.", dep.key));
    }

    ensure_whisper_in_path(platform);
    Ok(())
}

/// Attempt to detect the number of available CPUs (mirrors `nproc`).
fn num_cpus() -> usize {
    // Try nproc first
    let (ok, output) = run_cmd_capture("nproc", &[]);
    if ok {
        if let Ok(n) = output.trim().parse::<usize>() {
            return n;
        }
    }
    // Fallback: try sysctl on macOS
    let (ok, output) = run_cmd_capture("sysctl", &["-n", "hw.ncpu"]);
    if ok {
        if let Ok(n) = output.trim().parse::<usize>() {
            return n;
        }
    }
    // Default
    4
}

// ---------------------------------------------------------------------------
// Check all dependencies
// ---------------------------------------------------------------------------

/// Check that all dependencies are available; install any that are missing.
///
/// Mirrors the bash dependency-check loop.
pub fn check_and_install_dependencies(platform: &Platform) {
    let deps = build_dependencies(platform);

    eprintln!("Checking dependencies...");

    for dep in &deps {
        // Pre-add potential paths
        ensure_user_bin_in_path();
        ensure_whisper_in_path(platform);

        if dep.key == "whisper-cli" {
            match resolve_whisper_cli(platform) {
                Ok(runtime) => eprintln!("whisper-cli found at {}", runtime.path),
                Err(err) => {
                    eprintln!("whisper-cli not usable.");
                    eprintln!("{err}");
                    match install_dependency(dep, platform, &deps) {
                        Ok(()) => match resolve_whisper_cli(platform) {
                            Ok(runtime) => eprintln!("whisper-cli ready at {}", runtime.path),
                            Err(probe_err) => {
                                eprintln!("Error: whisper-cli is still unusable after install.");
                                eprintln!("{probe_err}");
                                process::exit(1);
                            }
                        },
                        Err(install_err) => {
                            eprintln!("Error: {install_err}");
                            process::exit(1);
                        }
                    }
                }
            }
        } else if has_command(&dep.cmd_name) {
            eprintln!("{} found", dep.cmd_name);
        } else {
            eprintln!("{} not found.", dep.cmd_name);
            match install_dependency(dep, platform, &deps) {
                Ok(()) => {}
                Err(e) => {
                    eprintln!("Error: {e}");
                    process::exit(1);
                }
            }
        }
    }

    // Final PATH update
    ensure_user_bin_in_path();
    ensure_whisper_in_path(platform);

    eprintln!("Dependency check complete.");
}

// ---------------------------------------------------------------------------
// File-size validation
// ---------------------------------------------------------------------------

/// Check whether a file exists and is at least `min_size` bytes.
///
/// Returns `Ok(())` if the file passes, `Err(message)` otherwise.
pub fn check_file_size(file_path: &str, min_size: u64) -> Result<(), String> {
    let path = Path::new(file_path);

    if !path.is_file() {
        return Err(format!("File does not exist: {file_path}"));
    }

    let metadata = std::fs::metadata(path)
        .map_err(|e| format!("Could not read metadata for {file_path}: {e}"))?;

    let actual_size = metadata.len();

    if actual_size < min_size {
        return Err(format!(
            "Downloaded file {} is too small ({} bytes). Minimum expected: {} bytes.",
            file_path, actual_size, min_size
        ));
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Model download with multi-tool fallback
// ---------------------------------------------------------------------------

/// Compute the model path for the given platform.
pub fn model_path(platform: &Platform) -> String {
    format!("{}/models/{}", platform.cache_dir(), MODEL_FILENAME)
}

/// Ensure the whisper model is downloaded and valid.
///
/// Implements the full fallback chain: aria2c -> curl -> wget.
/// After each successful download, the file size is validated to be >= 10 MB.
/// If the file is too small it is deleted and the next tool is tried.
/// If all tools fail, the process exits with an error.
pub fn download_model(platform: &Platform) {
    let model_dir = format!("{}/models", platform.cache_dir());
    let model_path = model_path(platform);

    // Check existing model
    if Path::new(&model_path).is_file() {
        eprintln!("Checking existing model file: {model_path}");
        match check_file_size(&model_path, MIN_MODEL_SIZE_BYTES) {
            Ok(()) => {
                eprintln!("Existing model file size seems valid.");
                eprintln!("Whisper model found and seems valid at {model_path}");
                return;
            }
            Err(msg) => {
                eprintln!("{msg}");
                eprintln!("Existing model file is too small or invalid. Will attempt re-download.");
                let _ = std::fs::remove_file(&model_path);
            }
        }
    }

    eprintln!(
        "Whisper model not found or invalid at {}. Downloading...",
        model_path
    );
    std::fs::create_dir_all(&model_dir).unwrap_or_else(|e| {
        eprintln!("Error creating model directory: {e}");
        process::exit(1);
    });

    let model_basename = MODEL_FILENAME;
    let mut download_success = false;

    // --- Attempt 1: aria2c ---
    if !download_success && has_command("aria2c") {
        eprintln!("Attempting download with aria2c...");
        let ok = run_cmd(
            "aria2c",
            &[
                "--allow-overwrite=true",
                "--max-connection-per-server=5",
                "--min-split-size=1M",
                "--timeout=60",
                "-x",
                "4",
                "-s",
                "4",
                "-d",
                &model_dir,
                "-o",
                model_basename,
                MODEL_URL,
            ],
        );
        if ok {
            match check_file_size(&model_path, MIN_MODEL_SIZE_BYTES) {
                Ok(()) => {
                    eprintln!("aria2c download successful and file size is valid.");
                    download_success = true;
                }
                Err(msg) => {
                    eprintln!("aria2c downloaded file but size is invalid: {msg}");
                    let _ = std::fs::remove_file(&model_path);
                }
            }
        } else {
            eprintln!("Warning: aria2c download command failed.");
            let _ = std::fs::remove_file(&model_path);
        }
    }

    // --- Attempt 2: curl ---
    if !download_success && has_command("curl") {
        eprintln!("Falling back to curl...");
        let ok = run_cmd("curl", &["-f", "-L", "-o", &model_path, MODEL_URL]);
        if ok {
            match check_file_size(&model_path, MIN_MODEL_SIZE_BYTES) {
                Ok(()) => {
                    eprintln!("curl download successful and file size is valid.");
                    download_success = true;
                }
                Err(msg) => {
                    eprintln!("curl downloaded file but size is invalid: {msg}");
                    let _ = std::fs::remove_file(&model_path);
                }
            }
        } else {
            eprintln!("Warning: curl download command failed.");
            let _ = std::fs::remove_file(&model_path);
        }
    }

    // --- Attempt 3: wget ---
    if !download_success && has_command("wget") {
        eprintln!("Falling back to wget...");
        let ok = run_cmd("wget", &["-O", &model_path, MODEL_URL]);
        if ok {
            match check_file_size(&model_path, MIN_MODEL_SIZE_BYTES) {
                Ok(()) => {
                    eprintln!("wget download successful and file size is valid.");
                    download_success = true;
                }
                Err(msg) => {
                    eprintln!("wget downloaded file but size is invalid: {msg}");
                    let _ = std::fs::remove_file(&model_path);
                }
            }
        } else {
            eprintln!("Warning: wget download command failed.");
            let _ = std::fs::remove_file(&model_path);
        }
    }

    // Final check
    if !download_success {
        eprintln!("Error: All download attempts failed for model {MODEL_URL}.");
        process::exit(1);
    }

    eprintln!("Model downloaded successfully to {model_path}");
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_dep_source_pip() {
        let dep = Dependency {
            key: "yt-dlp".into(),
            cmd_name: "yt-dlp".into(),
            source: DepSource::Pip {
                package: "yt-dlp".into(),
            },
        };
        match &dep.source {
            DepSource::Pip { package } => assert_eq!(package, "yt-dlp"),
            _ => panic!("expected Pip source"),
        }
    }

    #[test]
    fn test_dep_source_sys() {
        let dep = Dependency {
            key: "ffmpeg".into(),
            cmd_name: "ffmpeg".into(),
            source: DepSource::Sys {
                package: "ffmpeg".into(),
            },
        };
        match &dep.source {
            DepSource::Sys { package } => assert_eq!(package, "ffmpeg"),
            _ => panic!("expected Sys source"),
        }
    }

    #[test]
    fn test_dep_source_src() {
        let dep = Dependency {
            key: "whisper-cli".into(),
            cmd_name: "whisper-cli".into(),
            source: DepSource::Src {
                url: "https://github.com/ggerganov/whisper.cpp".into(),
            },
        };
        match &dep.source {
            DepSource::Src { url } => {
                assert_eq!(url, "https://github.com/ggerganov/whisper.cpp")
            }
            _ => panic!("expected Src source"),
        }
    }

    #[test]
    fn test_build_dependencies_linux() {
        let platform = Platform {
            os: Os::Linux,
            arch: crate::platform::Arch::X86_64,
        };
        let deps = build_dependencies(&platform);

        // Should contain all dependency types
        assert!(deps
            .iter()
            .any(|d| matches!(d.source, DepSource::Pip { .. })));
        assert!(deps
            .iter()
            .any(|d| matches!(d.source, DepSource::Sys { .. })));
        assert!(deps
            .iter()
            .any(|d| matches!(d.source, DepSource::Src { .. })));

        // Linux should have python3 and pip system packages
        assert!(deps.iter().any(|d| d.key == "python3"));
        assert!(deps
            .iter()
            .any(|d| d.key == "pip" && matches!(d.source, DepSource::Sys { .. })));

        // Should have whisper-cli as src
        let whisper_dep = deps.iter().find(|d| d.key == "whisper-cli").unwrap();
        assert!(matches!(whisper_dep.source, DepSource::Src { .. }));
    }

    #[test]
    fn test_build_dependencies_macos() {
        let platform = Platform {
            os: Os::MacOS,
            arch: crate::platform::Arch::Arm64,
        };
        let deps = build_dependencies(&platform);

        // macOS should have python3 system package
        assert!(deps.iter().any(|d| d.key == "python3"));
        // But pip key should not be present as sys on macOS
        // (pip comes with brew python)
        assert!(!deps
            .iter()
            .any(|d| d.key == "pip" && matches!(d.source, DepSource::Sys { .. })));
    }

    #[test]
    fn test_check_file_size_nonexistent() {
        let result = check_file_size(
            "/tmp/nonexistent_model_file_12345.bin",
            MIN_MODEL_SIZE_BYTES,
        );
        assert!(result.is_err());
        assert!(
            result.unwrap_err().contains("does not exist"),
            "should report file does not exist"
        );
    }

    #[test]
    fn test_check_file_size_too_small() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("small_model.bin");
        std::fs::write(&file_path, b"tiny").unwrap();

        let path_str = file_path.to_string_lossy().to_string();
        let result = check_file_size(&path_str, MIN_MODEL_SIZE_BYTES);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            err.contains("too small"),
            "should report too small, got: {err}"
        );
    }

    #[test]
    fn test_check_file_size_valid() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("valid_model.bin");
        // Write 11 MB of zeros
        let data = vec![0u8; 11 * 1024 * 1024];
        std::fs::write(&file_path, &data).unwrap();

        let path_str = file_path.to_string_lossy().to_string();
        let result = check_file_size(&path_str, MIN_MODEL_SIZE_BYTES);
        assert!(result.is_ok(), "11 MB file should pass 10 MB check");
    }

    #[test]
    fn test_check_file_size_exactly_10mb() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("exact_model.bin");
        // Write exactly 10 MB
        let data = vec![0u8; 10 * 1024 * 1024];
        std::fs::write(&file_path, &data).unwrap();

        let path_str = file_path.to_string_lossy().to_string();
        let result = check_file_size(&path_str, MIN_MODEL_SIZE_BYTES);
        assert!(result.is_ok(), "exactly 10 MB should pass >= 10 MB check");
    }

    #[test]
    fn test_check_file_size_just_under_10mb() {
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("under_model.bin");
        // Write just under 10 MB
        let data = vec![0u8; 10 * 1024 * 1024 - 1];
        std::fs::write(&file_path, &data).unwrap();

        let path_str = file_path.to_string_lossy().to_string();
        let result = check_file_size(&path_str, MIN_MODEL_SIZE_BYTES);
        assert!(result.is_err(), "just under 10 MB should fail");
    }

    #[test]
    fn test_model_path() {
        let platform = Platform {
            os: Os::Linux,
            arch: crate::platform::Arch::X86_64,
        };
        let path = model_path(&platform);
        assert!(
            path.ends_with("models/ggml-small.en-tdrz.bin"),
            "model path should end with models/ggml-small.en-tdrz.bin, got: {path}"
        );
        assert!(
            path.contains("summary"),
            "model path should contain summary cache dir, got: {path}"
        );
    }

    #[test]
    fn test_ensure_user_bin_in_path_idempotent() {
        // Should not panic when called multiple times
        ensure_user_bin_in_path();
        ensure_user_bin_in_path();
    }

    #[test]
    fn test_num_cpus_returns_positive() {
        let cpus = num_cpus();
        assert!(cpus > 0, "num_cpus should return a positive number");
    }
}
