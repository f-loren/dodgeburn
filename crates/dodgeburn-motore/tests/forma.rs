//! Prove sulla forma del codice (P7, S9 della SPEC): il motore non conosce interfaccia né
//! riga di comando, e in tutto il progetto c'è una sola versione di wgpu.

use std::process::Command;

fn albero(args: &[&str]) -> String {
    let cargo = std::env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    let out = Command::new(cargo)
        .args(["tree", "--prefix", "none", "--edges", "normal,build"])
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo tree non parte");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn il_motore_non_dipende_dall_interfaccia() {
    let t = albero(&["-p", "dodgeburn-motore"]);
    for vietato in ["slint", "winit", "skia", "dodgeburn-app", "dodgeburn-cli"] {
        assert!(
            !t.lines().any(|l| l.starts_with(vietato)),
            "il motore dipende da {vietato}"
        );
    }
}

#[test]
fn una_sola_versione_di_wgpu() {
    let t = albero(&["--workspace"]);
    let mut v: Vec<&str> = t
        .lines()
        .filter(|l| l.starts_with("wgpu v"))
        .map(|l| l.split_whitespace().nth(1).unwrap())
        .collect();
    v.sort();
    v.dedup();
    assert_eq!(v.len(), 1, "versioni di wgpu: {v:?}");
}
