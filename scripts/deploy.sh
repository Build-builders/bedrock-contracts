#!/usr/bin/env bash
# Deploy or install a Bedrock contract.
#
# Prerequisites: stellar-cli installed, network configured, key generated.
#
# Usage:
#   ./scripts/deploy.sh <package> <network> <source-account>
#
# Examples:
#   ./scripts/deploy.sh did-stellar-registry testnet acta_deployer   # deploy
#   ./scripts/deploy.sh vc-vault             testnet acta_deployer   # install template, prints WASM hash
#   ./scripts/deploy.sh vc-vault-factory     testnet acta_deployer   # installs vault + deploys factory
#
# Note: vc-vault is not deployed standalone -- the factory instantiates
# per-holder vaults via factory.deploy(...). Record resulting IDs in
# docs/deployments/<network>.md.
#
# Each case below appends its result to docs/deployments/<network>.md
# automatically. Run ./scripts/build.sh <package> (or `all`) first so the
# optimized Wasm this script uploads actually exists.

set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET="wasm32v1-none"
OUT_DIR="${ROOT_DIR}/target/${TARGET}/release"
DEPLOYMENTS_DIR="${ROOT_DIR}/docs/deployments"

package="${1:-}"
network="${2:-}"
source_account="${3:-}"

if [[ -z "$package" || -z "$network" || -z "$source_account" ]]; then
  echo "Usage: $0 <package> <network> <source-account>" >&2
  exit 1
fi

deployments_file="${DEPLOYMENTS_DIR}/${network}.md"
if [[ ! -f "$deployments_file" ]]; then
  echo "No deployments file for network '${network}' at ${deployments_file}" >&2
  exit 1
fi

record() {
  local contract="$1"
  local version="$2"
  local id_or_hash="$3"
  {
    echo ""
    echo "- $(date -u +%Y-%m-%dT%H:%M:%SZ) \`${contract}\` ${version} on ${network} via \`${source_account}\`: \`${id_or_hash}\`"
  } >> "$deployments_file"
  echo "==> Recorded in ${deployments_file}"
}

package_version() {
  # Reads the workspace-shared version from the root Cargo.toml.
  grep -m1 '^version' "${ROOT_DIR}/Cargo.toml" | sed -E 's/version = "(.*)"/\1/'
}

echo "==> Deploying/installing ${package} on ${network} as ${source_account}"

case "$package" in
  did-stellar-registry)
    wasm="${OUT_DIR}/did_stellar_registry.optimized.wasm"
    contract_id=$(stellar contract deploy \
      --wasm "$wasm" \
      --source "$source_account" \
      --network "$network")
    echo "==> did-stellar-registry deployed: ${contract_id}"
    record "did-stellar-registry" "$(package_version)" "$contract_id"
    ;;

  vc-vault)
    wasm="${OUT_DIR}/vc_vault_contract.optimized.wasm"
    wasm_hash=$(stellar contract install \
      --wasm "$wasm" \
      --source "$source_account" \
      --network "$network")
    echo "==> vc-vault template installed, WASM hash: ${wasm_hash}"
    echo "==> Pass this hash as the vault_wasm_hash constructor arg when deploying vc-vault-factory."
    record "vc-vault (template)" "$(package_version)" "$wasm_hash"
    ;;

  vc-vault-factory)
    vault_wasm="${OUT_DIR}/vc_vault_contract.optimized.wasm"
    vault_wasm_hash=$(stellar contract install \
      --wasm "$vault_wasm" \
      --source "$source_account" \
      --network "$network")
    echo "==> vc-vault template installed, WASM hash: ${vault_wasm_hash}"

    factory_wasm="${OUT_DIR}/vc_vault_factory_contract.optimized.wasm"
    admin_address=$(stellar keys address "$source_account")
    contract_id=$(stellar contract deploy \
      --wasm "$factory_wasm" \
      --source "$source_account" \
      --network "$network" \
      -- \
      --admin "$admin_address" \
      --vault_wasm_hash "$vault_wasm_hash")
    echo "==> vc-vault-factory deployed: ${contract_id}"
    record "vc-vault-factory" "$(package_version)" "$contract_id"
    record "vc-vault (template, installed via vc-vault-factory deploy)" "$(package_version)" "$vault_wasm_hash"
    ;;

  *)
    echo "Unknown package: ${package}" >&2
    exit 1
    ;;
esac

echo "==> Done. Per-holder vc-vault instances are created later via"
echo "    vc-vault-factory.deploy(owner, salt) -- record those addresses in"
echo "    ${deployments_file} under 'Vault instances' as they are created."
