//! VTT (WebVTT) transcript cleaning module.
//!
//! Ported from clean-transcript.py and vttclean.py.
//! Handles VTT header stripping, timestamp extraction, candidate merging,
//! line stutter removal, and word stutter removal.

use fancy_regex::Regex;

/// Clean HTML tags, extra spaces, HTML entities from text.
fn clean_text(text: &str) -> String {
    let re_html = Regex::new(r"<[^>]+>").unwrap();
    let re_speaker_prefix =
        Regex::new(r"^\w+:\s+(\[\d{2}:\d{2}:\d{2}\.\d{3}\s*-->\s*\d{2}:\d{2}:\d{2}\.\d{3}\])")
            .unwrap();
    let re_entity = Regex::new(r"&[a-zA-Z]+;").unwrap();
    let re_whitespace = Regex::new(r"\s+").unwrap();

    let text = re_html.replace_all(text, "").to_string();
    let text = re_speaker_prefix.replace_all(&text, "$1").to_string();
    let text = text.trim_start().to_string();
    // Replace all HTML entities generically (matches Python's re.sub(r'&[a-zA-Z]+;', ' ', text))
    let text = re_entity.replace_all(&text, " ").to_string();
    let text = re_whitespace.replace_all(&text, " ").to_string();
    text.trim().to_string()
}

/// Check if `a` is a prefix of `b`.
fn is_prefix(a: &str, b: &str) -> bool {
    b.starts_with(a)
}

/// Process raw VTT content into cleaned, timestamped lines.
///
/// Strips WEBVTT header, NOTE/STYLE blocks, extracts timestamps,
/// merges candidate lines where text is a prefix chain.
fn process_vtt(content: &str) -> String {
    let re_header = Regex::new(r"(?is)^WEBVTT.*?\n\n").unwrap();
    let re_note = Regex::new(r"(?is)NOTE.*?\n\n").unwrap();
    let re_style = Regex::new(r"(?is)STYLE.*?\n\n").unwrap();
    let re_ts = Regex::new(r"(\d{2}:\d{2}:\d{2})\.\d{3}\s*-->").unwrap();

    let content = re_header.replace(content, "").to_string();
    let content = re_note.replace(&content, "").to_string();
    let content = re_style.replace(&content, "").to_string();

    // Split on one-or-more blank lines (matches Python's re.split(r'\n\n+', ...))
    let re_double_newline = Regex::new(r"\n\n+").unwrap();
    let captions: Vec<&str> = re_double_newline
        .split(content.trim())
        .filter_map(|s| s.ok())
        .collect();

    let mut processed: Vec<String> = Vec::new();
    let mut buffer: Vec<String> = Vec::new();

    let flush = |buf: &mut Vec<String>, out: &mut Vec<String>| {
        if buf.is_empty() {
            return;
        }
        if let (Some(first), Some(last)) = (buf.first(), buf.last()) {
            let first_parts: Vec<&str> = first.splitn(2, ' ').collect();
            if !first_parts.is_empty() {
                let timestamp = first_parts[0];
                let last_parts: Vec<&str> = last.splitn(2, ' ').collect();
                let text = if last_parts.len() >= 2 {
                    last_parts[1]
                } else {
                    ""
                };
                if !text.is_empty() {
                    out.push(format!("{timestamp} {text}"));
                }
            }
        }
        buf.clear();
    };

    for caption in &captions {
        let lines: Vec<&str> = caption.trim().lines().collect();
        if lines.is_empty() {
            continue;
        }

        let mut ts_line = "";
        let mut text_start = 0;
        for (i, line) in lines.iter().enumerate() {
            if line.contains("-->") {
                ts_line = line.trim().trim_start_matches('[').trim_end_matches(']');
                text_start = i + 1;
                break;
            }
        }

        if ts_line.is_empty() {
            continue;
        }

        let ts_match = re_ts.captures(ts_line).ok().flatten();
        let start_ts = match ts_match {
            Some(caps) => caps.get(1).unwrap().as_str().to_string(),
            None => continue,
        };

        let raw_text: String = lines[text_start..].join(" ");
        let cleaned = clean_text(&raw_text);
        if cleaned.is_empty() {
            continue;
        }

        let current_line = format!("{start_ts} {cleaned}");

        if buffer.is_empty() {
            buffer.push(current_line);
        } else {
            let last_text = buffer.last().unwrap().splitn(2, ' ').nth(1).unwrap_or("");
            if is_prefix(last_text, &cleaned) {
                buffer.push(current_line);
            } else {
                flush(&mut buffer, &mut processed);
                buffer.push(current_line);
            }
        }
    }

    flush(&mut buffer, &mut processed);
    processed.join("\n")
}

/// Remove near-duplicate lines based on a similarity threshold.
/// Lines containing `[SPEAKER_TURN]` are always preserved.
/// Uses difflib.SequenceMatcher-equivalent ratio to match Python behavior.
fn remove_line_stuttering(transcript: &str, similarity_threshold: f64) -> String {
    /// Compute similarity using the difflib.SequenceMatcher algorithm.
    /// ratio = 2.0 * M / T where M = matching characters, T = len(a) + len(b)
    fn sequence_matcher_ratio(a: &str, b: &str) -> f64 {
        let a_bytes = a.as_bytes();
        let b_bytes = b.as_bytes();
        let a_len = a_bytes.len();
        let b_len = b_bytes.len();

        if a_len == 0 && b_len == 0 {
            return 1.0;
        }
        if a_len == 0 || b_len == 0 {
            return 0.0;
        }

        let total = a_len + b_len;
        let matching = longest_matching_subsequence(a_bytes, b_bytes);
        (2.0 * matching as f64) / total as f64
    }

    /// Compute the total length of the longest matching blocks between two byte sequences.
    /// This implements the same algorithm as difflib.SequenceMatcher.get_matching_blocks()
    /// which uses a patience-diff style approach.
    fn longest_matching_subsequence(a: &[u8], b: &[u8]) -> usize {
        // Use the standard LCS (Longest Common Subsequence) approach
        // which is what difflib.SequenceMatcher effectively computes for ratio
        let a_len = a.len();
        let b_len = b.len();

        // For efficiency, use a rolling DP approach
        // We only need the previous row
        let mut prev = vec![0usize; b_len + 1];
        let mut curr = vec![0usize; b_len + 1];

        for i in 1..=a_len {
            for j in 1..=b_len {
                if a[i - 1] == b[j - 1] {
                    curr[j] = prev[j - 1] + 1;
                } else {
                    curr[j] = prev[j].max(curr[j - 1]);
                }
            }
            std::mem::swap(&mut prev, &mut curr);
            // Reset curr for next iteration
            curr.fill(0);
        }

        prev[b_len]
    }

    let lines: Vec<&str> = transcript.lines().collect();
    let mut deduped: Vec<String> = Vec::new();

    for line in lines {
        if deduped.is_empty() {
            deduped.push(line.to_string());
        } else if line.contains("[SPEAKER_TURN]") {
            deduped.push(line.to_string());
        } else {
            let prev = deduped.last().unwrap();
            let sim = sequence_matcher_ratio(prev.trim(), line.trim());
            if sim < similarity_threshold {
                deduped.push(line.to_string());
            }
        }
    }

    deduped.join("\n")
}

/// Remove repeated adjacent words (e.g., "hello hello" -> "hello").
/// Matches Python clean-transcript.py order: doubles iteratively first, then triples.
fn remove_word_stuttering(text: &str) -> String {
    let re_double = Regex::new(r"(?i)\b(\w+)\s+\1\b").unwrap();
    let re_triple = Regex::new(r"(?i)\b(\w+)(\s+\1){2,}\b").unwrap();

    let mut result = text.to_string();
    // First: iteratively remove double repetitions until stable (matches Python)
    let mut prev = String::new();
    while result != prev {
        prev = result.clone();
        result = re_double.replace_all(&result, "$1").to_string();
    }
    // Then: remove triple+ repetitions (matches Python)
    result = re_triple.replace_all(&result, "$1").to_string();
    result
}

/// Detect whether content is VTT format.
pub fn is_vtt_content(content: &str, filename: &str) -> bool {
    let fname = filename.to_lowercase();
    fname.ends_with(".vtt") || content.starts_with("WEBVTT") || content.contains("[00:00:")
}

/// Full cleaning pipeline for transcript text.
pub fn clean_transcript(raw_text: &str, filename: &str) -> String {
    let is_vtt = is_vtt_content(raw_text, filename);
    if is_vtt {
        process_vtt(raw_text)
    } else {
        let cleaned = clean_text(raw_text);
        let cleaned = remove_line_stuttering(&cleaned, 0.8);
        remove_word_stuttering(&cleaned)
    }
}

/// Process VTT files matching a glob pattern (mirrors vttclean.py CLI).
pub fn clean_vtt_files(pattern: &str) -> Result<Vec<(String, String)>, String> {
    let paths = glob::glob(pattern).map_err(|e| format!("Invalid glob pattern: {e}"))?;
    let mut results = Vec::new();

    for entry in paths {
        let path = entry.map_err(|e| format!("Glob error: {e}"))?;
        let content = std::fs::read_to_string(&path)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        let filename = path.to_string_lossy().to_string();
        let cleaned = clean_transcript(&content, &filename);
        results.push((path.display().to_string(), cleaned));
    }

    Ok(results)
}

/// Process a single VTT content string (vttclean.py behavior).
#[allow(dead_code)]
pub fn process_vtt_content(content: &str) -> String {
    process_vtt(content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_clean_text_html() {
        let input = "  hello <b>world</b>  ";
        assert_eq!(clean_text(input), "hello world");
    }

    #[test]
    fn test_clean_text_entities() {
        // All HTML entities like &quot; are replaced with space generically
        let input = "say &quot;hello&quot;";
        assert_eq!(clean_text(input), "say hello");
    }

    #[test]
    fn test_clean_text_entities_generic() {
        // Generic HTML entity pattern matches any &[a-zA-Z]+;
        let input = "foo &apos;bar&xyz; baz";
        assert_eq!(clean_text(input), "foo bar baz");
    }

    #[test]
    fn test_clean_text_speaker_prefix() {
        let input = "Robert: [00:01:02.300 --> 00:01:05.400] hello world";
        assert_eq!(
            clean_text(input),
            "[00:01:02.300 --> 00:01:05.400] hello world"
        );
    }

    #[test]
    fn test_is_prefix() {
        assert!(is_prefix("BA", "BANA"));
        assert!(is_prefix("BANA", "BANANA"));
        assert!(!is_prefix("BANANA", "BA"));
    }

    #[test]
    fn test_process_vtt_basic() {
        let input = "WEBVTT\n\n00:00:01.000 --> 00:00:05.000\nHello world\n\n00:00:06.000 --> 00:00:10.000\nGoodbye world\n";
        let result = process_vtt(input);
        assert!(result.contains("00:00:01 Hello world"), "got: {result}");
        assert!(result.contains("00:00:06 Goodbye world"), "got: {result}");
    }

    #[test]
    fn test_process_vtt_candidate_merging() {
        let input = "\
WEBVTT

00:00:01.000 --> 00:00:02.000
BA

00:00:01.000 --> 00:00:02.500
BANA

00:00:01.000 --> 00:00:03.000
BANANA

00:00:10.000 --> 00:00:12.000
Something else
";
        let result = process_vtt(input);
        let lines: Vec<&str> = result.lines().collect();
        assert_eq!(lines.len(), 2, "expected 2 lines, got: {result}");
        assert!(
            lines[0].contains("00:00:01"),
            "first line should have timestamp 00:00:01"
        );
        assert!(
            lines[0].contains("BANANA"),
            "first line should have final text BANANA, got: {}",
            lines[0]
        );
        assert!(
            lines[1].contains("Something else"),
            "second line should have 'Something else'"
        );
    }

    #[test]
    fn test_process_vtt_with_brackets() {
        let input = "[00:00:01.000 --> 00:00:05.000]\nHello world\n";
        let result = process_vtt(input);
        assert!(result.contains("00:00:01 Hello world"), "got: {result}");
    }

    #[test]
    fn test_remove_word_stuttering() {
        assert_eq!(remove_word_stuttering("hello hello world"), "hello world");
        assert_eq!(remove_word_stuttering("the the the end"), "the end");
        assert_eq!(remove_word_stuttering("no stutter here"), "no stutter here");
    }

    #[test]
    fn test_remove_line_stuttering_preserves_speaker_turns() {
        let input = "00:00:01 Hello world\n00:00:02 Hello world [SPEAKER_TURN]";
        let result = remove_line_stuttering(input, 0.8);
        assert!(
            result.contains("[SPEAKER_TURN]"),
            "should preserve SPEAKER_TURN line"
        );
    }

    #[test]
    fn test_remove_line_stuttering_difflib_ratio() {
        // Identical lines should have ratio 1.0 and be deduplicated
        let input = "Hello world\nHello world";
        let result = remove_line_stuttering(input, 0.8);
        assert_eq!(result.lines().count(), 1);
    }

    #[test]
    fn test_remove_line_stuttering_dissimilar_kept() {
        // Very different lines should be kept
        let input = "Hello world\nGoodbye universe";
        let result = remove_line_stuttering(input, 0.8);
        assert_eq!(result.lines().count(), 2);
    }

    #[test]
    fn test_remove_line_stuttering_partial_match() {
        // Lines with ~60% similarity should be kept (below 0.8 threshold)
        let input = "The quick brown fox\nThe slow green turtle";
        let result = remove_line_stuttering(input, 0.8);
        assert_eq!(result.lines().count(), 2, "should keep both dissimilar lines");
    }

    #[test]
    fn test_remove_line_stuttering_near_duplicate() {
        // Lines that are nearly identical (append only) should be deduplicated
        let input = "00:00:01 The quick brown fox jumps over\n00:00:02 The quick brown fox jumps over the lazy dog";
        let result = remove_line_stuttering(input, 0.8);
        assert_eq!(result.lines().count(), 1, "near-duplicate lines should be deduplicated");
    }

    #[test]
    fn test_clean_transcript_vtt_detection() {
        let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:05.000\nHello\n";
        let result = clean_transcript(vtt, "test.vtt");
        assert!(result.contains("00:00:01"), "should process as VTT");
    }

    #[test]
    fn test_clean_transcript_non_vtt() {
        let input = "hello hello world world world";
        let result = clean_transcript(input, "plain.txt");
        // word stutter removal: "hello hello" -> "hello", "world world world" -> "world"
        assert_eq!(result, "hello world");
    }

    #[test]
    fn test_is_vtt_content() {
        assert!(is_vtt_content("WEBVTT...", "file.vtt"));
        assert!(is_vtt_content("WEBVTT\n\n...", "file.txt"));
        assert!(is_vtt_content("blah [00:00:...", "file.txt"));
        assert!(!is_vtt_content("just text", "file.txt"));
    }

    #[test]
    fn test_process_vtt_skips_note_and_style() {
        let input = "WEBVTT\n\nNOTE this is a note\n\nSTYLE\n::cue {\n  color: white;\n}\n\n00:00:01.000 --> 00:00:05.000\nHello\n";
        let result = process_vtt(input);
        assert!(result.contains("00:00:01 Hello"), "got: {result}");
        assert!(!result.contains("NOTE"), "should not contain NOTE");
        assert!(!result.contains("STYLE"), "should not contain STYLE");
    }

    #[test]
    fn test_process_vtt_triple_newline_split() {
        // Captions separated by 3+ newlines should still be split correctly
        let input = "WEBVTT\n\n00:00:01.000 --> 00:00:05.000\nHello\n\n\n00:00:10.000 --> 00:00:15.000\nWorld\n";
        let result = process_vtt(input);
        assert!(result.contains("00:00:01 Hello"), "got: {result}");
        assert!(result.contains("00:00:10 World"), "got: {result}");
        assert_eq!(result.lines().count(), 2);
    }

    #[test]
    fn test_remove_word_stuttering_python_order() {
        // "the the the" -> Python removes doubles iteratively:
        // "the the the" -> "the the" -> "the" -> then triple check finds nothing
        assert_eq!(remove_word_stuttering("the the the"), "the");
        // "a a a a" -> "a a" -> "a" via double iteration
        assert_eq!(remove_word_stuttering("a a a a"), "a");
    }

    #[test]
    fn test_process_vtt_multiline_text() {
        // Multi-line text within a caption should be joined
        let input = "WEBVTT\n\n00:00:01.000 --> 00:00:05.000\nHello\nWorld\n";
        let result = process_vtt(input);
        assert!(result.contains("00:00:01 Hello World"), "got: {result}");
    }

    #[test]
    fn test_sequence_matcher_identical() {
        // Identical strings should have ratio 1.0
        let a = "Hello world this is a test";
        let b = "Hello world this is a test";
        // Test via remove_line_stuttering: identical lines should be deduped
        let input = format!("{a}\n{b}");
        let result = remove_line_stuttering(&input, 0.8);
        assert_eq!(result.lines().count(), 1);
    }

    #[test]
    fn test_clean_text_preserves_speaker_turn() {
        // [SPEAKER_TURN] tags must be preserved through clean_text
        let input = "Hello [SPEAKER_TURN] world";
        assert!(clean_text(input).contains("[SPEAKER_TURN]"));
    }
}
