# summary

Audio transcription with speaker diarization. Transcribes local media files or URLs using Whisper.cpp with TDRZ speaker turn detection.

## Quick Start

### Option 1: Install via curl (Linux/macOS)

```bash
curl -fsSL https://raw.githubusercontent.com/jnorthrup/summary-rs/main/install.sh | bash
```

### Option 2: Install via npx (requires npm)

```bash
npx summary-rs install
```

### Option 3: Build from source

```bash
git clone https://github.com/jnorthrup/summary-rs.git
cd summary-rs
./build.sh --all      # Build with all dependencies
# or
./build.sh            # Build summary-rs only (requires ffmpeg, whisper-cli)
```

## Usage

```bash
# Install/check dependencies
summary -i

# Transcribe a local file
summary video.mp4
summary podcast.mp3

# Transcribe from URL (YouTube, etc.)
summary https://youtube.com/watch?v=...

# Clean an existing VTT file
summary recording.vtt

# Batch clean VTT files
summary --clean 'recordings/*.vtt'

# Limit to first 60 seconds
summary --duration 60 interview.mp3
```

## Prerequisites

- **Rust** (for building from source): https://rustup.rs/
- **ffmpeg**: For audio conversion
  - macOS: `brew install ffmpeg`
  - Ubuntu/Debian: `sudo apt install ffmpeg`
  - Arch: `sudo pacman -S ffmpeg`
- **whisper.cpp**: For transcription with TDRZ support
  - Built automatically by `summary -i` or `./build.sh --whisper`

## Features

- **URL Support**: Downloads audio from YouTube and other platforms using yt-dlp
- **Format Conversion**: Converts any audio to 16kHz mono WAV automatically
- **Speaker Diarization**: Uses Whisper.cpp TDRZ model to detect speaker turns
- **VTT Cleaning**: Built-in transcript cleaning (removes stuttering, formats speakers)
- **Transcript Caching**: Avoids re-processing the same audio
- **Batch Processing**: Clean multiple VTT files with glob patterns

## How It Works

1. **Input**: Accepts local media files, URLs, or existing VTT files
2. **Download**: For URLs, uses yt-dlp to download audio
3. **Convert**: Uses ffmpeg to convert to 16kHz mono WAV (Whisper's expected format)
4. **Transcribe**: Runs whisper-cli with the TDRZ model for speaker-aware transcription
5. **Clean**: Processes VTT output to produce clean, readable transcripts
6. **Output**: Writes `*_cleaned.txt` (formatted transcript) and `*.vtt` (raw output)

## Output Format

The cleaned transcript includes speaker labels and readable formatting:

```
SPEAKER 1: Let's discuss the quarterly results.

SPEAKER 2: Revenue was up 15% compared to last quarter.

SPEAKER 1: That's excellent news. What drove the growth?
```

## Development

```bash
# Run tests
cargo test

# Build release binary
cargo build --release

# Build with all dependencies
./build.sh --all
```

## License

MIT
