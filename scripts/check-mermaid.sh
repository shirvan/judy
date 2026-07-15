#!/bin/sh
# Render every checked-in Mermaid diagram in an isolated temporary directory.
# Parsing the real Markdown files catches broken multi-diagram documents and
# keeps generated SVG files out of the repository.
set -eu

if ! command -v mmdc >/dev/null 2>&1; then
    echo "mmdc is required; install @mermaid-js/mermaid-cli 11.12.0" >&2
    exit 1
fi

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd -P)
work=$(mktemp -d "${TMPDIR:-/tmp}/judy-mermaid.XXXXXX")
trap 'rm -rf "$work"' EXIT HUP INT TERM

find "$root" -type f -name '*.md' ! -path "$root/target/*" -print |
    while IFS= read -r source; do
        if ! grep -q '^```mermaid[[:space:]]*$' "$source"; then
            continue
        fi

        relative=${source#"$root/"}
        output="$work/$relative"
        mkdir -p "$(dirname -- "$output")"
        (
            cd "$work"
            mmdc --input "$source" --output "$output" >/dev/null
        )
        echo "PASS  $relative"
    done
