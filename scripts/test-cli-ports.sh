#!/usr/bin/env bash
# Verify that all five zero-dependency polyglot CLI ports (Python, JavaScript,
# Go, C++17, Java) produce byte-identical manifests, SHA-256 digests, session
# IDs, packet counts, and CRC-32 checksums on both a single file and a directory.
set -euo pipefail

cd "$(dirname "$0")/.."

tmp="$(mktemp -d)"
cleanup() {
  rm -rf "$tmp"
  rm -f apps/cli-ports/cpp/pbcli apps/cli-ports/java/*.class
}
trap cleanup EXIT

# Build C++17 binary once
make -s -C apps/cli-ports/cpp pbcli

# Prepare deterministic single-file and multi-file directory fixtures
printf 'PhotonBridge parity test payload 0123456789\n' > "$tmp/sample.txt"
mkdir -p "$tmp/tree/sub"
printf 'alpha file content\n' > "$tmp/tree/a.txt"
printf 'beta nested content\n' > "$tmp/tree/sub/b.bin"

extract_fields() {
  grep -E '^\s+(session_id|files|raw_bytes|container_bytes|sha256|packets|first_crc32):' \
    | sed 's/^[[:space:]]*//'
}

check_target() {
  local label="$1"
  local target="$2"
  echo "== parity check: $label =="

  local py js go cpp java
  py="$(python3 apps/cli-ports/python/pbcli.py "$target" --dry-run | extract_fields)"
  js="$(node apps/cli-ports/javascript/pbcli.mjs "$target" --dry-run | extract_fields)"
  go="$( (cd apps/cli-ports/go && go run . "$target" --dry-run) | extract_fields )"
  cpp="$(apps/cli-ports/cpp/pbcli "$target" --dry-run | extract_fields)"
  java="$(java apps/cli-ports/java/PbCli.java "$target" --dry-run | extract_fields)"

  for pair in "JavaScript:$js" "Go:$go" "C++17:$cpp" "Java:$java"; do
    local name="${pair%%:*}"
    local val="${pair#*:}"
    if [ "$py" != "$val" ]; then
      echo "MISMATCH between Python and $name on $label!" >&2
      echo "--- Python ---" >&2
      echo "$py" >&2
      echo "--- $name ---" >&2
      echo "$val" >&2
      exit 1
    fi
  done

  echo "$py"
  echo "OK: Python, JavaScript, Go, C++17, and Java match bit-for-bit on $label."
}

check_target "single file" "$tmp/sample.txt"
check_target "directory tree" "$tmp/tree"
