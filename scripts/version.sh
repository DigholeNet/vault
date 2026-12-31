#!/usr/bin/env bash
# Read only the workspace version, without resolving Cargo dependencies.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
version="$(awk -F'"' '
    /^[[:space:]]*\[/ { workspace = $0 ~ /^[[:space:]]*\[workspace\.package\]/ }
    workspace && /^[[:space:]]*version[[:space:]]*=[[:space:]]*"/ { print $2; exit }
' "$root/Cargo.toml")"
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-+][0-9A-Za-z.+-]+)?$ ]]; then
    echo "error: invalid or missing [workspace.package] version in Cargo.toml" >&2
    exit 1
fi

case "${1:-}" in
    "") echo "$version" ;;
    --xcconfig)
        file="$root/clients/apple/Config/Version.xcconfig"
        setting="MARKETING_VERSION = ${version%%[-+]*}"
        if [[ ! -f "$file" ]] || [[ "$(cat "$file")" != "$setting" ]]; then
            echo "$setting" > "$file.$$"
            mv "$file.$$" "$file"
        fi
        ;;
    *) echo "usage: $0 [--xcconfig]" >&2; exit 1 ;;
esac
