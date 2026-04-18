#!/bin/bash
# build.sh - Build script for summary-rs
# Downloads and builds ffmpeg and whisper.cpp with TDRZ support

set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
BUILD_DIR="${SCRIPT_DIR}/build"
INSTALL_PREFIX="${HOME}/.local"
BIN_DIR="${INSTALL_PREFIX}/bin"
LIB_DIR="${INSTALL_PREFIX}/lib"

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m' # No Color

log_info() {
    echo -e "${GREEN}[INFO]${NC} $1"
}

log_warn() {
    echo -e "${YELLOW}[WARN]${NC} $1"
}

log_error() {
    echo -e "${RED}[ERROR]${NC} $1"
}

# Detect platform
detect_platform() {
    local os arch
    case "$(uname -s)" in
        Linux*)     os=linux ;;
        Darwin*)    os=macos ;;
        CYGWIN*|MINGW*|MSYS*) os=windows ;;
        *)          os=unknown ;;
    esac
    
    case "$(uname -m)" in
        x86_64)     arch=x86_64 ;;
        arm64|aarch64) arch=arm64 ;;
        *)          arch=unknown ;;
    esac
    
    echo "${os}-${arch}"
}

PLATFORM=$(detect_platform)
log_info "Detected platform: $PLATFORM"

# Create directories
mkdir -p "$BUILD_DIR" "$BIN_DIR" "$LIB_DIR"

# Build ffmpeg
build_ffmpeg() {
    log_info "Building ffmpeg..."
    
    cd "$BUILD_DIR"
    
    if [ ! -d "ffmpeg" ]; then
        log_info "Cloning ffmpeg repository..."
        git clone --depth 1 https://git.ffmpeg.org/ffmpeg.git ffmpeg
    fi
    
    cd ffmpeg
    
    # Configure ffmpeg with minimal features needed for audio processing
    ./configure \
        --prefix="$INSTALL_PREFIX" \
        --disable-programs \
        --disable-doc \
        --disable-ffplay \
        --disable-ffprobe \
        --enable-ffmpeg \
        --enable-small \
        --disable-debug \
        --disable-stripping \
        --enable-gpl \
        --enable-version3 \
        --disable-network \
        --disable-protocols \
        --enable-protocol=file,pipe \
        --disable-demuxers \
        --enable-demuxer=mov,mp4,m4a,3gp,3g2,mj2,avi,flv,mpegts,mpegps,matroska,webm,aac,mp3,wav,flac,ogg,oga,ogv,pcm_s16le,m4v,asf,wav,fifo \
        --disable-muxers \
        --enable-muxer=wav,pcm_s16le,fifo \
        --disable-filters \
        --enable-filter=aresample,aformat,acopy,afifo \
        --disable-encoders \
        --enable-encoder=pcm_s16le \
        --disable-decoders \
        --enable-decoder=aac,mp3,flac,wavpack,vorbis,opus,pcm_s16le,pcm_s24le \
        --disable-parsers \
        --enable-parser=aac,ac3,flac,mpegaudio,vorbis,opus \
        --disable-bsfs \
        --disable-indevs \
        --disable-outdevs \
        --disable-postproc \
        --disable-hwaccels \
        --disable-devices \
        --disable-shared \
        --enable-static \
        --extra-cflags="-O3 -march=native" \
        --extra-ldflags="-static-libgcc -static-libstdc++"
    
    make -j$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)
    make install
    
    log_info "ffmpeg built and installed to $BIN_DIR/ffmpeg"
}

# Build whisper.cpp with TDRZ support
build_whisper() {
    log_info "Building whisper.cpp with TDRZ speaker diarization..."
    
    cd "$BUILD_DIR"
    
    if [ ! -d "whisper.cpp" ]; then
        log_info "Cloning whisper.cpp repository..."
        git clone --depth 1 https://github.com/ggerganov/whisper.cpp.git
    fi
    
    cd whisper.cpp
    
    # Determine optimal build flags based on platform
    local build_flags=""
    case "$PLATFORM" in
        linux-x86_64)
            build_flags="WHISPER_CUDA=1"
            if ! command -v nvcc &> /dev/null; then
                log_warn "CUDA not found, falling back to CPU build"
                build_flags=""
            fi
            ;;
        macos-arm64)
            build_flags="WHISPER_METAL=1 WHISPER_COREML=1"
            ;;
        macos-x86_64)
            build_flags="WHISPER_COREML=1"
            ;;
        *)
            build_flags=""
            ;;
    esac
    
    # Clean and build
    make clean 2>/dev/null || true
    
    local cores=$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)
    
    if [ -n "$build_flags" ]; then
        log_info "Building with flags: $build_flags"
        make $build_flags -j$cores whisper-cli
    else
        log_info "Building CPU-only version"
        make -j$cores whisper-cli
    fi
    
    # Install whisper-cli
    cp whisper-cli "$BIN_DIR/"
    chmod +x "$BIN_DIR/whisper-cli"
    
    log_info "whisper-cli built and installed to $BIN_DIR/whisper-cli"
}

# Download TDRZ model
download_model() {
    log_info "Downloading TDRZ speaker diarization model..."
    
    local model_dir="$HOME/.cache/summary/models"
    mkdir -p "$model_dir"
    
    local model_url="https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-tdrz.bin"
    local model_path="$model_dir/ggml-small.en-tdrz.bin"
    
    if [ -f "$model_path" ]; then
        local size=$(stat -f%z "$model_path" 2>/dev/null || stat -c%s "$model_path" 2>/dev/null)
        if [ "$size" -gt 400000000 ]; then
            log_info "TDRZ model already exists at $model_path"
            return 0
        fi
    fi
    
    log_info "Downloading from $model_url..."
    curl -L --progress-bar -o "$model_path.tmp" "$model_url"
    mv "$model_path.tmp" "$model_path"
    
    log_info "TDRZ model downloaded to $model_path"
}

# Build summary-rs binary
build_summary() {
    log_info "Building summary-rs..."
    
    cd "$SCRIPT_DIR"
    
    # Ensure cargo is available
    if ! command -v cargo &> /dev/null; then
        log_error "Rust/Cargo not found. Please install Rust: https://rustup.rs/"
        exit 1
    fi
    
    # Build release binary
    cargo build --release
    
    # Install to local bin
    cp "target/release/summary-rs" "$BIN_DIR/summary"
    chmod +x "$BIN_DIR/summary"
    
    log_info "summary installed to $BIN_DIR/summary"
}

# Main build process
main() {
    log_info "Starting build process for summary-rs..."
    
    local build_ffmpeg_flag=false
    local build_whisper_flag=false
    local skip_deps=false
    
    # Parse arguments
    while [[ $# -gt 0 ]]; do
        case $1 in
            --ffmpeg)
                build_ffmpeg_flag=true
                shift
                ;;
            --whisper)
                build_whisper_flag=true
                shift
                ;;
            --all)
                build_ffmpeg_flag=true
                build_whisper_flag=true
                shift
                ;;
            --skip-deps)
                skip_deps=true
                shift
                ;;
            --help|-h)
                echo "Usage: $0 [OPTIONS]"
                echo ""
                echo "Options:"
                echo "  --ffmpeg      Build ffmpeg from source"
                echo "  --whisper     Build whisper.cpp from source"
                echo "  --all         Build all dependencies (ffmpeg + whisper.cpp)"
                echo "  --skip-deps   Skip building dependencies, only build summary-rs"
                echo "  --help, -h    Show this help message"
                echo ""
                echo "By default, only summary-rs is built. Dependencies are expected to be installed via package manager."
                exit 0
                ;;
            *)
                log_error "Unknown option: $1"
                exit 1
                ;;
        esac
    done
    
    # Build dependencies if requested
    if [ "$skip_deps" = false ]; then
        if [ "$build_ffmpeg_flag" = true ]; then
            build_ffmpeg
        fi
        
        if [ "$build_whisper_flag" = true ]; then
            build_whisper
        fi
        
        # If no specific deps requested, check if they're available
        if [ "$build_ffmpeg_flag" = false ] && [ "$build_whisper_flag" = false ]; then
            if ! command -v ffmpeg &> /dev/null; then
                log_warn "ffmpeg not found in PATH. Install with: apt install ffmpeg (Linux) or brew install ffmpeg (macOS)"
                log_warn "Or build from source with: $0 --ffmpeg"
            fi
            
            if ! command -v whisper-cli &> /dev/null; then
                log_warn "whisper-cli not found in PATH. Install manually or build with: $0 --whisper"
            fi
        fi
    fi
    
    # Always download model
    download_model
    
    # Build summary-rs
    build_summary
    
    # Print summary
    log_info "Build complete!"
    echo ""
    echo "Installed binaries:"
    ls -la "$BIN_DIR/" 2>/dev/null | grep -E "(ffmpeg|whisper-cli|summary)" || echo "  (none yet - add $BIN_DIR to your PATH)"
    echo ""
    echo "Add to your PATH:"
    echo "  export PATH=\"$BIN_DIR:\$PATH\""
    echo ""
    echo "Usage:"
    echo "  summary --help"
    echo "  summary -i                    # Install/check dependencies"
    echo "  summary video.mp4             # Transcribe a video"
    echo "  summary https://youtube.com/... # Transcribe from URL"
}

main "$@"
