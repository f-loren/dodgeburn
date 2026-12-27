//! Cmd+Q, «Esci» dal Dock e lo spegnimento del Mac: AppKit chiude il processo da `terminate:`, senza passare dalla
//! richiesta di chiusura della finestra e senza tornare da `ui.run()`. winit non risponde a
//! `applicationShouldTerminate:`: la si aggiunge al suo delegato, e chiede la stessa cosa della chiusura.

use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
use objc2::{class, ffi, msg_send, sel};
use std::cell::RefCell;

thread_local! {
    static ESCI: RefCell<Option<Box<dyn Fn() -> bool>>> = const { RefCell::new(None) };
}

/// La risposta ad AppKit: 1 (`NSTerminateNow`) o 0 (`NSTerminateCancel`).
unsafe extern "C-unwind" fn deve_terminare(
    _: *mut AnyObject,
    _: Sel,
    app: *mut AnyObject,
) -> usize {
    let si = ESCI.with_borrow(|f| f.as_ref().is_none_or(|f| f()));
    if !si {
        // la domanda va vista: con l'app nascosta (Cmd+H) o dietro un'altra, Esci sembrerebbe non fare niente
        // SAFETY: `app` è la NSApplication che sta chiedendo, sul thread principale
        unsafe {
            let _: () = msg_send![app, unhide: std::ptr::null_mut::<AnyObject>()];
            let _: () = msg_send![app, activateIgnoringOtherApps: true];
        }
    }
    usize::from(si)
}

/// Da chiamare sul thread principale dopo aver creato la finestra (il delegato lo mette il ciclo di winit).
/// `puo_chiudere` dice se l'app può terminare.
pub fn intercetta_esci(puo_chiudere: impl Fn() -> bool + 'static) {
    ESCI.set(Some(Box::new(puo_chiudere)));
    // SAFETY: si aggiunge alla classe del delegato un metodo che non ha, con la firma di
    // `applicationShouldTerminate:` (NSUInteger, self, _cmd, NSApplication).
    let aggiunto = unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegato: *mut AnyObject = msg_send![app, delegate];
        delegato.as_ref().is_some_and(|d| {
            let classe: *const AnyClass = d.class();
            let metodo: Imp = std::mem::transmute(
                deve_terminare
                    as unsafe extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize,
            );
            let aggiunto = ffi::class_addMethod(
                classe.cast_mut(),
                sel!(applicationShouldTerminate:),
                metodo,
                c"Q@:@".as_ptr(),
            )
            .as_bool();
            // AppKit può aver annotato i metodi del delegato quando lo ha ricevuto: lo si toglie e rimette perché
            // li riguardi (NSApplication non lo trattiene, lo tiene vivo winit)
            let _: () = msg_send![app, setDelegate: std::ptr::null_mut::<AnyObject>()];
            let _: () = msg_send![app, setDelegate: delegato];
            aggiunto
        })
    };
    if !aggiunto {
        eprintln!("avviso: Esci non passa dalla chiusura, le modifiche in attesa possono perdersi");
    }
}
