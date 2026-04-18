//! summarize2-rs: Audio transcription tool with VTT cleaning and platform-aware dependency management.
//!
//! Consolidates the functionality of summarize2 (bash), vttclean.py, and clean-transcript.py
//! into a single Rust binary.

mod deps;
mod download;
mod platform;
mod whisper;

use clap::Parser;
use std::process;
use summarize2_rs::vtt;

/// summarize2-rs: Transcribe audio or clean VTT transcripts.
///
/// Supports local media files, URLs (YouTube etc.), and VTT/transcript cleaning.
/// With -i, installs dependencies and downloads the whisper model, then exits.
#[derive(Parser, Debug)]
#[command(name = "summary", version, about)]
#[command(after_help = "Examples:
  summarize2-rs -i                          Install dependencies only
  summarize2-rs video.mp4                   Transcribe a local media file
  summarize2-rs https://youtube.com/...     Download and transcribe from URL
  summarize2-rs recording.vtt               Clean a VTT transcript file
  summarize2-rs --clean 'recordings/*.vtt'  Clean VTT files matching glob")]
struct Cli {
    /// Install dependencies only and exit.
    #[arg(short = 'i', long = "install-only")]
    install_only: bool,

    /// Clean VTT/transcript files matching a glob pattern instead of transcribing.
    #[arg(long = "clean")]
    clean_pattern: Option<String>,

    /// Input file path or URL.
    #[arg()]
    input: Option<String>,

    /// Limit audio processing to first N seconds.
    #[arg(long = "duration", env = "DURATION")]
    duration: Option<u64>,
}

fn main() {
    let cli = Cli::parse();
    let platform = platform::Platform::detect();

    eprintln!("Platform: {platform}");
    eprintln!("Using whisper.cpp build flags: {}", platform.whisper_build_flags());

    // Handle --clean mode for batch VTT cleaning
    if let Some(pattern) = &cli.clean_pattern {
        match vtt::clean_vtt_files(pattern) {
            Ok(results) => {
                if results.is_empty() {
                    eprintln!("No files matched pattern: {pattern}");
                    process::exit(1);
                }
                for (path, cleaned) in &results {
                    eprintln!("Cleaned: {path}");
                    println!("{cleaned}");
                }
            }
            Err(e) => {
                eprintln!("Error: {e}");
                process::exit(1);
            }
        }
        return;
    }

    // Install-only mode
    if cli.install_only {
        deps::check_and_install_dependencies(&platform);
        deps::download_model(&platform);
        eprintln!("Installation and setup complete (-i flag specified).");
        return;
    }

    // Require input argument for transcription or VTT cleaning
    let input = match &cli.input {
        Some(i) => i.clone(),
        None => {
            eprintln!("Usage: summarize2-rs [-i] [--clean PATTERN] [--duration SECS] <input_file_or_url>");
            eprintln!("  <input>              Path to local media file or URL");
            eprintln!("  -i                   Install dependencies only and exit");
            eprintln!("  --clean PATTERN      Clean VTT files matching glob pattern");
            eprintln!("  --duration SECS      Limit audio processing to first N seconds");
            process::exit(1);
        }
    };

    // Check dependencies before processing
    deps::check_and_install_dependencies(&platform);

    // Process based on input type
    let input_path = std::path::Path::new(&input);

    if download::is_url(&input) {
        eprintln!("Input is a URL. Downloading audio...");
        deps::download_model(&platform);

        let wav_path = download::download_audio_from_url(&input).unwrap_or_else(|e| {
            eprintln!("Error: {e}");
            process::exit(1);
        });

        // The downloaded file is already a WAV from yt-dlp; derive the output base name
        let wav_str = wav_path.to_string_lossy().to_string();
        let output_base = wav_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("downloaded_audio")
            .to_string();
        // Run whisper-cli on the downloaded WAV with speaker turn injection
        let transcript_file = format!("{output_base}.vtt");
        let model_path = format!("{}/models/ggml-small.en-tdrz.bin", platform.cache_dir());

        whisper::run_whisper_with_speaker_turns(
            &model_path,
            &output_base,
            &wav_str,
            &transcript_file,
        )
        .unwrap_or_else(|e| {
            eprintln!("Error: {e}");
            process::exit(1);
        });

        // Clean the transcript
        let cleaned_file = format!("{output_base}_cleaned.txt");
        eprintln!("Cleaning transcript ({transcript_file}) -> ({cleaned_file})...");
        let raw = std::fs::read_to_string(&transcript_file).unwrap_or_else(|e| {
            eprintln!("Error reading {transcript_file}: {e}");
            process::exit(1);
        });
        let cleaned = vtt::clean_transcript(&raw, &transcript_file);
        std::fs::write(&cleaned_file, &cleaned).unwrap_or_else(|e| {
            eprintln!("Error writing {cleaned_file}: {e}");
            process::exit(1);
        });

        // Cleanup the downloaded WAV (temporary file)
        eprintln!("Cleaning up downloaded file: {wav_str}");
        let _ = std::fs::remove_file(&wav_path);

        eprintln!("Transcript cleaned successfully.");
        eprintln!("Cleaned transcript available at: {cleaned_file}");
        eprintln!("Raw Whisper output available at: {transcript_file}");
    } else if input_path.exists() {
        let ext = input_path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_lowercase();

        if ext == "vtt" || ext == "out" {
            // VTT cleaning path
            eprintln!("Input file ({input}) is VTT or .out; cleaning transcript...");
            let content = std::fs::read_to_string(&input)
                .unwrap_or_else(|e| {
                    eprintln!("Error reading {input}: {e}");
                    process::exit(1);
                });
            let cleaned = vtt::clean_transcript(&content, &input);
            let output_path = format!(
                "{}_cleaned.{}",
                input_path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("output"),
                if ext == "vtt" { "vtt" } else { "txt" }
            );
            std::fs::write(&output_path, &cleaned).unwrap_or_else(|e| {
                eprintln!("Error writing {output_path}: {e}");
                process::exit(1);
            });
            eprintln!("Cleaned transcript available at: {output_path}");
        } else {
            // Audio transcription path
            deps::download_model(&platform);
            let output_base = input_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("output");

            if ext != "wav" {
                eprintln!("Converting {input} to 16kHz mono WAV ({output_base}.wav)...");
                // Build ffmpeg command
                let mut ffmpeg_args = vec![
                    "ffmpeg".to_string(),
                    "-y".to_string(),
                    "-i".to_string(),
                    input.clone(),
                ];
                if let Some(dur) = cli.duration {
                    eprintln!("Limiting processing to first {dur} seconds.");
                    ffmpeg_args.push("-t".to_string());
                    ffmpeg_args.push(dur.to_string());
                }
                ffmpeg_args.extend_from_slice(&[
                    "-ar".to_string(),
                    "16000".to_string(),
                    "-ac".to_string(),
                    "1".to_string(),
                    "-c:a".to_string(),
                    "pcm_s16le".to_string(),
                    format!("{output_base}.wav"),
                ]);
                let status = process::Command::new("ffmpeg")
                    .args(&ffmpeg_args[1..])
                    .status()
                    .unwrap_or_else(|e| {
                        eprintln!("Error running ffmpeg: {e}");
                        process::exit(1);
                    });
                if !status.success() {
                    eprintln!("Error: ffmpeg conversion failed.");
                    process::exit(1);
                }
                eprintln!("Conversion successful.");
            }

            // Run whisper-cli with speaker turn injection
            let wav_file = format!("{output_base}.wav");
            let transcript_file = format!("{output_base}.vtt");
            let model_path = format!(
                "{}/models/ggml-small.en-tdrz.bin",
                platform.cache_dir()
            );

            whisper::run_whisper_with_speaker_turns(
                &model_path,
                output_base,
                &wav_file,
                &transcript_file,
            )
            .unwrap_or_else(|e| {
                eprintln!("Error: {e}");
                process::exit(1);
            });

            // Clean the transcript
            let cleaned_file = format!("{output_base}_cleaned.txt");
            eprintln!("Cleaning transcript ({transcript_file}) -> ({cleaned_file})...");
            let raw = std::fs::read_to_string(&transcript_file)
                .unwrap_or_else(|e| {
                    eprintln!("Error reading {transcript_file}: {e}");
                    process::exit(1);
                });
            let cleaned = vtt::clean_transcript(&raw, &transcript_file);
            std::fs::write(&cleaned_file, &cleaned).unwrap_or_else(|e| {
                eprintln!("Error writing {cleaned_file}: {e}");
                process::exit(1);
            });

            eprintln!("Transcript cleaned successfully.");
            eprintln!("Cleaned transcript available at: {cleaned_file}");
            eprintln!("Raw Whisper output available at: {transcript_file}");
        }
    } else {
        eprintln!("Error: Input '{input}' is not a valid URL or existing local file.");
        process::exit(1);
    }
}


