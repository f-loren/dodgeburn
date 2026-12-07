#!/bin/bash
# Prove C1, C2 e C8 della SPEC (§5) sui RAW pubblici di V2: nostro sviluppo di serie contro darktable 5.6.2.
# uso: prove-colore/esegui.sh <cartella-dei-raw> <cartella-di-lavoro>
# Servono: darktable-cli 5.6.2, la CLI compilata (cargo build --release -p dodgeburn-cli), le librerie di requirements.txt.
# I RAW (pubblici, mai foto di Lorenzo) con le loro impronte sono in sha256.txt; dove scaricarli sta in README.md.
set -eu
raw=$1; lav=$2
aqui=$(cd "$(dirname "$0")" && pwd)
cli=${DODGEBURN:-$aqui/../target/release/dodgeburn}
mkdir -p "$lav"; cd "$raw" && sha256sum -c "$aqui/sha256.txt" --quiet; cd - >/dev/null
for f in "$raw"/*; do
  b=$(basename "$f"); n=${b%.*}
  bianco=$("$cli" raw info "$f" | sed 's/.*bianco \[\(.*\)\]/\1/' | tr -d ',' | awk '{print $1,$2,$3}')
  python3 "$aqui/xmp.py" "$lav/$b.xmp" $bianco
  "$aqui/dt.sh" "$f" "$lav/$b.xmp" "$lav" >/dev/null
  case "$n" in
    mire1|IMG_2581|IMG_1967) (cd "$aqui" && python3 colorchecker.py "$n" "$f" "$lav/$n.ass.tif" "$cli") ;;
    *) (cd "$aqui" && python3 confronta.py "$f" "$lav/$n.ass.tif" "$cli") ;;
  esac 2>&1 | grep -v "Warning\|installation\|ORIENTATION\|warn("
done
