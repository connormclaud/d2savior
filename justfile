# List available recipes
default:
    @just --list

# Format Rust code
format:
    cargo fmt

# Run formatting and clippy lints
lint:
    cargo fmt -- --check
    cargo clippy --workspace --all-targets -- -D warnings

# Build release binary (loads game data from disk)
build:
    cargo build -p d2savior-cli --release

# Build self-contained release binary with embedded game data
build-embed:
    cargo build -p d2savior-cli --release --features embed-data

# Install d2savior locally with embedded game data
install:
    cargo install --path crates/d2savior-cli --features embed-data

# Run all workspace tests
test:
    cargo test --workspace

# Run lints, tests, and embed-data build check
check: lint test
    cargo check -p d2savior-cli --features embed-data

# Remove build artifacts
clean:
    cargo clean
