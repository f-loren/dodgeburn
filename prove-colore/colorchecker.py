"""C2: le 24 tacche di un ColorChecker, nostro sviluppo di serie contro darktable 5.6.2 («come scattato», calibrazione
colore spenta), a esposizione pareggiata sulla luminanza mediana dell'immagine. Le tacche si leggono alle coordinate
dello sviluppo di darktable; il nostro si sposta di quanto serve (stesso metodo di confronta.py). Il riferimento
(`riferimenti/<raw>.json`) ha le 24 tacche di darktable, non l'immagine. Lo lancia prove.py."""
import json
import numpy as np, colour
from confronta import leggi, allinea, mediana_Y, sviluppa, M, D65

# centri delle tacche letti a occhio sugli sviluppi di darktable (x colonne, y righe, mezzo lato), da V2
CHART = {
    'mire1': ([1821.5, 1883, 1944, 2005.5, 2067, 2128.5], [2132, 2193, 2254.5, 2316], 15),
    'IMG_2581': ([1760, 2072, 2388, 2712, 3036, 3352], [1652, 1932, 2224, 2512], 48),
    'IMG_1967': ([1728, 2176, 2624, 3064, 3520, 3972], [1136, 1580, 2048, 2480], 60),
}
# mediane di V2 (CalibRaw contro darktable di serie): C2 chiede di non peggiorarle
V2 = {'mire1': 2.28, 'IMG_2581': 2.84, 'IMG_1967': 0.59}

def tacche(nome, img, spost):
    xs, ys, h = CHART[nome]
    sy, sx = spost
    return np.array([img[int(y) - h - sy:int(y) + h - sy, int(x) - h - sx:int(x) + h - sx].reshape(-1, 3).mean(0) for y in ys for x in xs])

def genera(nome, raw, dt, cli, dest):
    B = leggi(dt)
    A0c, Bc, (dy, dx) = allinea(sviluppa(cli, raw, 0.0), B)
    json.dump(dict(tacche=tacche(nome, B, (0, 0)).tolist(), h=A0c.shape[0], w=A0c.shape[1], dy=dy, dx=dx,
                   yB=mediana_Y(Bc[::8, ::8])), open(dest, 'w'))

def confronta(nome, raw, rif, cli):
    r = json.load(open(rif))
    h, w, dy, dx, yB = r['h'], r['w'], r['dy'], r['dx'], r['yB']
    ev, A = 0.0, sviluppa(cli, raw, 0.0)
    for _ in range(6):
        d = np.log2(yB / mediana_Y(A[:h:8, :w:8]))
        if abs(d) < 0.03: break
        ev += d
        A = sviluppa(cli, raw, ev)
    lab = lambda t: colour.XYZ_to_Lab(t @ M.T, D65)
    de = colour.delta_E(lab(tacche(nome, A, (dy, dx))), lab(np.array(r['tacche'])), method='CIE 2000')
    return dict(ev=ev, de=float(np.median(de)), massima=float(de.max()), grigi=de[18:].round(2).tolist())
