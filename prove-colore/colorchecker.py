"""C2: le 24 tacche di un ColorChecker, nostro sviluppo di serie contro darktable 5.6.2 («come scattato», calibrazione
colore spenta), a esposizione pareggiata sulla luminanza mediana dell'immagine. Le tacche si leggono alle coordinate
dello sviluppo di darktable; il nostro si sposta di quanto serve (stesso metodo di confronta.py).
uso: colorchecker.py <nome> <raw> <dt.tif> <dodgeburn>"""
import sys, subprocess, tempfile
import numpy as np, colour
from confronta import leggi, allinea, mediana_Y, M, D65

# centri delle tacche letti a occhio sugli sviluppi di darktable (x colonne, y righe, mezzo lato), da V2
CHART = {
    'mire1': ([1821.5, 1883, 1944, 2005.5, 2067, 2128.5], [2132, 2193, 2254.5, 2316], 15),
    'IMG_2581': ([1760, 2072, 2388, 2712, 3036, 3352], [1652, 1932, 2224, 2512], 48),
    'IMG_1967': ([1728, 2176, 2624, 3064, 3520, 3972], [1136, 1580, 2048, 2480], 60),
}

nome, raw, dt, cli = sys.argv[1:5]
B = leggi(dt)
d = tempfile.mkdtemp()
def nostro(ev):
    out = f'{d}/n.tif'
    subprocess.run([cli, 'raw', 'sviluppa', raw, out, f'{ev:.4f}'], check=True)
    return leggi(out)
A0 = nostro(0.0)
A0c, Bc, (dy, dx) = allinea(A0, B)
yB = mediana_Y(Bc[::8, ::8])
ev, A = 0.0, A0
for _ in range(6):
    r = np.log2(yB / mediana_Y(A[:Bc.shape[0]:8, :Bc.shape[1]:8]))
    if abs(r) < 0.03: break
    ev += r
    A = nostro(ev)
def tacche(img, spost):
    xs, ys, h = CHART[nome]
    sy, sx = spost
    return np.array([img[int(y) - h - sy:int(y) + h - sy, int(x) - h - sx:int(x) + h - sx].reshape(-1, 3).mean(0) for y in ys for x in xs])
la = colour.XYZ_to_Lab(tacche(A, (dy, dx)) @ M.T, D65)
lb = colour.XYZ_to_Lab(tacche(B, (0, 0)) @ M.T, D65)
de = colour.delta_E(la, lb, method='CIE 2000')
print(f'{nome}: spostamento ({dy},{dx}), esposizione {ev:+.2f} EV | ΔE2000 mediana {np.median(de):.2f} max {de.max():.2f} | grigi {de[18:].round(2)}')
