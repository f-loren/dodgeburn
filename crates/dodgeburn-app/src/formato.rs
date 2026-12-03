//! Numeri come li scrive l'interfaccia (DESIGN.md §3): virgola decimale, segno meno vero, punto per le migliaia.

/// `segno`: il positivo porta il «+». Un valore che arrotondato fa zero si scrive «0», senza segno.
pub fn formatta(v: f32, decimali: usize, segno: bool, suffisso: &str) -> String {
    let t = format!("{:.*}", decimali, v.abs());
    let (intero, frazione) = t.split_once('.').unwrap_or((&t, ""));
    let mut cifre = String::new();
    for (i, c) in intero.chars().enumerate() {
        if i > 0 && (intero.len() - i) % 3 == 0 {
            cifre.push('.');
        }
        cifre.push(c);
    }
    let nullo = t.chars().all(|c| c == '0' || c == '.');
    if nullo {
        return format!("0{suffisso}");
    }
    let seg = match (v < 0.0, segno) {
        (true, _) => "−",
        (false, true) => "+",
        _ => "",
    };
    let virgola = if frazione.is_empty() { "" } else { "," };
    format!("{seg}{cifre}{virgola}{frazione}{suffisso}")
}

#[cfg(test)]
mod prove {
    use super::formatta;

    #[test]
    fn come_nei_mockup() {
        assert_eq!(formatta(0.35, 2, true, ""), "+0,35");
        assert_eq!(formatta(-38.0, 0, true, ""), "−38");
        assert_eq!(formatta(5350.0, 0, false, " K"), "5.350 K");
        assert_eq!(formatta(100.0, 0, false, "%"), "100%");
    }

    #[test]
    fn zero_senza_segno_anche_dopo_l_arrotondamento() {
        assert_eq!(formatta(0.0, 0, true, ""), "0");
        assert_eq!(formatta(-0.004, 2, true, ""), "0");
        assert_eq!(formatta(-0.0, 1, true, ""), "0");
    }

    #[test]
    fn migliaia() {
        assert_eq!(formatta(1_234_567.0, 0, false, ""), "1.234.567");
        assert_eq!(formatta(-12_000.0, 0, true, " K"), "−12.000 K");
        assert_eq!(formatta(999.0, 0, false, ""), "999");
    }
}
