//! URL download module for summarize2-rs.
//!
//! Handles URL detection, yt-dlp invocation with aria2c optional downloader,
//! Brave browser cookie extraction, OAuth retry fallback, and WAV file location.

use std::env;
use std::path::{Path, PathBuf};
use std::process;

/// Check if the given input string looks like an HTTP/HTTPS URL.
pub fn is_url(input: &str) -> bool {
    input.starts_with("http://") || input.starts_with("https://")
}

/// Check whether a command is available on the system PATH.
pub fn has_command(cmd: &str) -> bool {
    process::Command::new("which")
        .arg(cmd)
        .stdout(process::Stdio::null())
        .stderr(process::Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Detect whether a Brave browser cookie/profile directory exists.
///
/// Checks platform-specific paths:
/// - Linux: `~/.config/BraveSoftware/Brave-Browser`
/// - macOS: `~/Library/Application Support/BraveSoftware/Brave-Browser`
pub fn has_brave_cookies() -> bool {
    let home = env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());

    let linux_path = format!("{home}/.config/BraveSoftware/Brave-Browser");
    let macos_path = format!("{home}/Library/Application Support/BraveSoftware/Brave-Browser");

    Path::new(&linux_path).is_dir() || Path::new(&macos_path).is_dir()
}

/// Generate a unique output basename for the downloaded file.
///
/// Uses `downloaded_audio_<timestamp>` to avoid collisions, matching the bash script.
fn make_output_basename() -> String {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("downloaded_audio_{ts}")
}

/// Build the yt-dlp argument list with the appropriate flags.
///
/// This constructs the core flags: `-x --audio-format wav --audio-quality 0`.
/// Optionally appends `--downloader aria2c` if aria2c is available.
/// Optionally appends `--cookies-from-browser brave` if Brave cookies are detected.
fn build_ytdlp_args(
    url: &str,
    output_basename: &str,
    use_aria2c: bool,
    use_brave_cookies: bool,
) -> Vec<String> {
    let mut args = vec![
        "-x".to_string(),
        "--audio-format".to_string(),
        "wav".to_string(),
        "--audio-quality".to_string(),
        "0".to_string(),
    ];

    if use_aria2c {
        args.push("--downloader".to_string());
        args.push("aria2c".to_string());
    }

    if use_brave_cookies {
        args.push("--cookies-from-browser".to_string());
        args.push("brave".to_string());
    }

    args.push("--output".to_string());
    args.push(format!("{output_basename}.%(ext)s"));
    args.push(url.to_string());

    args
}

/// Run yt-dlp with the given arguments and return success/failure.
fn run_ytdlp(args: &[String]) -> bool {
    eprintln!("Running yt-dlp command: yt-dlp {}", args.join(" "));
    let status = process::Command::new("yt-dlp")
        .args(args)
        .stdout(process::Stdio::inherit())
        .stderr(process::Stdio::inherit())
        .status();

    match status {
        Ok(s) => s.success(),
        Err(e) => {
            eprintln!("Error running yt-dlp: {e}");
            false
        }
    }
}

/// Locate the downloaded WAV file after yt-dlp finishes.
///
/// Searches for files matching `<output_basename>.*` and verifies the result is a WAV file.
fn find_downloaded_wav(output_basename: &str) -> Result<PathBuf, String> {
    let pattern = format!("{output_basename}.*");
    let paths = glob::glob(&pattern).map_err(|e| format!("Glob error: {e}"))?;

    let mut found: Option<PathBuf> = None;
    for entry in paths {
        let path = entry.map_err(|e| format!("Glob entry error: {e}"))?;
        if path.is_file() {
            found = Some(path);
            break;
        }
    }

    let path = found.ok_or_else(|| {
        format!("yt-dlp succeeded but output file not found ({output_basename}.*)")
    })?;

    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();

    if ext != "wav" {
        return Err(format!(
            "Expected WAV file from yt-dlp, got '{ext}' extension: {}",
            path.display()
        ));
    }

    Ok(path)
}

/// Download audio from a URL using yt-dlp.
///
/// This function:
/// 1. Detects aria2c availability and uses it as the downloader if present
/// 2. Detects Brave browser cookies and passes them to yt-dlp
/// 3. Downloads audio as WAV via yt-dlp
/// 4. If download fails with aria2c, retries with OAuth authentication fallback
/// 5. Locates and returns the path to the downloaded WAV file
///
/// Returns the path to the downloaded WAV file on success.
pub fn download_audio_from_url(url: &str) -> Result<PathBuf, String> {
    let output_basename = make_output_basename();
    let use_aria2c = has_command("aria2c");
    let use_brave_cookies = has_brave_cookies();

    if use_aria2c {
        eprintln!("Using aria2c as downloader for yt-dlp");
    }
    if use_brave_cookies {
        eprintln!("Using Brave browser cookies for yt-dlp");
    }

    let args = build_ytdlp_args(url, &output_basename, use_aria2c, use_brave_cookies);

    let success = run_ytdlp(&args);

    if !success && use_aria2c {
        // OAuth retry fallback: remove aria2c and cookies, add --username oauth
        eprintln!("Retrying with OAuth authentication...");
        cleanup_partial_files(&output_basename);

        let retry_args = build_ytdlp_args_oauth(url, &output_basename);
        let retry_success = run_ytdlp(&retry_args);

        if !retry_success {
            cleanup_partial_files(&output_basename);
            return Err("Audio download failed using yt-dlp (tried with aria2c and OAuth fallback)".to_string());
        }
    } else if !success {
        cleanup_partial_files(&output_basename);
        return Err("Audio download failed using yt-dlp".to_string());
    }

    let wav_path = find_downloaded_wav(&output_basename)?;
    eprintln!("Audio downloaded successfully as {}", wav_path.display());
    Ok(wav_path)
}

/// Build yt-dlp args for the OAuth retry path.
///
/// Strips aria2c and cookie flags, adds `--username oauth` for authentication.
fn build_ytdlp_args_oauth(url: &str, output_basename: &str) -> Vec<String> {
    vec![
        "-x".to_string(),
        "--audio-format".to_string(),
        "wav".to_string(),
        "--audio-quality".to_string(),
        "0".to_string(),
        "--username".to_string(),
        "oauth".to_string(),
        "--output".to_string(),
        format!("{output_basename}.%(ext)s"),
        url.to_string(),
    ]
}

/// Remove any partially downloaded files matching the output basename.
fn cleanup_partial_files(output_basename: &str) {
    let pattern = format!("{output_basename}.*");
    if let Ok(paths) = glob::glob(&pattern) {
        for entry in paths.flatten() {
            if entry.is_file() {
                eprintln!("Cleaning up partial file: {}", entry.display());
                let _ = std::fs::remove_file(&entry);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_url_http() {
        assert!(is_url("http://example.com"));
    }

    #[test]
    fn test_is_url_https() {
        assert!(is_url("https://youtube.com/watch?v=abc"));
    }

    #[test]
    fn test_is_url_not_url() {
        assert!(!is_url("/path/to/file.mp4"));
        assert!(!is_url("file.wav"));
        assert!(!is_url("ftp://example.com"));
        assert!(!is_url(""));
    }

    #[test]
    fn test_has_command_known() {
        // "which" itself should exist on any Unix system
        assert!(has_command("which"));
    }

    #[test]
    fn test_has_command_unknown() {
        assert!(!has_command("nonexistent_command_that_does_not_exist_12345"));
    }

    #[test]
    fn test_build_ytdlp_args_basic() {
        let args = build_ytdlp_args("https://youtube.com/watch?v=abc", "out", false, false);
        assert_eq!(
            args,
            vec![
                "-x",
                "--audio-format",
                "wav",
                "--audio-quality",
                "0",
                "--output",
                "out.%(ext)s",
                "https://youtube.com/watch?v=abc",
            ]
        );
    }

    #[test]
    fn test_build_ytdlp_args_with_aria2c() {
        let args = build_ytdlp_args("https://example.com", "out", true, false);
        assert!(args.contains(&"--downloader".to_string()));
        assert!(args.contains(&"aria2c".to_string()));
        assert!(args.contains(&"--audio-format".to_string()));
        assert!(args.contains(&"wav".to_string()));
        assert!(args.contains(&"--audio-quality".to_string()));
        assert!(args.contains(&"0".to_string()));
    }

    #[test]
    fn test_build_ytdlp_args_with_brave_cookies() {
        let args = build_ytdlp_args("https://example.com", "out", false, true);
        assert!(args.contains(&"--cookies-from-browser".to_string()));
        assert!(args.contains(&"brave".to_string()));
    }

    #[test]
    fn test_build_ytdlp_args_full() {
        let args = build_ytdlp_args("https://example.com", "out", true, true);
        assert!(args.contains(&"--downloader".to_string()));
        assert!(args.contains(&"aria2c".to_string()));
        assert!(args.contains(&"--cookies-from-browser".to_string()));
        assert!(args.contains(&"brave".to_string()));
        assert!(args.contains(&"--audio-format".to_string()));
        assert!(args.contains(&"wav".to_string()));
    }

    #[test]
    fn test_build_ytdlp_args_oauth() {
        let args = build_ytdlp_args_oauth("https://example.com", "out");
        assert!(args.contains(&"--username".to_string()));
        assert!(args.contains(&"oauth".to_string()));
        // OAuth retry should NOT have aria2c or cookies
        assert!(!args.contains(&"--downloader".to_string()));
        assert!(!args.contains(&"--cookies-from-browser".to_string()));
        assert!(args.contains(&"--audio-format".to_string()));
        assert!(args.contains(&"wav".to_string()));
    }

    #[test]
    fn test_make_output_basename() {
        let name = make_output_basename();
        assert!(
            name.starts_with("downloaded_audio_"),
            "basename should start with 'downloaded_audio_', got: {name}"
        );
        // The numeric suffix should be a valid unix timestamp
        let suffix = name.strip_prefix("downloaded_audio_").unwrap();
        let ts: u64 = suffix.parse().expect("suffix should be numeric");
        assert!(ts > 1_000_000_000, "timestamp should be a reasonable unix epoch");
    }

    #[test]
    fn test_find_downloaded_wav_no_file() {
        let result = find_downloaded_wav("nonexistent_file_xyz_12345");
        assert!(result.is_err());
        assert!(
            result.unwrap_err().contains("not found"),
            "should report file not found"
        );
    }

    #[test]
    fn test_find_downloaded_wav_with_wav_file() {
        let dir = tempfile::tempdir().unwrap();
        let basename = format!("{}/test_dl_audio_wav", dir.path().display());
        let wav_path = dir.path().join("test_dl_audio_wav.wav");
        std::fs::write(&wav_path, b"fake wav content").unwrap();

        let result = find_downloaded_wav(&basename);
        assert!(result.is_ok(), "expected ok, got: {:?}", result.err());
        let found = result.unwrap();
        assert_eq!(found.extension().and_then(|e| e.to_str()), Some("wav"));
    }

    #[test]
    fn test_find_downloaded_wav_non_wav_extension() {
        let dir = tempfile::tempdir().unwrap();
        let basename = format!("{}/test_dl_audio_mp4", dir.path().display());
        let mp4_path = dir.path().join("test_dl_audio_mp4.mp4");
        std::fs::write(&mp4_path, b"fake mp4 content").unwrap();

        let result = find_downloaded_wav(&basename);
        assert!(result.is_err());
        let err = result.unwrap_err();
        assert!(
            err.contains("Expected WAV") || err.contains("not found"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn test_cleanup_partial_files() {
        let dir = tempfile::tempdir().unwrap();
        let basename = format!("{}/test_cleanup_partial", dir.path().display());
        let file1 = dir.path().join("test_cleanup_partial.wav");
        let file2 = dir.path().join("test_cleanup_partial.part");
        std::fs::write(&file1, b"data").unwrap();
        std::fs::write(&file2, b"data").unwrap();

        cleanup_partial_files(&basename);

        assert!(!file1.exists(), "partial file should be cleaned up");
        assert!(!file2.exists(), "partial file should be cleaned up");
    }

    #[test]
    fn test_cleanup_partial_files_no_match() {
        // Should not panic when no files match
        cleanup_partial_files("nonexistent_cleanup_pattern_99999");
    }
}
