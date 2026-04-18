//! Whisper-cli invocation and speaker-turn injection module.
//!
//! Handles running whisper-cli with diarization flags (-tdrz), capturing its
//! stdout/stderr to parse SPEAKER_TURN timestamps, and injecting those markers
//! into the generated VTT file at matching timestamp positions.

use regex::Regex;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process;

use crate::deps;
use crate::platform::Platform;

/// Run whisper-cli with the appropriate flags, capture output, and return the log text.
///
/// Invokes whisper-cli with `-m`, `-of`, `-tdrz`, `-ovtt` flags.
/// Captures both stdout and stderr into a single string for later parsing.
/// Returns the captured output on success, or an error message on failure.
pub fn run_whisper_cli(
    platform: &Platform,
    model_path: &str,
    output_base: &str,
    wav_file: &str,
) -> Result<String, String> {
    let whisper_cli = deps::resolve_whisper_cli(platform)
        .map_err(|e| format!("No working whisper-cli is available. {e}"))?;

    eprintln!("Running Whisper transcription...");
    eprintln!("Using whisper-cli: {}", whisper_cli.path);
    eprintln!("Using model: {model_path}");
    eprintln!(
        "Command: {} -m \"{}\" -of \"{}\" -tdrz -ovtt \"{}\"",
        whisper_cli.path, model_path, output_base, wav_file
    );
    eprintln!("This may take a while depending on the length of the audio...");

    let mut command = process::Command::new(&whisper_cli.path);
    if let Some(path) = &whisper_cli.dyld_library_path {
        command.env("DYLD_LIBRARY_PATH", path);
    }
    let output = command
        .args([
            "-m",
            model_path,
            "-of",
            output_base,
            "-tdrz",
            "-ovtt",
            wav_file,
        ])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| format!("Error running whisper-cli: {e}. Make sure whisper-cli is installed and launchable."))?;

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let combined_log = format!("{stdout}{stderr}");

    if !output.status.success() {
        return Err(format!(
            "whisper-cli transcription failed.\nLog output:\n{combined_log}"
        ));
    }

    Ok(combined_log)
}

/// Parse SPEAKER_TURN timestamps from whisper-cli log output.
///
/// Looks for lines containing `[SPEAKER_TURN]` and extracts the start timestamp
/// from patterns like `[00:01:23.456 --> ...]`.
/// Returns a vector of timestamp strings like `"00:01:23.456"`.
pub fn parse_speaker_turn_timestamps(log_content: &str) -> Vec<String> {
    let re_turn = Regex::new(r"\[SPEAKER_TURN\]").unwrap();
    let re_ts = Regex::new(r"\[(\d{2}:\d{2}:\d{2}\.\d{3})\s*-->").unwrap();

    let mut timestamps = Vec::new();
    for line in log_content.lines() {
        if re_turn.is_match(line) {
            if let Some(caps) = re_ts.captures(line) {
                timestamps.push(caps[1].to_string());
            }
        }
    }
    timestamps
}

/// Inject [SPEAKER_TURN] markers into VTT content at matching timestamp positions.
///
/// For each timestamp in `speaker_turns`, finds the corresponding timestamp line
/// in the VTT and appends ` [SPEAKER_TURN]` to the next non-empty text line.
/// Returns the modified VTT content.
pub fn inject_speaker_turns(vtt_content: &str, speaker_turns: &[String]) -> String {
    if speaker_turns.is_empty() {
        return vtt_content.to_string();
    }

    let re_ts_line = Regex::new(r"^(\d{2}:\d{2}:\d{2}\.\d{3})\s*-->").unwrap();

    let lines: Vec<String> = vtt_content.lines().map(|l| l.to_string()).collect();
    let mut output_lines: Vec<String> = Vec::new();

    let mut i = 0;
    while i < lines.len() {
        let line = &lines[i];

        // Check if this is a timestamp line
        if let Some(caps) = re_ts_line.captures(line) {
            let start_time = caps[1].to_string();

            // Add the timestamp line to output
            output_lines.push(line.clone());

            // If this timestamp has a speaker turn, inject marker into the next text line
            if speaker_turns.contains(&start_time) {
                // Find the next non-empty line (the text line)
                let mut j = i + 1;
                while j < lines.len() && lines[j].trim().is_empty() {
                    output_lines.push(lines[j].clone());
                    j += 1;
                }
                if j < lines.len() {
                    let text = lines[j].trim();
                    if !text.is_empty() {
                        output_lines.push(format!("{} [SPEAKER_TURN]", lines[j]));
                        i = j + 1;
                        continue;
                    }
                }
            }
        } else {
            output_lines.push(line.clone());
        }

        i += 1;
    }

    output_lines.join("\n")
}

/// Full pipeline: run whisper-cli, parse speaker turns, inject into VTT, write back.
///
/// Returns `Ok(())` on success, or an error message on failure.
/// The VTT file at `vtt_path` is modified in-place with speaker turn markers injected.
pub fn run_whisper_with_speaker_turns(
    platform: &Platform,
    model_path: &str,
    output_base: &str,
    wav_file: &str,
    vtt_path: &str,
) -> Result<String, String> {
    // Step 1: Run whisper-cli and capture output
    let log_content = run_whisper_cli(platform, model_path, output_base, wav_file)?;

    // Check VTT file was created
    if !Path::new(vtt_path).exists() {
        return Err(format!(
            "Whisper ran but output file '{}' not created.",
            vtt_path
        ));
    }

    eprintln!("Whisper transcription finished.");

    // Step 2: Parse SPEAKER_TURN timestamps from log
    let speaker_turns = parse_speaker_turn_timestamps(&log_content);

    if !speaker_turns.is_empty() {
        eprintln!(
            "Injecting {} [SPEAKER_TURN] markers from console output into VTT...",
            speaker_turns.len()
        );

        // Step 3: Read the VTT, inject markers, write back
        let vtt_content = fs::read_to_string(vtt_path)
            .map_err(|e| format!("Error reading VTT file '{}': {e}", vtt_path))?;

        let modified_vtt = inject_speaker_turns(&vtt_content, &speaker_turns);

        let mut file = fs::File::create(vtt_path)
            .map_err(|e| format!("Error writing modified VTT '{}': {e}", vtt_path))?;
        file.write_all(modified_vtt.as_bytes())
            .map_err(|e| format!("Error writing modified VTT '{}': {e}", vtt_path))?;

        eprintln!("Speaker turn markers injected.");
    } else {
        eprintln!("No [SPEAKER_TURN] markers found in whisper-cli output.");
    }

    Ok(log_content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn test_parse_speaker_turn_timestamps_empty() {
        let log = "Some random log output\nNo speaker turns here";
        let result = parse_speaker_turn_timestamps(log);
        assert!(result.is_empty());
    }

    #[test]
    fn test_parse_speaker_turn_timestamps_single() {
        let log = "[00:01:23.456 --> 00:01:25.789]  [SPEAKER_TURN]  Hello world";
        let result = parse_speaker_turn_timestamps(log);
        assert_eq!(result, vec!["00:01:23.456"]);
    }

    #[test]
    fn test_parse_speaker_turn_timestamps_multiple() {
        let log = "\
[00:00:01.000 --> 00:00:05.000]  [SPEAKER_TURN]  First speaker
[00:00:06.000 --> 00:00:10.000]  Still first speaker
[00:00:11.000 --> 00:00:15.000]  [SPEAKER_TURN]  Second speaker";
        let result = parse_speaker_turn_timestamps(log);
        assert_eq!(result, vec!["00:00:01.000", "00:00:11.000"]);
    }

    #[test]
    fn test_parse_speaker_turn_timestamps_no_bracket_timestamp() {
        // SPEAKER_TURN present but no matching timestamp pattern
        let log = "SPEAKER_TURN without proper timestamp";
        let result = parse_speaker_turn_timestamps(log);
        assert!(result.is_empty());
    }

    #[test]
    fn test_inject_speaker_turns_no_turns() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:05.000\nHello world\n";
        let result = inject_speaker_turns(vtt, &[]);
        assert_eq!(result, vtt);
    }

    #[test]
    fn test_inject_speaker_turns_single_match() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:05.000\nHello world\n";
        let turns = vec!["00:00:01.000".to_string()];
        let result = inject_speaker_turns(vtt, &turns);
        assert!(
            result.contains("Hello world [SPEAKER_TURN]"),
            "Expected [SPEAKER_TURN] marker in output, got: {result}"
        );
    }

    #[test]
    fn test_inject_speaker_turns_no_matching_timestamp() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:05.000\nHello world\n";
        let turns = vec!["00:00:99.999".to_string()];
        let result = inject_speaker_turns(vtt, &turns);
        assert!(
            !result.contains("[SPEAKER_TURN]"),
            "Should not inject marker when no matching timestamp, got: {result}"
        );
    }

    #[test]
    fn test_inject_speaker_turns_multiple_matches() {
        let vtt = "\
WEBVTT

00:00:01.000 --> 00:00:05.000
Hello from speaker 1

00:00:06.000 --> 00:00:10.000
Still speaker 1

00:00:11.000 --> 00:00:15.000
Hello from speaker 2
";
        let turns = vec!["00:00:01.000".to_string(), "00:00:11.000".to_string()];
        let result = inject_speaker_turns(vtt, &turns);

        // First speaker turn should be on first text line
        assert!(
            result.contains("Hello from speaker 1 [SPEAKER_TURN]"),
            "First speaker turn missing, got: {result}"
        );
        // Second text line should NOT have a marker
        assert!(
            !result.contains("Still speaker 1 [SPEAKER_TURN]"),
            "Second line should not have marker, got: {result}"
        );
        // Third speaker turn should be on third text line
        assert!(
            result.contains("Hello from speaker 2 [SPEAKER_TURN]"),
            "Third speaker turn missing, got: {result}"
        );
    }

    #[test]
    fn test_inject_speaker_turns_preserves_structure() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:05.000\nHello\n\n00:00:10.000 --> 00:00:15.000\nWorld\n";
        let turns = vec!["00:00:01.000".to_string()];
        let result = inject_speaker_turns(vtt, &turns);

        // Should preserve WEBVTT header
        assert!(result.starts_with("WEBVTT"));
        // Should preserve timestamp lines
        assert!(result.contains("00:00:01.000 --> 00:00:05.000"));
        assert!(result.contains("00:00:10.000 --> 00:00:15.000"));
        // Should preserve non-matching text line unchanged
        assert!(result.contains("World"));
        assert!(!result.contains("World [SPEAKER_TURN]"));
    }

    #[test]
    fn test_inject_speaker_turns_empty_vtt() {
        let vtt = "WEBVTT\n";
        let turns = vec!["00:00:01.000".to_string()];
        let result = inject_speaker_turns(vtt, &turns);
        // join("\n") on split lines will normalize trailing newlines
        assert!(result.starts_with("WEBVTT"), "got: {result}");
        assert!(!result.contains("[SPEAKER_TURN]"), "got: {result}");
    }

    #[test]
    fn test_inject_speaker_turns_with_blank_lines_after_timestamp() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:05.000\n\n\nHello world\n";
        let turns = vec!["00:00:01.000".to_string()];
        let result = inject_speaker_turns(vtt, &turns);
        assert!(
            result.contains("Hello world [SPEAKER_TURN]"),
            "Should inject marker after blank lines, got: {result}"
        );
    }

    #[test]
    fn test_run_whisper_with_speaker_turns_integration() {
        let dir = tempfile::tempdir().unwrap();
        let dir_path = dir.path().to_string_lossy().to_string();

        // Create a fake VTT file (simulating what whisper-cli would produce)
        let vtt_path = format!("{dir_path}/test_output.vtt");
        let vtt_content = "\
WEBVTT

00:00:01.000 --> 00:00:05.000
Hello from speaker 1

00:00:06.000 --> 00:00:10.000
Still speaker 1

00:00:11.000 --> 00:00:15.000
Hello from speaker 2
";
        fs::write(&vtt_path, vtt_content).unwrap();

        // Simulate the log output that whisper-cli would produce
        let log_content = "\
[00:00:01.000 --> 00:00:05.000]  [SPEAKER_TURN]  Hello from speaker 1
[00:00:06.000 --> 00:00:10.000]  Still speaker 1
[00:00:11.000 --> 00:00:15.000]  [SPEAKER_TURN]  Hello from speaker 2
";

        // Parse speaker turns from simulated log
        let speaker_turns = parse_speaker_turn_timestamps(log_content);
        assert_eq!(speaker_turns, vec!["00:00:01.000", "00:00:11.000"]);

        // Read VTT, inject, write back
        let vtt = fs::read_to_string(&vtt_path).unwrap();
        let modified = inject_speaker_turns(&vtt, &speaker_turns);
        fs::write(&vtt_path, &modified).unwrap();

        // Verify the result
        let result = fs::read_to_string(&vtt_path).unwrap();
        assert!(result.contains("Hello from speaker 1 [SPEAKER_TURN]"));
        assert!(!result.contains("Still speaker 1 [SPEAKER_TURN]"));
        assert!(result.contains("Hello from speaker 2 [SPEAKER_TURN]"));
    }

    #[test]
    fn test_parse_speaker_turn_from_whisper_cli_format() {
        // Test with realistic whisper-cli console output format
        let log = "\
whisper_model_load: loaded model
system_info: n_threads = 4
...
[00:00:00.000 --> 00:00:03.500]  Welcome to the show.
[00:00:03.500 --> 00:00:06.200]  [SPEAKER_TURN]  Thank you for having me.
[00:00:06.200 --> 00:00:09.800]  Let's get started.
[00:00:09.800 --> 00:00:13.100]  [SPEAKER_TURN]  Absolutely, I'm ready.
";
        let result = parse_speaker_turn_timestamps(log);
        assert_eq!(result, vec!["00:00:03.500", "00:00:09.800"]);
    }
}
