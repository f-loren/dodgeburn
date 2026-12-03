"""Ricava Inter-{Regular,Medium,SemiBold}.ttf dal font variabile latino di Google Fonts (OFL).
Slint non sceglie i pesi di un font variabile né attiva `tnum`: qui si fissa il peso e si
sostituiscono nella tavola dei caratteri le cifre con quelle tabulari (DESIGN.md §3).
Uso: python3 genera.py inter-latin.woff2   (serve fonttools e brotli)"""
import sys
from fontTools.ttLib import TTFont
from fontTools.varLib import instancer

for peso, nome in [(400, "Regular"), (500, "Medium"), (650, "SemiBold")]:
    f = instancer.instantiateVariableFont(TTFont(sys.argv[1]), {"wght": peso}, updateFontNames=False)
    f.flavor = None
    for r in list(f["name"].names):
        v = {1: "Inter", 16: "Inter", 2: nome, 17: nome, 4: "Inter " + nome, 6: "Inter-" + nome}.get(r.nameID)
        if v:
            f["name"].setName(v, r.nameID, r.platformID, r.platEncID, r.langID)
    f["OS/2"].usWeightClass = peso
    gsub = f["GSUB"].table
    righe = {i for fr in gsub.FeatureList.FeatureRecord if fr.FeatureTag == "tnum" for i in fr.Feature.LookupListIndex}
    tnum = {}
    for i in righe:
        for st in gsub.LookupList.Lookup[i].SubTable:
            tnum.update(getattr(getattr(st, "ExtSubTable", st), "mapping", {}))
    for t in f["cmap"].tables:
        for cp, g in list(t.cmap.items()):
            if 0x30 <= cp <= 0x39 and g in tnum:
                t.cmap[cp] = tnum[g]
    f.save(f"Inter-{nome}.ttf")
