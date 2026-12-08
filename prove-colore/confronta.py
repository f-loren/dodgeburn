"""Confronta il nostro sviluppo di serie di un RAW con quello di darktable 5.6.2 (bianco «come scattato», calibrazione
colore spenta, sigmoide e resto di serie): luminanza mediana (C8) e ΔE2000 a esposizione pareggiata (C1).
uso: confronta.py <raw> <dt.tif> <dodgeburn>   (la CLI di Dodgeburn, già compilata)"""
import sys, subprocess, tempfile, os, numpy as np, tifffile, colour

M = colour.RGB_COLOURSPACES['ITU-R BT.2020'].matrix_RGB_to_XYZ
D65 = np.array([0.3127, 0.3290])
Y2020 = np.array([0.2627, 0.6780, 0.0593])

def leggi(p):
    a = tifffile.imread(p)
    a = a / 65535.0 if a.dtype == np.uint16 else a.astype(np.float64)
    return a[..., :3]

def allinea(A, B, raggio=40, lato=768):
    """Trova di quanti pixel B è spostato rispetto ad A (cerca sul centro, in luminanza) e ritaglia entrambe sulla parte comune."""
    ya, yb = A @ Y2020, B @ Y2020
    cy, cx = A.shape[0] // 2, A.shape[1] // 2
    ref = ya[cy - lato // 2:cy + lato // 2, cx - lato // 2:cx + lato // 2]
    dy0, dx0 = (B.shape[0] - A.shape[0]) // 2, (B.shape[1] - A.shape[1]) // 2
    best = None
    for dy in range(dy0 - raggio, dy0 + raggio + 1):
        for dx in range(dx0 - raggio, dx0 + raggio + 1):
            y0, x0 = cy - lato // 2 + dy, cx - lato // 2 + dx
            if y0 < 0 or x0 < 0: continue
            w = yb[y0:y0 + lato, x0:x0 + lato]
            if w.shape != ref.shape: continue
            e = float(np.abs(w - ref).mean())
            if best is None or e < best[0]: best = (e, dy, dx)
    _, dy, dx = best
    h, w = min(A.shape[0], B.shape[0] - dy), min(A.shape[1], B.shape[1] - dx)
    h, w = min(h, A.shape[0]), min(w, A.shape[1])
    return A[:h, :w], B[dy:dy + h, dx:dx + w], (dy, dx)

def rid(a):  # media su blocchi 8×8
    h, w = a.shape[0] // 8 * 8, a.shape[1] // 8 * 8
    return a[:h, :w].reshape(h // 8, 8, w // 8, 8, 3).mean((1, 3))

def centro(a, h, w):
    y, x = (a.shape[0] - h) // 2, (a.shape[1] - w) // 2
    return a[y:y + h, x:x + w]

def de_mediana(A, B):
    h, w = min(A.shape[0], B.shape[0]), min(A.shape[1], B.shape[1])
    lab = lambda X: colour.XYZ_to_Lab(centro(X, h, w) @ M.T, D65)
    de = colour.delta_E(lab(A), lab(B), method='CIE 2000')
    return float(np.median(de)), float(np.percentile(de, 95))

def mediana_Y(a):
    return float(np.median(a @ Y2020))

def principale():
    raw, dt, cli = sys.argv[1:4]
    nome = os.path.basename(raw)
    Bfull = leggi(dt)
    d = tempfile.mkdtemp()
    def nostro(ev):
        out = f'{d}/n.tif'
        subprocess.run([cli, 'raw', 'sviluppa', raw, out, f'{ev:.4f}'], check=True)
        return leggi(out)
    A0 = nostro(0.0)
    A0, Bc, sp = allinea(A0, Bfull)
    yB = mediana_Y(Bc[::8, ::8])
    c8 = np.log2(mediana_Y(A0[::8, ::8]) / yB)
    ev, A2 = 0.0, A0
    for _ in range(6):
        r = np.log2(yB / mediana_Y(A2[::8, ::8]))
        if abs(r) < 0.03: break
        ev += r
        A2 = nostro(ev)[:A0.shape[0], :A0.shape[1]]
        A2, _, _ = allinea(A2, Bfull)
        A2 = A2[:A0.shape[0], :A0.shape[1]]
    m, p95 = de_mediana(rid(A2), rid(Bc[:A2.shape[0], :A2.shape[1]]))
    m0, _ = de_mediana(rid(A0), rid(Bc))
    print(f'{nome}: spostamento {sp} | C8 luminanza mediana {c8:+.3f} EV | pareggiata con {ev:+.2f} EV | ΔE2000 mediano {m:.2f} (95º {p95:.2f}); senza pareggiare {m0:.2f}')

if __name__ == '__main__':
    principale()
