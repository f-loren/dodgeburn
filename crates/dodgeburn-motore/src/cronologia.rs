//! La cronologia dell'annulla (SPEC §3.6): una fila di istantanee dello stato di una foto (la ricetta), con quella
//! corrente in mezzo. Vale per la sessione e non si salva nel file (S6). Tiene almeno 100 passi.
//! Un gesto continuo, come trascinare un cursore, è un passo solo: le registrazioni dello stesso gesto a meno di
//! `UNIONE` una dall'altra prendono il posto della precedente.
//! shortcut: le istantanee sono copie intere (i livelli di pixel dividono la loro immagine, le maschere a pennello
//! no); con le piastrelle condivise (§3.6) arriveranno insieme alle pennellate.

use std::time::{Duration, Instant};

/// Quanti passi si possono annullare.
pub const PASSI: usize = 100;
/// Fra due registrazioni dello stesso gesto, al più così tanto perché siano un passo solo.
pub const UNIONE: Duration = Duration::from_millis(1000);

pub struct Cronologia<T> {
    /// dal più vecchio al più nuovo; `stati[corrente]` è lo stato di adesso
    stati: Vec<T>,
    corrente: usize,
    /// il gesto dell'ultima registrazione e quando
    ultimo: Option<(String, Instant)>,
}

impl<T: Clone + PartialEq> Cronologia<T> {
    pub fn nuova(iniziale: T) -> Self {
        Self {
            stati: vec![iniziale],
            corrente: 0,
            ultimo: None,
        }
    }

    pub fn corrente(&self) -> &T {
        &self.stati[self.corrente]
    }

    pub fn puo_annullare(&self) -> bool {
        self.corrente > 0
    }

    pub fn puo_ripetere(&self) -> bool {
        self.corrente + 1 < self.stati.len()
    }

    /// Registra il nuovo stato; dice se è cambiato qualcosa. Uguale a quello di adesso non è un passo. Quello che si
    /// poteva ripetere si perde. Con `gesto`, una registrazione dello stesso gesto a meno di `UNIONE` dall'ultima
    /// prende il posto del passo.
    pub fn registra(&mut self, stato: T, gesto: Option<&str>, adesso: Instant) -> bool {
        if stato == *self.corrente() {
            return false;
        }
        self.stati.truncate(self.corrente + 1);
        let unisci = match (&self.ultimo, gesto) {
            (Some((g, t)), Some(nuovo)) => {
                g == nuovo && adesso.saturating_duration_since(*t) <= UNIONE && self.corrente > 0
            }
            _ => false,
        };
        if unisci {
            self.stati[self.corrente] = stato;
            // il cursore è tornato dov'era prima del gesto: nessun passo
            if self.stati[self.corrente - 1] == self.stati[self.corrente] {
                self.stati.pop();
                self.corrente -= 1;
            }
        } else {
            self.stati.push(stato);
            self.corrente += 1;
            if self.stati.len() > PASSI + 1 {
                self.stati.remove(0);
                self.corrente -= 1;
            }
        }
        self.ultimo = gesto.map(|g| (g.to_owned(), adesso));
        true
    }

    /// Torna allo stato di prima, se c'è.
    pub fn annulla(&mut self) -> Option<&T> {
        self.ultimo = None;
        let c = self.corrente.checked_sub(1)?;
        self.corrente = c;
        Some(&self.stati[c])
    }

    pub fn ripeti(&mut self) -> Option<&T> {
        self.ultimo = None;
        self.puo_ripetere().then(|| {
            self.corrente += 1;
            &self.stati[self.corrente]
        })
    }
}

#[cfg(test)]
mod prove {
    use super::*;

    fn dopo(t: Instant, ms: u64) -> Instant {
        t + Duration::from_millis(ms)
    }

    #[test]
    fn annulla_e_ripeti_ogni_passo() {
        let t = Instant::now();
        let mut c = Cronologia::nuova(0);
        for v in 1..=3 {
            c.registra(v, None, t);
        }
        assert_eq!(c.annulla(), Some(&2));
        assert_eq!(c.annulla(), Some(&1));
        assert_eq!(c.annulla(), Some(&0));
        assert_eq!(c.annulla(), None);
        assert!(!c.puo_annullare() && c.puo_ripetere());
        assert_eq!(c.ripeti(), Some(&1));
        assert_eq!(c.ripeti(), Some(&2));
        assert_eq!(c.ripeti(), Some(&3));
        assert_eq!(c.ripeti(), None);
        assert_eq!(*c.corrente(), 3);
    }

    #[test]
    fn una_modifica_dopo_un_annulla_butta_quello_che_si_poteva_ripetere() {
        let t = Instant::now();
        let mut c = Cronologia::nuova(0);
        c.registra(1, None, t);
        c.registra(2, None, t);
        c.annulla();
        c.registra(9, None, t);
        assert!(!c.puo_ripetere());
        assert_eq!(c.annulla(), Some(&1));
    }

    #[test]
    fn uno_stato_uguale_non_e_un_passo() {
        let t = Instant::now();
        let mut c = Cronologia::nuova(5);
        assert!(!c.registra(5, None, t));
        assert!(!c.puo_annullare());
    }

    #[test]
    fn un_gesto_continuo_e_un_passo_solo() {
        let t = Instant::now();
        let mut c = Cronologia::nuova(0);
        for (v, ms) in [(1, 0), (2, 100), (3, 200), (4, 900)] {
            c.registra(v, Some("Esposizione"), dopo(t, ms));
        }
        assert_eq!(c.annulla(), Some(&0), "tutto il trascinamento in un passo");
        assert_eq!(c.ripeti(), Some(&4));
        // un altro cursore, o la stessa mossa dopo una pausa, è un altro passo
        c.registra(5, Some("Ombre"), dopo(t, 1000));
        c.registra(6, Some("Ombre"), dopo(t, 5000));
        assert_eq!(c.annulla(), Some(&5));
        assert_eq!(c.annulla(), Some(&4));
    }

    #[test]
    fn dopo_un_annulla_il_gesto_non_si_unisce_al_passo_vecchio() {
        let t = Instant::now();
        let mut c = Cronologia::nuova(0);
        c.registra(1, Some("a"), t);
        c.registra(2, Some("a"), dopo(t, 10));
        c.annulla();
        c.registra(3, Some("a"), dopo(t, 20));
        assert_eq!(c.annulla(), Some(&0));
    }

    #[test]
    fn un_gesto_che_torna_al_punto_di_partenza_non_lascia_un_passo() {
        let t = Instant::now();
        let mut c = Cronologia::nuova(0);
        c.registra(1, Some("a"), t);
        c.registra(0, Some("a"), dopo(t, 50));
        assert!(!c.puo_annullare());
        assert_eq!(*c.corrente(), 0);
    }

    /// L9: 101 modifiche e 100 annulla tornano allo stato dopo la prima.
    #[test]
    fn cento_passi_si_annullano_e_il_centunesimo_no() {
        let t = Instant::now();
        let mut c = Cronologia::nuova(0);
        for v in 1..=101 {
            c.registra(v, None, t);
        }
        for _ in 0..PASSI {
            assert!(c.annulla().is_some());
        }
        assert_eq!(*c.corrente(), 1);
        assert_eq!(c.annulla(), None);
        for _ in 0..PASSI {
            c.ripeti();
        }
        assert_eq!(*c.corrente(), 101);
    }
}
