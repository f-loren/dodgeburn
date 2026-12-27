//! Lo strumento Ritaglia (schermata 06): la finestra mostra la foto intera, ruotata dell'angolo e dei quarti di
//! giro, sotto un riquadro dritto che si sposta e si ridimensiona dalle maniglie. Qui sta la parte che decide:
//! la geometria dei trascinamenti (tutta in pixel della foto non ritagliata, come il motore) e il collegamento
//! fra lo stato del motore (`Ritaglio`) e le proprietà di `Ritagliatore` in `ui/ritaglia.slint`.
//! Il ritaglio applicato (con «Fine», o lasciando lo strumento) entra nella cronologia dell'annulla e si salva
//! nel file accanto alla foto; mentre lo strumento è aperto il riquadro non è ancora né l'uno né l'altro.

use crate::formato::formatta;
use crate::{Finestra, Parametro, Ritagliatore, Sessione};
use dodgeburn_motore::ritaglio::{ANGOLO_MAX, Rapporto, Ritaglio};
use slint::ComponentHandle;
use std::rc::Rc;

/// Lato minimo del riquadro, in pixel della foto non ritagliata.
const LATO_MIN: f32 = 16.0;

/// Le voci del menu Rapporto: nome e, per i rapporti fissi, larghezza : altezza in orizzontale. «Originale»
/// è la forma della foto, «Libero» non ha forma.
const VOCI: [(&str, Option<(f32, f32)>); 7] = [
    ("Libero", None),
    ("Originale", None),
    ("1 : 1", Some((1.0, 1.0))),
    ("5 : 4", Some((5.0, 4.0))),
    ("4 : 3", Some((4.0, 3.0))),
    ("3 : 2", Some((3.0, 2.0))),
    ("16 : 9", Some((16.0, 9.0))),
];

/// Le maniglie, come le numera l'interfaccia: gli otto punti intorno al riquadro a partire dall'angolo in alto
/// a sinistra, in senso orario, poi 8 per spostarlo. Restituisce i segni (−1, 0, +1) in x e y del lato tirato.
fn lati(maniglia: i32) -> Option<(f32, f32)> {
    Some(match maniglia {
        0 => (-1.0, -1.0),
        1 => (0.0, -1.0),
        2 => (1.0, -1.0),
        3 => (1.0, 0.0),
        4 => (1.0, 1.0),
        5 => (0.0, 1.0),
        6 => (-1.0, 1.0),
        7 => (-1.0, 0.0),
        _ => return None,
    })
}

/// Sposta o ridimensiona `r0` come farebbe chi tira la `maniglia` di `(dx, dy)`: scostamento dal punto in cui ha
/// premuto, in pixel della foto, nel verso del riquadro (quello che si vede: dritto, dopo angolo e quarti).
/// Il lato opposto resta fermo; con rapporto fisso la forma si tiene; il riquadro non esce mai dalla foto
/// `l`×`a` (se il gesto lo porterebbe fuori, si ferma dove ancora ci sta) né scende sotto `LATO_MIN`.
pub fn trascina(r0: &Ritaglio, maniglia: i32, dx: f32, dy: f32, l: u32, a: u32) -> Ritaglio {
    let m = r0.matrice();
    // un punto del riquadro dritto diventa un punto della foto: lo stesso passo del motore
    let sposta = |r: &mut Ritaglio, x: f32, y: f32| {
        r.cx += m[0] * x + m[1] * y;
        r.cy += m[2] * x + m[3] * y;
    };
    let Some((sx, sy)) = lati(maniglia) else {
        let mut r = *r0;
        sposta(&mut r, dx, dy);
        r.riporta_dentro(l, a);
        return r;
    };
    let dispari = r0.quarti % 2 == 1;
    let (wo, ho) = if dispari {
        (r0.altezza, r0.larghezza)
    } else {
        (r0.larghezza, r0.altezza)
    };
    let forma = match r0.rapporto {
        Rapporto::Fisso(r) => Some(if dispari { 1.0 / r } else { r }),
        Rapporto::Libero => None,
    };
    // il gesto scalato di `t` (da 0 a 1): più t è piccolo, più il riquadro somiglia a quello di partenza
    let con = |t: f32| {
        let mut w = if sx == 0.0 { wo } else { wo + sx * dx * t };
        let mut h = if sy == 0.0 { ho } else { ho + sy * dy * t };
        (w, h) = (w.max(LATO_MIN), h.max(LATO_MIN));
        if let Some(f) = forma {
            // un angolo segue il lato cresciuto di più; un bordo comanda, l'altro lato lo segue
            match (sx != 0.0, sy != 0.0) {
                (true, true) => w = w.max(h * f),
                (true, false) => {}
                _ => w = h * f,
            }
            h = w / f;
            // la forma fissa non deve riportare un lato sotto il minimo
            let k = (LATO_MIN / w.min(h)).max(1.0);
            (w, h) = (w * k, h * k);
        }
        let mut r = *r0;
        sposta(&mut r, sx * (w - wo) / 2.0, sy * (h - ho) / 2.0);
        (r.larghezza, r.altezza) = if dispari { (h, w) } else { (w, h) };
        r
    };
    let pieno = con(1.0);
    if pieno.dentro(l, a) {
        return pieno;
    }
    // il gesto porta fuori: si cerca fin dove si può arrivare (i riquadri crescono, quindi basta una bisezione)
    let (mut ok, mut no) = (0.0_f32, 1.0_f32);
    for _ in 0..24 {
        let t = (ok + no) / 2.0;
        if con(t).dentro(l, a) {
            ok = t;
        } else {
            no = t;
        }
    }
    con(ok)
}

/// Il rapporto di una voce del menu, in forma da dare al motore (che lo vuole prima dei quarti di giro).
pub fn rapporto_da_voce(voce: usize, l: u32, a: u32, quarti: u8) -> Rapporto {
    match VOCI.get(voce) {
        Some((_, Some((w, h)))) => {
            let r = w / h;
            Rapporto::Fisso(if quarti % 2 == 1 { 1.0 / r } else { r })
        }
        Some(("Originale", _)) => Rapporto::Fisso(l as f32 / a as f32),
        _ => Rapporto::Libero,
    }
}

/// Quale voce del menu e quale scritta descrivono il rapporto di `r`: un rapporto fisso si scrive com'è
/// nell'uscita («2 : 3» dopo un quarto di giro di un 3 : 2).
pub fn voce_di(r: &Ritaglio, l: u32, a: u32) -> (usize, String) {
    let Rapporto::Fisso(x) = r.rapporto else {
        return (0, "Libero".into());
    };
    let uscita = if r.quarti % 2 == 1 { 1.0 / x } else { x };
    let uguale = |p: f32, q: f32| (p - q).abs() < 1e-3;
    for (i, (nome, forma)) in VOCI.iter().enumerate() {
        let Some((w, h)) = forma else { continue };
        if uguale(uscita, w / h) {
            return (i, (*nome).into());
        }
        if uguale(uscita, h / w) {
            return (i, format!("{h} : {w}"));
        }
    }
    if uguale(x, l as f32 / a as f32) {
        return (1, "Originale".into());
    }
    (1, format!("{} : 1", formatta(uscita, 2, false, "")))
}

/// Scambia orizzontale e verticale: il riquadro si ribalta di 90° restando dov'è.
pub fn scambia(r: &mut Ritaglio, l: u32, a: u32) {
    std::mem::swap(&mut r.larghezza, &mut r.altezza);
    if let Rapporto::Fisso(x) = r.rapporto {
        r.rapporto = Rapporto::Fisso(1.0 / x);
    }
    r.riporta_dentro(l, a);
}

/// «5.588 × 3.725 px»
pub fn scritta_misure(r: &Ritaglio) -> String {
    let (w, h) = r.dimensioni();
    format!(
        "{} × {}",
        formatta(w as f32, 0, false, ""),
        formatta(h as f32, 0, false, " px")
    )
}

/// Dove sta il ritaglio di una foto: quello applicato e quello che si sta modificando con lo strumento aperto.
#[derive(Default)]
pub struct Stato {
    /// il ritaglio della foto mostrata; `None` è la foto intera
    pub applicato: Option<Ritaglio>,
    /// `Some` mentre lo strumento Ritaglia è aperto
    in_modifica: Option<Ritaglio>,
    /// com'era il riquadro quando è cominciato il trascinamento in corso
    inizio: Option<Ritaglio>,
    /// dimensioni della foto non ritagliata, e della sua anteprima (pixel)
    originale: (u32, u32),
    anteprima: (u32, u32),
}

impl Stato {
    /// Il ritaglio da applicare alla foto mostrata: nessuno mentre lo strumento è aperto, che mostra la foto intera.
    pub fn da_mostrare(&self) -> Option<Ritaglio> {
        match self.in_modifica {
            Some(_) => None,
            None => self.applicato,
        }
    }

    /// Le dimensioni della foto non ritagliata, in pixel.
    pub fn originale(&self) -> (u32, u32) {
        self.originale
    }

    /// Lo strumento Ritaglia è aperto.
    pub fn aperto(&self) -> bool {
        self.in_modifica.is_some()
    }

    /// Pixel dell'anteprima per ogni pixel della foto.
    fn scala(&self) -> f32 {
        self.anteprima.0 as f32 / self.originale.0.max(1) as f32
    }
}

fn parametro_angolo(gradi: f32) -> Parametro {
    Parametro {
        etichetta: "Angolo".into(),
        valore: gradi,
        minimo: -ANGOLO_MAX,
        massimo: ANGOLO_MAX,
        passo: 0.1,
        predefinito: 0.0,
        testo: formatta(gradi, 1, true, "°").into(),
        ..Default::default()
    }
}

impl Sessione {
    /// Una foto nuova, con il ritaglio che aveva (se ne aveva) e lo strumento chiuso. `anteprima` è la copia
    /// ridotta che si vede in finestra.
    pub fn ritaglio_nuova_foto(
        &self,
        originale: (u32, u32),
        anteprima: (u32, u32),
        applicato: Option<Ritaglio>,
    ) {
        *self.ritaglio.borrow_mut() = Stato {
            applicato,
            originale,
            anteprima,
            ..Default::default()
        };
        if let Some(ui) = self.ui.upgrade() {
            ui.set_strumento(0);
        }
    }

    /// Cambia lo strumento: aprendo Ritaglia parte dal ritaglio applicato (o dalla foto intera) e la finestra
    /// mostra la foto intera; lasciandolo, quello che si è fatto diventa il ritaglio della foto.
    pub fn strumento_scelto(self: &Rc<Self>, strumento: i32) {
        if strumento == 1 {
            let mut st = self.ritaglio.borrow_mut();
            if st.in_modifica.is_some() {
                return;
            }
            let (l, a) = st.originale;
            st.in_modifica = Some(st.applicato.unwrap_or_else(|| Ritaglio::intero(l, a)));
        } else if !self.ritaglio_applica() {
            return;
        }
        self.ritaglio_aggiorna();
        self.mostra();
    }

    /// Il riquadro in modifica diventa il ritaglio della foto (un passo di cronologia solo se è cambiato); dice se
    /// lo strumento era aperto.
    pub fn ritaglio_applica(self: &Rc<Self>) -> bool {
        let cambiato = {
            let mut st = self.ritaglio.borrow_mut();
            let (l, a) = st.originale;
            let Some(r) = st.in_modifica.take() else {
                return false;
            };
            let nuovo = (!r.e_intero(l, a)).then_some(r);
            std::mem::replace(&mut st.applicato, nuovo) != nuovo
        };
        if cambiato {
            self.registra(None);
        }
        true
    }

    /// Esc in Ritaglia: il riquadro si butta e la foto resta con il ritaglio che aveva.
    fn ritaglio_scarta(&self) {
        if self.ritaglio.borrow_mut().in_modifica.take().is_none() {
            return;
        }
        if let Some(ui) = self.ui.upgrade() {
            ui.set_strumento(0);
        }
        self.mostra();
    }

    /// Porta in finestra il riquadro, l'angolo, il rapporto e le misure.
    fn ritaglio_aggiorna(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let st = self.ritaglio.borrow();
        let Some(r) = st.in_modifica else { return };
        let (l, a) = st.originale;
        let p = r.in_scala(st.scala());
        let (wu, hu) = if r.quarti % 2 == 1 {
            (p.altezza, p.larghezza)
        } else {
            (p.larghezza, p.altezza)
        };
        // la foto gira dell'angolo e poi dei quarti: seno e coseno si fanno girare di 90° con uno scambio esatto
        let (mut s, mut c) = r.angolo.to_radians().sin_cos();
        for _ in 0..r.quarti {
            (s, c) = (c, -s);
        }
        let (voce, scritta) = voce_di(&r, l, a);
        let g = ui.global::<Ritagliatore>();
        g.set_foto_l(st.anteprima.0 as f32);
        g.set_foto_a(st.anteprima.1 as f32);
        g.set_cx(p.cx);
        g.set_cy(p.cy);
        g.set_w(wu);
        g.set_h(hu);
        g.set_seno(s);
        g.set_coseno(c);
        g.set_rotazione(r.angolo + 90.0 * f32::from(r.quarti));
        g.set_angolo(parametro_angolo(r.angolo));
        g.set_rapporto(scritta.into());
        g.set_voce(voce as i32);
        g.set_misure(scritta_misure(&r).into());
    }

    /// Cambia il riquadro in modifica con `f` e ridisegna.
    fn ritaglio_cambia(&self, f: impl FnOnce(&mut Ritaglio, u32, u32)) {
        {
            let mut st = self.ritaglio.borrow_mut();
            let (l, a) = st.originale;
            let Some(r) = st.in_modifica.as_mut() else {
                return;
            };
            f(r, l, a);
        }
        self.ritaglio_aggiorna();
    }
}

/// Collega i comandi della schermata (`Ritagliatore`) allo stato della sessione.
pub fn collega(ui: &Finestra, s: &Rc<Sessione>) {
    let g = ui.global::<Ritagliatore>();
    let dentro = s.clone();
    g.on_strumento_scelto(move |n| dentro.strumento_scelto(n));
    let dentro = s.clone();
    g.on_scarta(move || dentro.ritaglio_scarta());
    let dentro = s.clone();
    g.on_inizio(move |_| {
        let mut st = dentro.ritaglio.borrow_mut();
        st.inizio = st.in_modifica;
    });
    // lo scostamento arriva in pixel dell'anteprima: sulla foto intera sono 1/scala volte più grandi
    let dentro = s.clone();
    g.on_trascina(move |m, dx, dy| {
        let (partenza, f) = {
            let st = dentro.ritaglio.borrow();
            (st.inizio, st.scala())
        };
        if let Some(p) = partenza {
            dentro.ritaglio_cambia(|r, l, a| *r = trascina(&p, m, dx / f, dy / f, l, a));
        }
    });
    let dentro = s.clone();
    g.on_tasto(move |dx, dy, ridimensiona| {
        let f = dentro.ritaglio.borrow().scala();
        let m = if ridimensiona { 4 } else { 8 };
        dentro.ritaglio_cambia(|r, l, a| *r = trascina(r, m, dx / f, dy / f, l, a));
    });
    let dentro = s.clone();
    g.on_angolo_cambiato(move |v| {
        let v = (v * 10.0).round() / 10.0;
        dentro.ritaglio_cambia(|r, l, a| r.imposta_angolo(v, l, a));
    });
    let dentro = s.clone();
    g.on_scegli_rapporto(move |voce| {
        dentro.ritaglio_cambia(|r, l, a| {
            r.imposta_rapporto(rapporto_da_voce(voce as usize, l, a, r.quarti));
            r.riporta_dentro(l, a);
        });
    });
    let dentro = s.clone();
    g.on_scambia(move || dentro.ritaglio_cambia(scambia));
    let dentro = s.clone();
    g.on_ruota(move || dentro.ritaglio_cambia(|r, _, _| r.ruota(1)));
    let dentro = s.clone();
    g.on_ripristina(move || dentro.ritaglio_cambia(|r, l, a| *r = Ritaglio::intero(l, a)));
}

/// Apre lo strumento e imposta `Angolo`, `Rapporto` (la voce del menu), `Quarti` e, per ultimo, `Fine` come chi
/// usa i comandi (le catture automatiche lo usano al posto del mouse).
pub fn da_riga(ui: &Finestra, s: &Rc<Sessione>, riga: &str) {
    ui.set_strumento(1);
    s.strumento_scelto(1);
    let g = ui.global::<Ritagliatore>();
    for voce in riga.split(',').filter(|v| !v.is_empty()) {
        let (nome, numero) = voce.split_once('=').expect("--ritaglia vuole Nome=valore");
        let n: f32 = numero
            .replace(',', ".")
            .parse()
            .expect("valore non numerico");
        match nome {
            "Angolo" => g.invoke_angolo_cambiato(n),
            "Rapporto" => g.invoke_scegli_rapporto(n as i32),
            "Quarti" => (0..n as i32).for_each(|_| g.invoke_ruota()),
            // chiude lo strumento, come «Fine»: la foto esce ritagliata
            "Fine" => {
                ui.set_strumento(0);
                s.strumento_scelto(0);
            }
            altro => panic!("--ritaglia non conosce {altro}"),
        }
    }
}

#[cfg(test)]
mod prove {
    use super::*;

    const L: u32 = 3000;
    const A: u32 = 2000;

    fn vicini(a: f32, b: f32) -> bool {
        (a - b).abs() < 0.05
    }

    /// Un riquadro dritto (angolo 0), nel mezzo della foto.
    fn centrato(w: f32, h: f32) -> Ritaglio {
        Ritaglio {
            larghezza: w,
            altezza: h,
            ..Ritaglio::intero(L, A)
        }
    }

    #[test]
    fn spostare_porta_il_riquadro_dove_si_tira_e_non_lo_fa_uscire() {
        let r0 = centrato(1000.0, 600.0);
        let r = trascina(&r0, 8, 200.0, -100.0, L, A);
        assert!(vicini(r.cx, 1700.0) && vicini(r.cy, 900.0));
        assert_eq!((r.larghezza, r.altezza), (1000.0, 600.0));
        let r = trascina(&r0, 8, 9000.0, 9000.0, L, A);
        assert!(vicini(r.cx, 2500.0) && vicini(r.cy, 1700.0), "{r:?}");
        assert!(r.dentro(L, A));
    }

    #[test]
    fn un_angolo_tira_due_lati_e_tiene_fermo_quello_opposto() {
        let r0 = centrato(1000.0, 600.0); // da (1000, 700) a (2000, 1300)
        let r = trascina(&r0, 0, -100.0, -50.0, L, A); // angolo in alto a sinistra
        assert_eq!((r.larghezza, r.altezza), (1100.0, 650.0));
        assert!(vicini(r.cx - r.larghezza / 2.0, 900.0) && vicini(r.cy - r.altezza / 2.0, 650.0));
        assert!(vicini(r.cx + r.larghezza / 2.0, 2000.0) && vicini(r.cy + r.altezza / 2.0, 1300.0));
        // verso l'interno si stringe
        let r = trascina(&r0, 4, -300.0, -200.0, L, A);
        assert_eq!((r.larghezza, r.altezza), (700.0, 400.0));
        assert!(vicini(r.cx - r.larghezza / 2.0, 1000.0) && vicini(r.cy - r.altezza / 2.0, 700.0));
    }

    #[test]
    fn un_bordo_tira_un_lato_solo() {
        let r0 = centrato(1000.0, 600.0);
        let r = trascina(&r0, 3, 250.0, 999.0, L, A); // bordo destro: l'altezza non cambia
        assert_eq!((r.larghezza, r.altezza), (1250.0, 600.0));
        assert!(vicini(r.cx - r.larghezza / 2.0, 1000.0) && vicini(r.cy, 1000.0));
        let r = trascina(&r0, 1, 999.0, -150.0, L, A); // bordo alto
        assert_eq!((r.larghezza, r.altezza), (1000.0, 750.0));
        assert!(vicini(r.cy + r.altezza / 2.0, 1300.0));
    }

    #[test]
    fn con_rapporto_fisso_la_forma_non_cambia() {
        let mut r0 = centrato(1200.0, 800.0);
        r0.imposta_rapporto(Rapporto::Fisso(1.5));
        for (m, dx, dy) in [
            (0, -100.0, 40.0),
            (2, 90.0, -300.0),
            (4, -400.0, -10.0),
            (1, 0.0, -90.0),
            (7, -120.0, 50.0),
        ] {
            let r = trascina(&r0, m, dx, dy, L, A);
            assert!(vicini(r.larghezza / r.altezza, 1.5), "maniglia {m}: {r:?}");
            assert!(r.dentro(L, A));
        }
        // l'angolo segue il lato cresciuto di più
        let r = trascina(&r0, 4, 150.0, 0.0, L, A);
        assert!(vicini(r.larghezza, 1350.0));
    }

    #[test]
    fn il_riquadro_non_esce_dalla_foto_e_ne_tocca_il_bordo() {
        let r0 = centrato(1000.0, 600.0);
        let r = trascina(&r0, 3, 99_999.0, 0.0, L, A);
        assert!(r.dentro(L, A));
        assert!(
            (r.cx + r.larghezza / 2.0 - 3000.0).abs() < 0.6,
            "tocca il bordo: {r:?}"
        );
        assert!(
            vicini(r.cx - r.larghezza / 2.0, 1000.0),
            "il lato opposto non si muove"
        );
    }

    #[test]
    fn non_scende_sotto_il_lato_minimo() {
        let r = trascina(&centrato(1000.0, 600.0), 4, -99_999.0, -99_999.0, L, A);
        assert!(
            r.larghezza >= LATO_MIN - 0.01 && r.altezza >= LATO_MIN - 0.01,
            "{r:?}"
        );
    }

    #[test]
    fn con_angolo_e_quarti_il_gesto_segue_quello_che_si_vede() {
        // angolo 20°, un quarto di giro: tirare a destra nella finestra deve allargare il lato visibile
        let mut r0 = Ritaglio::massimo(L, A, 20.0, Rapporto::Libero);
        r0.larghezza *= 0.5;
        r0.altezza *= 0.5;
        r0.ruota(1);
        let (wo, ho) = (r0.altezza, r0.larghezza); // uscita: lati scambiati
        let r = trascina(&r0, 3, 40.0, 0.0, L, A);
        assert!(r.dentro(L, A));
        assert!(
            vicini(r.altezza, wo + 40.0) && vicini(r.larghezza, ho),
            "{r:?}"
        );
        // e il lato opposto sta fermo: lo si vede riportando i due centri nel riquadro dritto
        let (s, c) = (20.0_f32).to_radians().sin_cos();
        let dritto = |r: &Ritaglio| {
            // foto → riquadro dritto: angolo e poi quarto di giro orario, come la finestra
            let (x, y) = (r.cx - L as f32 / 2.0, r.cy - A as f32 / 2.0);
            let (x, y) = (c * x - s * y, s * x + c * y);
            (-y, x)
        };
        let (a0, a1) = (dritto(&r0), dritto(&r));
        assert!(
            vicini((a1.0 - r.altezza / 2.0) - (a0.0 - wo / 2.0), 0.0),
            "{a0:?} {a1:?}"
        );
    }

    #[test]
    fn i_rapporti_dal_menu_e_la_scritta() {
        let mut r = centrato(3000.0, 2000.0);
        r.imposta_rapporto(rapporto_da_voce(2, L, A, 0)); // 1 : 1
        assert!(vicini(r.larghezza, 2000.0) && vicini(r.altezza, 2000.0));
        assert_eq!(voce_di(&r, L, A), (2, "1 : 1".into()));
        r.imposta_rapporto(rapporto_da_voce(5, L, A, 0)); // 3 : 2
        assert_eq!(voce_di(&r, L, A), (5, "3 : 2".into()));
        scambia(&mut r, L, A);
        assert_eq!(voce_di(&r, L, A), (5, "2 : 3".into()));
        assert!(r.altezza > r.larghezza && r.dentro(L, A));
        let mut r = centrato(3000.0, 2000.0);
        r.imposta_rapporto(rapporto_da_voce(4, L, A, 0)); // 4 : 3
        r.ruota(1);
        assert_eq!(voce_di(&r, L, A), (4, "3 : 4".into()));
        assert_eq!(voce_di(&centrato(10.0, 10.0), L, A), (0, "Libero".into()));
        // «Originale» su una foto che non è un rapporto del menu
        let mut r = Ritaglio::intero(2400, 2000);
        r.imposta_rapporto(rapporto_da_voce(1, 2400, 2000, 0));
        assert_eq!(voce_di(&r, 2400, 2000), (1, "Originale".into()));
        // dopo un quarto di giro il menu dà il rapporto dell'uscita: 3 : 2 in piedi è un 2 : 3 per il motore
        assert_eq!(rapporto_da_voce(5, L, A, 1), Rapporto::Fisso(1.0 / 1.5));
    }

    #[test]
    fn mentre_lo_strumento_e_aperto_si_mostra_la_foto_intera() {
        let r = centrato(1000.0, 600.0);
        let mut st = Stato {
            applicato: Some(r),
            ..Default::default()
        };
        assert_eq!(st.da_mostrare(), Some(r));
        st.in_modifica = Some(centrato(500.0, 500.0));
        assert_eq!(st.da_mostrare(), None);
    }

    #[test]
    fn scambiare_su_libero_gira_i_lati() {
        let mut r = centrato(1200.0, 600.0);
        scambia(&mut r, L, A);
        assert_eq!((r.larghezza, r.altezza), (600.0, 1200.0));
        assert_eq!(r.rapporto, Rapporto::Libero);
    }

    #[test]
    fn le_misure_si_scrivono_con_il_punto_delle_migliaia() {
        assert_eq!(
            scritta_misure(&centrato(5588.0, 3725.0)),
            "5.588 × 3.725 px"
        );
        let mut r = centrato(5588.0, 3725.0);
        r.ruota(1);
        assert_eq!(scritta_misure(&r), "3.725 × 5.588 px");
    }
}
