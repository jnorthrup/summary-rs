#!/bin/bash
# install.sh - One-liner install script for summary

set -e

REPO="jnorthrup/summary-rs"
INSTALL_DIR="${HOME}/.local"
BIN_DIR="${INSTALL_DIR}/bin"

# Colors
RED='\033[0;31m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
BLUE='\033[0;34m'
NC='\033[0m'

log_info() {
    echo -e "${GREEN}[INFO]${NC} $1"
}

log_warn() {
    echo -e "${YELLOW}[WARN]${NC} $1"
}

log_error() {
    echo -e "${RED}[ERROR]${NC} $1"
}

log_step() {
    echo -e "${BLUE}[STEP]${NC} $1"
}

# Detect OS and architecture
detect_platform() {
    local os arch
    case "$(uname -s)" in
        Linux*)     os=linux ;;
        Darwin*)    os=macos ;;
        *)          log_error "Unsupported OS: $(uname -s)"; exit 1 ;;
    esac
    
    case "$(uname -m)" in
        x86_64)     arch=x86_64 ;;
        arm64|aarch64) arch=arm64 ;;
        *)          log_error "Unsupported architecture: $(uname -m)"; exit 1 ;;
    esac
    
    echo "${os}-${arch}"
}

PLATFORM=$(detect_platform)
log_info "Detected platform: $PLATFORM"

# Create bin directory
mkdir -p "$BIN_DIR"

# Check for required tools
check_prerequisites() {
    log_step "Checking prerequisites..."
    
    # Check for curl
    if ! command -v curl &> /dev/null; then
        log_error "curl is required but not installed"
        exit 1
    fi
    
    # Check for Rust (needed to build)
    if ! command -v cargo &> /dev/null; then
        log_warn "Rust not found. Installing via rustup..."
        curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
        source "$HOME/.cargo/env"
    fi
    
    # Check for git
    if ! command -v git &> /dev/null; then
        log_error "git is required. Please install git first."
        exit 1
    fi
}

# Install dependencies based on platform
install_deps() {
    log_step "Installing dependencies..."
    
    case "$PLATFORM" in
        linux-*)
            if command -v apt-get &> /dev/null; then
                log_info "Installing dependencies via apt..."
                sudo apt-get update -qq
                sudo apt-get install -y -qq ffmpeg yt-dlp 2>/dev/null || {
                    log_warn "Could not install all deps via apt. Will build from source if needed."
                }
            elif command -v pacman &> /dev/null; then
                log_info "Installing dependencies via pacman..."
                sudo pacman -S --noconfirm ffmpeg yt-dlp 2>/dev/null || true
            elif command -v dnf &> /dev/null; then
                log_info "Installing dependencies via dnf..."
                sudo dnf install -y ffmpeg yt-dlp 2>/dev/null || true
            fi
            ;;
        macos-*)
            if command -v brew &> /dev/null; then
                log_info "Installing dependencies via Homebrew..."
                brew install ffmpeg yt-dlp 2>/dev/null || true
            else
                log_warn "Homebrew not found. Please install Homebrew: https://brew.sh/"
            fi
            ;;
    esac
}

# Build and install summary
install_summary() {
    log_step "Building summary..."
    
    local temp_dir=$(mktemp -d)
    cd "$temp_dir"
    
    log_info "Cloning repository..."
    git clone --depth 1 "https://github.com/${REPO}.git" summary-rs
    cd summary-rs
    
    log_info "Building release binary..."
    cargo build --release
    
    log_info "Installing binary..."
    cp target/release/summarize2-rs "$BIN_DIR/summary"
    chmod +x "$BIN_DIR/summary"
    
    # Cleanup
    cd /
    rm -rf "$temp_dir"
}

# Install whisper.cpp if not present
install_whisper() {
    if command -v whisper-cli &> /dev/null; then
        log_info "whisper-cli already installed"
        return 0
    fi
    
    log_step "Building whisper.cpp..."
    
    local temp_dir=$(mktemp -d)
    cd "$temp_dir"
    
    git clone --depth 1 https://github.com/ggerganov/whisper.cpp.git
    cd whisper.cpp
    
    # Determine build flags
    local build_flags=""
    case "$PLATFORM" in
        linux-x86_64)
            if command -v nvcc &> /dev/null; then
                build_flags="WHISPER_CUDA=1"
            fi
            ;;
        macos-arm64)
            build_flags="WHISPER_METAL=1"
            ;;
    esac
    
    log_info "Building whisper-cli with flags: ${build_flags:-'(default)'}"
    
    local cores=$(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo 4)
    make $build_flags -j$cores whisper-cli
    
    cp whisper-cli "$BIN_DIR/"
    chmod +x "$BIN_DIR/whisper-cli"
    
    cd /
    rm -rf "$temp_dir"
    
    log_info "whisper-cli installed to $BIN_DIR/whisper-cli"
}

# Download TDRZ model
download_model() {
    log_step "Downloading TDRZ model..."
    
    local model_dir="$HOME/.cache/summary/models"
    mkdir -p "$model_dir"
    
    local model_url="https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en-tdrz.bin"
    local model_path="$model_dir/ggml-small.en-tdrz.bin"
    local expected_size=466000000  # ~466MB
    
    if [ -f "$model_path" ]; then
        local size=$(stat -f%z "$model_path" 2>/dev/null || stat -c%s "$model_path" 2>/dev/null)
        if [ "$size" -gt "$expected_size" ]; then
            log_info "TDRZ model already exists"
            return 0
        fi
        log_warn "Existing model is incomplete, re-downloading..."
    fi
    
    log_info "Downloading model (~466MB)..."
    curl -L --progress-bar -o "$model_path.tmp" "$model_url"
    mv "$model_path.tmp" "$model_path"
    
    log_info "Model downloaded to $model_path"
}

# Update shell config
update_shell_config() {
    local shell_rc=""
    case "$SHELL" in
        */zsh)  shell_rc="$HOME/.zshrc" ;;
        */bash) shell_rc="$HOME/.bashrc" ;;
        */fish) shell_rc="$HOME/.config/fish/config.fish" ;;
        *)      shell_rc="$HOME/.profile" ;;
    esac
    
    if [ -f "$shell_rc" ]; then
        if ! grep -q "$BIN_DIR" "$shell_rc" 2>/dev/null; then
            log_info "Adding $BIN_DIR to PATH in $shell_rc"
            echo "export PATH=\"$BIN_DIR:\$PATH\"" >> "$shell_rc"
            log_warn "Please run: source $shell_rc"
        fi
    fi
}

# Main installation
main() {
    echo ""
    echo "╔════════════════════════════════════════════════╗"
    echo "║         summary Installation Script            ║"
    echo "║     Audio transcription with diarization       ║"
    echo "╚════════════════════════════════════════════════╝"
    echo ""
    
    check_prerequisites
    install_deps
    install_whisper
    download_model
    install_summary
    update_shell_config
    
    echo ""
    echo "╔════════════════════════════════════════════════╗"
    echo "║           Installation Complete!               ║"
    echo "╚════════════════════════════════════════════════╝"
    echo ""
    log_info "summary installed to: $BIN_DIR/summary"
    log_info "whisper-cli installed to: $BIN_DIR/whisper-cli"
    
    if ! echo "$PATH" | grep -q "$BIN_DIR"; then
        log_warn "$BIN_DIR is not in your PATH"
        log_info "Add this to your shell profile:"
        echo "    export PATH=\"$BIN_DIR:\$PATH\""
    fi
    
    echo ""
    echo "Quick start:"
    echo "  $(tput bold)summary --help$(tput sgr0)          Show help"
    echo "  $(tput bold)summary -i$(tput sgr0)              Verify installation"
    echo "  $(tput bold)summary audio.mp3$(tput sgr0)       Transcribe audio file"
    echo "  $(tput bold)summary https://youtube.com/...$(tput sgr0)  Transcribe from URL"
    echo ""
}

# Handle --help
if [ "${1:-}" = "--help" ] || [ "${1:-}" = "-h" ]; then
    echo "Usage: $0 [--help]"
    echo ""
    echo "Installs summary - audio transcription with speaker diarization."
    echo ""
    echo "This script will:"
    echo "  1. Install Rust if not present"
    echo "  2. Install system dependencies (ffmpeg, yt-dlp)"
    echo "  3. Build and install whisper.cpp with TDRZ support"
    echo "  4. Download the TDRZ speaker diarization model"
    echo "  5. Build and install the summary binary"
    echo ""
    exit 0
fi

main
