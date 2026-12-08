"""Scrive un XMP di darktable che mette il bilanciamento del bianco «come scattato»
e spegne la calibrazione colore. uso: xmp.py <uscita.xmp> <R> <G> <B>  (livelli WB del RAW)"""
import struct, sys
out, r, g, b = sys.argv[1], *map(float, sys.argv[2:5])
temp = struct.pack('<4fi', r/g, 1.0, b/g, float('nan'), 0).hex()            # v4, preset 0 = as shot
cm = struct.pack('<24f6i4i4fii', 1,0,0,0, 0,1,0,0, 0,0,1,0, *[0]*12, *[0]*6, 0,0,0,0, .333,.333,5003.,1., 1, 2).hex()  # v3 neutro
li = lambda n, op, en, ver, p: (f'<rdf:li darktable:num="{n}" darktable:operation="{op}" darktable:enabled="{en}" '
    f'darktable:modversion="{ver}" darktable:params="{p}" darktable:multi_name="" darktable:multi_priority="0"/>')
open(out, 'w').write(f'''<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description rdf:about="" xmlns:darktable="http://darktable.sf.net/" darktable:xmp_version="5" darktable:raw_params="0"
 darktable:auto_presets_applied="0" darktable:history_end="2" darktable:iop_order_version="4">
<darktable:history><rdf:Seq>{li(0,"temperature",1,4,temp)}{li(1,"channelmixerrgb",0,3,cm)}</rdf:Seq></darktable:history>
</rdf:Description></rdf:RDF></x:xmpmeta>''')
