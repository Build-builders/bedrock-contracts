#!/usr/bin/env bash
# Build one or all Bedrock contracts to optimized WASM.
#
# Usage:
#   ./scripts/build.sh <contract-dir-name>|all
#
# Examples:
#   ./scripts/build.sh vc-vault
#   ./scripts/build.sh vc-vault-factory
#   ./scripts/build.sh did-stellar-registry
#   ./scripts/build.sh all
#
# Output:
#   target/wasm32v1-none/release/<contract>.wasm
#   target/wasm32v1-none/release/<contract>.optimized.wasm
#
# Note on build order: vc-vault's source imports vc-vault-factory-contract's
# cross-contract client from the *compiled Wasm* (via
# soroban_sdk::contractimport!, not a Cargo dependency -- a plain crate
# dependency between two `#[contract]` crates causes duplicate Wasm export
# symbols at link time). That means vc-vault-factory must be built to Wasm
# before vc-vault can be built (or tested). `./scripts/build.sh all` builds
# in that order; building `vc-vault` directly before `vc-vault-factory` has
# ever been built will fail with a "No such file or directory" error from
# the contractimport! macro.

set -euo pipefail

TARGET="wasm32v1-none"
ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CONTRACTS_DIR="${ROOT_DIR}/contracts"
OUT_DIR="${ROOT_DIR}/target/${TARGET}/release"

# Maps a contract's directory name (as used on the CLI) to its Cargo crate
# name and the resulting Wasm file's base name (Cargo replaces `-` with `_`
# in the compiled artifact's file name).
crate_name_for() {
  case "$1" in
    did-stellar-registry) echo "did-stellar-registry" ;;
    vc-vault-factory) echo "vc-vault-factory-contract" ;;
    vc-vault) echo "vc-vault-contract" ;;
    *)
      echo "Unknown contract: $1" >&2
      exit 1
      ;;
  esac
}

build_one() {
  local name="$1"
  local crate
  crate="$(crate_name_for "$name")"
  local wasm_name="${crate//-/_}"

  echo "==> Building ${name} (crate ${crate})"
  cargo build --release --target "$TARGET" -p "$crate"

  echo "==> Optimizing ${wasm_name}.wasm"
  stellar contract optimize --wasm "${OUT_DIR}/${wasm_name}.wasm"

  echo "==> Output:"
  echo "    ${OUT_DIR}/${wasm_name}.wasm"
  echo "    ${OUT_DIR}/${wasm_name}.optimized.wasm"
}

target="${1:-}"
if [[ -z "$target" ]]; then
  echo "Usage: $0 <contract-dir-name>|all" >&2
  exit 1
fi

if [[ "$target" == "all" ]]; then
  # did-stellar-registry and vc-vault-factory have no Wasm-level
  # dependencies on each other or on vc-vault; vc-vault must come last
  # since it imports vc-vault-factory's compiled Wasm at build time.
  build_one "did-stellar-registry"
  build_one "vc-vault-factory"
  build_one "vc-vault"
else
  build_one "$target"
fi
