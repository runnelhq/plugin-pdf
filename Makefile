# Runnel-Plugin "pdf". Ziele: make build | test | lint | fmt | bench | fuzz | deny | dist | notices | runnel-test
# Runnel für die Tests gegen den Host, z. B. RUNNEL_BIN=../runnel/bin/runnel
RUNNEL_BIN     ?=
FUZZ_ITERATIONS ?= 2000
WINDOWS_TARGET := x86_64-pc-windows-msvc

.PHONY: build test lint fmt bench fuzz deny dist notices runnel-test clean

## build: Plugin für dieses System nach target/release/ bauen
build:
	cargo build --release

## test: alle Tests (Tests gegen Runnel nur mit RUNNEL_BIN)
test:
	RUNNEL_BIN=$(RUNNEL_BIN) cargo test --all-targets

## lint: Formatierung und Clippy für Linux- und Windows-Code (rustup target add $(WINDOWS_TARGET))
lint:
	cargo fmt --check
	cargo clippy --all-targets -- -D warnings
	cargo clippy --all-targets --target $(WINDOWS_TARGET) -- -D warnings

## fmt: Quelltext formatieren
fmt:
	cargo fmt

## bench: Seiten je Sekunde von pdf.text als Action und Transform (ohne Runnel)
bench:
	cargo test --release --test bench -- --ignored --nocapture

## fuzz: zufällig veränderte PDFs aus testdata/ lesen (FUZZ_ITERATIONS Läufe, wöchentlich in der CI)
fuzz:
	RUNNEL_FUZZ_ITERATIONS=$(FUZZ_ITERATIONS) cargo test --release --test fuzz -- --nocapture

## deny: Lizenzen, Schwachstellen und Quellen der Abhängigkeiten (cargo-deny)
deny:
	cargo deny check

## dist: Release-Archiv für dieses System (Linux) mit Lizenzhinweisen und SHA256SUMS nach dist/
dist:
	rm -rf dist
	scripts/dist.sh x86_64-unknown-linux-musl
	scripts/sums.sh

## notices: Lizenzhinweise der eingebauten Abhängigkeiten ausgeben
notices:
	@scripts/third-party-notices.sh

## runnel-test: nur die Tests gegen Runnel (RUNNEL_BIN nötig)
runnel-test:
	@test -n "$(RUNNEL_BIN)" || (echo "set RUNNEL_BIN to the runnel program" && exit 2)
	RUNNEL_BIN=$(abspath $(RUNNEL_BIN)) cargo test --test with_runnel -- --nocapture

clean:
	cargo clean
	rm -rf dist
