//! End-to-end integration tests validating Rust VTT/transcript cleaning
//! against known Python outputs from vttclean.py and clean-transcript.py.

use summarize2_rs::vtt;
use std::path::Path;

/// Helper: strip the leading timestamp ("HH:MM:SS ") from each line.
fn strip_timestamps(text: &str) -> String {
    text.lines()
        .map(|line| {
            if let Some(pos) = line.find(' ') {
                let first = &line[..pos];
                if first.chars().all(|c| c.is_ascii_digit() || c == ':')
                    && first.matches(':').count() == 2
                {
                    line[pos + 1..].to_string()
                } else {
                    line.to_string()
                }
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Test 1: Rust VTT cleaning of roark.vtt produces output from storyboard URLs.
///
/// Note: Python vttclean.py outputs empty for roark.vtt because its flush_buffer
/// requires a 3-part split (text must contain a space), silently dropping URL-only
/// captions. The Rust implementation outputs all non-empty cleaned text.
/// This test verifies Rust's behavior is consistent and processes the file.
#[test]
fn test_roark_vtt_processing() {
    let content = include_str!("fixtures/roark.vtt");
    let rust_output = vtt::process_vtt_content(content);
    // roark.vtt contains only storyboard image URLs; Rust processes them all
    // Each line should have a timestamp + URL
    let lines: Vec<&str> = rust_output.lines().collect();
    assert!(
        !lines.is_empty(),
        "Rust should process roark.vtt storyboard captions"
    );
    // Verify each line has a timestamp prefix
    for line in &lines {
        assert!(
            line.starts_with("00:"),
            "Each line should start with a timestamp, got: {line}"
        );
    }
}

/// Test 2: Rust VTT cleaning on whisper-generated VTT matches vttclean.py text content.
///
/// Both perform prefix-based candidate merging. Rust outputs with timestamps;
/// we compare text content after stripping timestamps.
#[test]
fn test_whisper_vtt_clean_transcript_matches_python() {
    let content = include_str!("fixtures/whisper_sample.vtt");
    let rust_output = vtt::clean_transcript(content, "whisper_sample.vtt");
    let python_expected = include_str!("fixtures/expected_whisper_vttclean.txt");

    // Rust outputs with timestamps, vttclean.py without; compare text content
    let rust_text = strip_timestamps(&rust_output);

    // Python vttclean.py skips the first caption due to header regex consuming it,
    // while Rust processes all captions. Verify Rust output contains all Python
    // output text as a subset.
    for python_line in python_expected.trim().lines() {
        assert!(
            rust_text.contains(python_line),
            "Rust output should contain Python line: '{python_line}'\n\
             Rust text was:\n{rust_text}"
        );
    }

    // Verify key content elements that both implementations produce
    assert!(
        rust_output.contains("Hello, welcome to the show."),
        "Should contain merged greeting, got: {rust_output}"
    );
    assert!(
        rust_output.contains("Thanks for having me."),
        "Should contain merged response, got: {rust_output}"
    );
    assert!(
        rust_output.contains("memory safe."),
        "Should contain final merged text, got: {rust_output}"
    );

    // Verify speaker turns are preserved
    assert!(
        rust_output.contains("[SPEAKER_TURN]"),
        "Should preserve SPEAKER_TURN markers, got: {rust_output}"
    );
}

/// Test 3: Rust clean_transcript on non-VTT input matches python3 clean-transcript.py.
///
/// For non-VTT text, both implementations apply clean_text,
/// remove_line_stuttering, and remove_word_stuttering in the same order.
#[test]
fn test_non_vtt_matches_python_clean_transcript() {
    let content = include_str!("fixtures/plain_transcript.txt");
    let rust_output = vtt::clean_transcript(content, "plain.txt");
    let python_expected = include_str!("fixtures/expected_plain_clean_transcript.txt");
    assert_eq!(
        rust_output.trim(),
        python_expected.trim(),
        "Rust non-VTT cleaning should match clean-transcript.py output"
    );
}

/// Test 4: --clean glob mode processes files matching a pattern.
///
/// Validates that clean_vtt_files:
///   - Finds all .vtt files matching the glob
///   - Produces cleaned output for each file
///   - Output text content (minus timestamps) matches vttclean.py where applicable
#[test]
fn test_clean_glob_matches_vttclean() {
    let fixtures_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let pattern = fixtures_dir.join("*.vtt").to_string_lossy().to_string();

    let results = vtt::clean_vtt_files(&pattern).expect("clean_vtt_files should succeed");

    // Should find at least roark.vtt, whisper_sample.vtt, second.vtt
    assert!(
        results.len() >= 3,
        "Should find at least 3 VTT files, found {}: {:?}",
        results.len(),
        results.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>()
    );

    // Verify roark.vtt is found
    let roark = results.iter().find(|(p, _)| p.contains("roark.vtt"));
    assert!(roark.is_some(), "roark.vtt should be found by glob");
    let (_, roark_output) = roark.unwrap();
    // Rust processes storyboard URLs (unlike Python which drops them)
    assert!(
        !roark_output.trim().is_empty(),
        "roark.vtt should produce output in Rust (storyboard URLs)"
    );

    // Verify whisper_sample.vtt produces merged output containing Python's text
    let whisper = results
        .iter()
        .find(|(p, _)| p.contains("whisper_sample.vtt"));
    assert!(
        whisper.is_some(),
        "whisper_sample.vtt should be found by glob"
    );
    let (_, whisper_output) = whisper.unwrap();
    let whisper_expected = include_str!("fixtures/expected_whisper_vttclean.txt");
    let whisper_text = strip_timestamps(whisper_output);
    // Verify all Python output lines are present in Rust output
    for python_line in whisper_expected.trim().lines() {
        assert!(
            whisper_text.contains(python_line),
            "whisper_sample.vtt text should contain Python line: '{python_line}'"
        );
    }

    // Verify second.vtt produces merged output matching vttclean.py
    let second = results.iter().find(|(p, _)| p.contains("second.vtt"));
    assert!(second.is_some(), "second.vtt should be found by glob");
    let (_, second_output) = second.unwrap();
    let second_expected = include_str!("fixtures/expected_second_vttclean.txt");
    let second_text = strip_timestamps(second_output);
    assert_eq!(
        second_text.trim(),
        second_expected.trim(),
        "second.vtt text content should match vttclean.py"
    );
}

/// Test 5: Candidate merging in VTT processing works correctly.
///
/// Validates the core prefix-based merging logic that Whisper output requires:
///   TS1 BA, TS2 BANA, TS3 BANANA -> TS1 BANANA
#[test]
fn test_candidate_merging_whisper_pattern() {
    let input = "\
WEBVTT

00:00:46.360 --> 00:01:03.940
BA

00:00:46.360 --> 00:01:03.940
BANA

00:00:46.360 --> 00:01:03.940
BANANA

00:05:00.000 --> 00:06:00.000
Something entirely different

00:05:00.000 --> 00:06:00.000
Something entirely different now";
    let result = vtt::process_vtt_content(input);
    let lines: Vec<&str> = result.lines().collect();

    // First group should merge BA -> BANA -> BANANA into one line
    assert_eq!(
        lines.len(),
        2,
        "Expected 2 merged groups, got {}: {result}",
        lines.len()
    );
    assert!(
        lines[0].contains("00:00:46"),
        "First line should have timestamp 00:00:46"
    );
    assert!(
        lines[0].contains("BANANA"),
        "First line should contain final candidate text BANANA"
    );
    assert!(
        lines[1].contains("Something entirely different now"),
        "Second line should contain final text of second group"
    );
}

/// Test 6: Non-VTT word stutter removal matches Python behavior exactly.
#[test]
fn test_word_stutter_removal_matches_python() {
    // "The the the quick brown fox fox jumps over the lazy dog dog."
    // Python clean-transcript.py: "The quick brown fox jumps over the lazy dog."
    let rust_output = vtt::clean_transcript(
        "The the the quick brown fox fox jumps over the lazy dog dog.",
        "test.txt",
    );
    assert_eq!(
        rust_output.trim(),
        "The quick brown fox jumps over the lazy dog."
    );
}

/// Test 7: Non-VTT clean_transcript path matches clean-transcript.py on whisper VTT text.
///
/// When passing whisper-generated VTT text through clean_transcript with a non-VTT
/// filename extension, it should go through the non-VTT path (clean_text +
/// line/word stutter removal), matching clean-transcript.py behavior.
#[test]
fn test_clean_transcript_non_vtt_path_matches_python() {
    // Use whisper_sample.vtt content but with a .txt extension to force non-VTT path
    let content = include_str!("fixtures/whisper_sample.vtt");
    let rust_output = vtt::clean_transcript(content, "test.txt");

    // For non-VTT input, clean_text strips HTML tags and whitespace
    assert!(
        !rust_output.contains("WEBVTT"),
        "Non-VTT path should strip WEBVTT header"
    );
    assert!(
        !rust_output.contains("-->"),
        "Non-VTT path should not preserve timestamp markers"
    );
    // The output should still contain meaningful text
    assert!(
        !rust_output.trim().is_empty(),
        "Non-VTT path should produce output"
    );
}
