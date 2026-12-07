#!/bin/sh
# dt.sh <raw> <xmp> <cartella-di-lavoro>  → <cartella>/<nome>.ass.tif
# darktable 5.6.2 (repository OBS per Ubuntu 24.04), senza OpenCL, bianco «come scattato» e calibrazione colore spenta
# (l'XMP lo scrive xmp.py), uscita TIFF a 32 bit in Rec. 2020 lineare: il giudice del colore (SPEC §4).
raw=$1; xmp=$2; lav=$3
n=$(basename "$raw" | sed 's/\.[^.]*$//')
cfg=$lav/cfg/$n; rm -rf "$cfg" "$lav/$n.ass.tif"; mkdir -p "$lav"
darktable-cli "$raw" "$xmp" "$lav/$n.ass.tif" --icc-type LIN_REC2020 --apply-custom-presets false --core \
  --configdir "$cfg" --library :memory: --disable-opencl \
  --conf plugins/imageio/format/tiff/bpp=32 --conf plugins/lighttable/export/iccintent=1 2>&1 | tail -2
