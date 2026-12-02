CARGO := cargo --manifest-path rust/Cargo.toml

.PHONY: format
format:
	cargo fmt --manifest-path rust/Cargo.toml

.PHONY: lint
lint:
	cargo fmt --manifest-path rust/Cargo.toml -- --check
	cargo clippy --manifest-path rust/Cargo.toml --workspace --all-targets -- -D warnings

.PHONY: build
build:
	cargo build --manifest-path rust/Cargo.toml -p d2savior-cli --release

.PHONY: build-embed
build-embed:
	cargo build --manifest-path rust/Cargo.toml -p d2savior-cli --release --features embed-data

.PHONY: install
install:
	cargo install --path rust/crates/d2savior-cli --features embed-data

.PHONY: test
test:
	cargo test --manifest-path rust/Cargo.toml --workspace

.PHONY: check
check: lint test
	cargo check --manifest-path rust/Cargo.toml -p d2savior-cli --features embed-data

.PHONY: clean
clean:
	cargo clean --manifest-path rust/Cargo.toml
