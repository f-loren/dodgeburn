#!/bin/bash
# scarica.sh <cartella>: i RAW pubblici di fonti.txt (le impronte in sha256.txt le controlla prove.py); salta quelli già presenti.
set -eu
aqui=$(cd "$(dirname "$0")" && pwd); mkdir -p "$1"
while read -r nome url; do
  url=${url%$'\r'}; echo "$nome" >&2
  [ -s "$1/$nome" ] || curl -sSL --fail --retry 4 --retry-delay 5 -o "$1/$nome" "$url"
done < "$aqui/fonti.txt"
