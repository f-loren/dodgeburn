"""Prove di colore sui RAW pubblici (C1, C2, C7, C8 della SPEC §5): il nostro sviluppo di serie contro riferimenti ridotti
di darktable 5.6.2. Gira ovunque (anche in CI, senza darktable): servono i RAW, la CLI compilata e requirements.txt.
  prove.py <cartella-raw> [<dodgeburn>]              confronta con i riferimenti in `riferimenti/`; esce con 1 se una soglia salta
  prove.py --rigenera <cartella-raw> <cartella-lavoro> [<dodgeburn>]
                                                     rifà i riferimenti con darktable-cli 5.6.2 (a mano, su Linux), poi confronta
Le impronte (sha256) dei RAW sono in sha256.txt, quelle dei riferimenti in riferimenti/sha256.txt: se non tornano, si ferma."""
import hashlib, os, re, subprocess, sys
from pathlib import Path
import confronta, colorchecker

AQUI = Path(__file__).resolve().parent
RIF = AQUI / 'riferimenti'
SOGLIA_DE, SOGLIA_EV = 2.0, 0.1       # C1 e C8 (SPEC §5)

def impronte(p):
    return {l.split()[1].lstrip('*'): l.split()[0] for l in Path(p).read_text().splitlines() if l.strip()}

def sha(p):
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()

def rif_di(nome):
    return RIF / (nome + ('.json' if Path(nome).stem in colorchecker.CHART else '.npz'))

def rigenera(raw, lav, cli):
    lav = Path(lav); lav.mkdir(parents=True, exist_ok=True)
    for nome in impronte(AQUI / 'sha256.txt'):
        n, f = Path(nome).stem, str(raw / nome)
        info = subprocess.run([cli, 'raw', 'info', f], check=True, capture_output=True, text=True).stdout
        wb = re.search(r'bianco \[([^\]]*)\]', info).group(1).split(',')[:3]
        xmp, tif = lav / (nome + '.xmp'), lav / (n + '.ass.tif')
        subprocess.run([sys.executable, str(AQUI / 'xmp.py'), str(xmp), *wb], check=True)
        subprocess.run(['sh', str(AQUI / 'dt.sh'), f, str(xmp), str(lav)], check=True, capture_output=True)
        RIF.mkdir(exist_ok=True)
        if n in colorchecker.CHART: colorchecker.genera(n, f, str(tif), cli, rif_di(nome))
        else: confronta.genera(f, str(tif), cli, rif_di(nome))
        print('riferimento', rif_di(nome).name, flush=True)
    (RIF / 'sha256.txt').write_text(''.join(f'{sha(p)}  {p.name}\n' for p in sorted([*RIF.glob('*.json'), *RIF.glob('*.npz')])))

def principale():
    a = sys.argv[1:]
    rig = a[:1] == ['--rigenera']
    if rig: a = a[1:]
    raw = Path(a[0]).resolve()
    lav = a[1] if rig else None
    cli = str(Path(a[-1] if len(a) > (2 if rig else 1) else AQUI.parent / 'target/release/dodgeburn').resolve())
    if os.name == 'nt' and not cli.endswith('.exe'): cli += '.exe'
    if rig: rigenera(raw, lav, cli)
    righe, falliti, verticali = [], [], 0
    for nome, h in impronte(AQUI / 'sha256.txt').items():
        if sha(raw / nome) != h: sys.exit(f'impronta diversa: {nome}')
    for nome, h in impronte(RIF / 'sha256.txt').items():
        if sha(RIF / nome) != h: sys.exit(f'impronta diversa: riferimenti/{nome}')
    for nome in impronte(AQUI / 'sha256.txt'):
        n, f, rif = Path(nome).stem, str(raw / nome), rif_di(nome)
        if n in colorchecker.CHART:
            r = colorchecker.confronta(n, f, rif, cli)
            sogli = min(SOGLIA_DE, colorchecker.V2[n])
            ok = r['de'] < sogli
            righe.append(f"C2 | {nome} | ΔE2000 mediana {r['de']:.2f} (max {r['massima']:.2f}, grigi {r['grigi']}), esposizione {r['ev']:+.2f} EV | sotto {sogli} | {'ok' if ok else 'FALLITA'}")
        else:
            r = confronta.confronta(f, rif, cli)
            ok = r['ok_dim'] and r['orientamento'] and r['de'] < SOGLIA_DE and abs(r['c8']) < SOGLIA_EV
            verticali += r['verticale']
            dim = '' if r['ok_dim'] else ' (immagine più piccola del riferimento)'
            righe.append(f"C1/C8/C7 | {nome} | " + (f"ΔE2000 mediano {r['de']:.2f} (95º {r['p95']:.2f}), luminanza {r['c8']:+.3f} EV, " if r['ok_dim'] else '') +
                         f"{'verticale' if r['verticale'] else 'orizzontale'}, orientamento {'uguale a darktable' if r['orientamento'] else 'DIVERSO da darktable'}{dim} | ΔE sotto {SOGLIA_DE}, luminanza entro {SOGLIA_EV} EV | {'ok' if ok else 'FALLITA'}")
        if not ok: falliti.append(nome)
        print(righe[-1], flush=True)
    if verticali < 2:                      # C7 chiede due RAW verticali fra i file di prova
        falliti.append(f'C7: solo {verticali} RAW verticali fra i file di prova')
    tab = '| Prova | File | Risultato | Soglia | Esito |\n|---|---|---|---|---|\n' + ''.join(f'| {r} |\n' for r in righe)
    if os.environ.get('GITHUB_STEP_SUMMARY'): open(os.environ['GITHUB_STEP_SUMMARY'], 'a').write('### Prove di colore sui RAW\n\n' + tab)
    if falliti: sys.exit('Fallite: ' + ', '.join(map(str, falliti)))
    print(f'Tutte le prove passano ({len(righe)} file, {verticali} verticali).')

principale()
