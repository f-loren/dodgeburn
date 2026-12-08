"""Confronta il nostro sviluppo di serie di un RAW con quello di darktable 5.6.2 (bianco «come scattato», calibrazione
colore spenta, sigmoide e resto di serie): luminanza mediana (C8), ΔE2000 a esposizione pareggiata (C1) e orientamento (C7).
Il confronto è con un riferimento ridotto (`riferimenti/<raw>.npz`), non con darktable: `genera` lo scrive da uno sviluppo
di darktable (a mano, con darktable installato), `confronta` lo usa (anche in CI). Lo lancia prove.py."""
import subprocess, tempfile, numpy as np, tifffile, colour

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

def sviluppa(cli, raw, ev):
    """Il nostro sviluppo di serie, con `ev` stop in più, in Rec. 2020 lineare (la CLI scrive un TIFF a 32 bit)."""
    with tempfile.TemporaryDirectory() as d:
        subprocess.run([cli, 'raw', 'sviluppa', raw, f'{d}/n.tif', f'{ev:.4f}'], check=True, capture_output=True)
        return leggi(f'{d}/n.tif')

def genera(raw, dt, cli, dest):
    """Scrive il riferimento: lo sviluppo di darktable, allineato al nostro e ridotto 8 volte (float16), con la sua
    luminanza mediana, il ritaglio e lo spostamento (shortcut: allineamento fatto una volta sola, a esposizione di serie)."""
    A0c, Bc, (dy, dx) = allinea(sviluppa(cli, raw, 0.0), leggi(dt))
    meta = [A0c.shape[0], A0c.shape[1], dy, dx, mediana_Y(Bc[::8, ::8])]
    np.savez_compressed(dest, rif=rid(Bc).astype(np.float16), meta=np.array(meta, dtype=np.float64))

def confronta(raw, rif, cli):
    """C8, C1 e C7 di un RAW contro il suo riferimento: dizionario con la luminanza (EV), la ΔE2000 mediana e la
    sua 95ª, l'esposizione di pareggiamento, e se l'orientamento (verticale o no) è quello di darktable."""
    z = np.load(rif)
    h, w, dy, dx = (int(v) for v in z['meta'][:4])
    yB = z['meta'][4]
    ref = z['rif'].astype(np.float64)
    A0 = sviluppa(cli, raw, 0.0)
    verticale = h > w
    orientamento = (A0.shape[0] > A0.shape[1]) == verticale
    if A0.shape[0] < h or A0.shape[1] < w:
        return dict(ok_dim=False, orientamento=orientamento, verticale=verticale)
    A0 = A0[:h, :w]
    c8 = np.log2(mediana_Y(A0[::8, ::8]) / yB)
    ev, A2 = 0.0, A0
    for _ in range(6):
        r = np.log2(yB / mediana_Y(A2[::8, ::8]))
        if abs(r) < 0.03: break
        ev += r
        A2 = sviluppa(cli, raw, ev)[:h, :w]
    m, p95 = de_mediana(rid(A2), ref)
    return dict(ok_dim=True, orientamento=orientamento, verticale=verticale, c8=float(c8), ev=ev, de=m, p95=p95)
