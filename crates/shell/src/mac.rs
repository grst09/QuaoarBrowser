//! macOS application setup: CEF needs an `NSApplication` subclass that
//! implements its `CefAppProtocol`. Adapted from the `cefsimple` example in
//! <https://github.com/tauri-apps/cef-rs> (Apache-2.0 OR MIT).

use cef::application_mac::{CefAppProtocol, CrAppControlProtocol, CrAppProtocol};
use objc2::{
    ClassType, DefinedClass, MainThreadMarker, MainThreadOnly, define_class, extern_methods,
    msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject},
};
use objc2_app_kit::{
    NSApp, NSApplication, NSApplicationDelegate, NSApplicationTerminateReply, NSEvent,
};
use std::cell::Cell;

define_class! {
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    pub struct QuaoarAppDelegate;

    unsafe impl NSObjectProtocol for QuaoarAppDelegate {}

    unsafe impl NSApplicationDelegate for QuaoarAppDelegate {
        #[unsafe(method(applicationShouldTerminate:))]
        unsafe fn application_should_terminate(&self, _sender: &NSApplication) -> NSApplicationTerminateReply {
            NSApplicationTerminateReply::TerminateNow
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        unsafe fn application_supports_secure_restorable_state(&self, _sender: &NSApplication) -> Bool {
            Bool::YES
        }
    }
}

impl QuaoarAppDelegate {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = QuaoarAppDelegate::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

#[derive(Default)]
pub struct QuaoarApplicationIvars {
    handling_send_event: Cell<Bool>,
}

define_class!(
    #[unsafe(super(NSApplication))]
    #[ivars = QuaoarApplicationIvars]
    pub struct QuaoarApplication;

    impl QuaoarApplication {
        #[unsafe(method(sendEvent:))]
        unsafe fn send_event(&self, event: &NSEvent) {
            let was_sending_event = self.is_handling_send_event();
            if !was_sending_event {
                self.set_handling_send_event(true);
            }
            let _: () = msg_send![super(self), sendEvent: event];
            if !was_sending_event {
                self.set_handling_send_event(false);
            }
        }

        /// Chromium must leave the run loop to shut down cleanly, so Quit
        /// closes every browser instead of calling exit().
        #[unsafe(method(terminate:))]
        unsafe fn terminate(&self, _sender: &AnyObject) {
            crate::shell::on_window_close_requested();
        }
    }

    unsafe impl CrAppControlProtocol for QuaoarApplication {
        #[unsafe(method(setHandlingSendEvent:))]
        unsafe fn _set_handling_send_event(&self, handling_send_event: Bool) {
            self.ivars().handling_send_event.set(handling_send_event);
        }
    }

    unsafe impl CrAppProtocol for QuaoarApplication {
        #[unsafe(method(isHandlingSendEvent))]
        unsafe fn _is_handling_send_event(&self) -> Bool {
            self.ivars().handling_send_event.get()
        }
    }

    unsafe impl CefAppProtocol for QuaoarApplication {}
);

impl QuaoarApplication {
    extern_methods! {
        #[unsafe(method(sharedApplication))]
        fn shared_application() -> Retained<Self>;

        #[unsafe(method(setHandlingSendEvent:))]
        fn set_handling_send_event(&self, handling_send_event: bool);

        #[unsafe(method(isHandlingSendEvent))]
        fn is_handling_send_event(&self) -> bool;
    }
}

/// Must run before anything touches `NSApp`.
pub fn setup_application() {
    let _ = QuaoarApplication::shared_application();
    let mtm = MainThreadMarker::new().expect("not on the main thread");
    assert!(NSApp(mtm).isKindOfClass(QuaoarApplication::class()));
}

/// The menu bar. Besides Quit, it's what makes Cmd+C/V/X/A/Z work in text
/// fields: macOS delivers those through menu items to the first responder
/// (Chromium's view), so without an Edit menu they do nothing.
pub fn setup_main_menu() {
    use objc2::sel;
    use objc2_app_kit::{NSEventModifierFlags, NSMenu, NSMenuItem};
    use objc2_foundation::NSString;

    let mtm = MainThreadMarker::new().expect("not on the main thread");
    let item = |title: &str, action: Option<objc2::runtime::Sel>, key: &str| unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            action,
            &NSString::from_str(key),
        )
    };
    let submenu = |title: &str, items: Vec<Retained<NSMenuItem>>| {
        let menu = NSMenu::new(mtm);
        menu.setTitle(&NSString::from_str(title));
        for i in &items {
            menu.addItem(i);
        }
        let holder = item(title, None, "");
        holder.setSubmenu(Some(&menu));
        holder
    };

    let hide_others = item("Hide Others", Some(sel!(hideOtherApplications:)), "h");
    hide_others
        .setKeyEquivalentModifierMask(NSEventModifierFlags::Option | NSEventModifierFlags::Command);
    let app_menu = submenu(
        "Quaoar",
        vec![
            item(
                "About Quaoar",
                Some(sel!(orderFrontStandardAboutPanel:)),
                "",
            ),
            NSMenuItem::separatorItem(mtm),
            item("Hide Quaoar", Some(sel!(hide:)), "h"),
            hide_others,
            item("Show All", Some(sel!(unhideAllApplications:)), ""),
            NSMenuItem::separatorItem(mtm),
            item("Quit Quaoar", Some(sel!(terminate:)), "q"),
        ],
    );
    // Uppercase key equivalents imply Shift (Cmd+Shift+Z).
    let edit_menu = submenu(
        "Edit",
        vec![
            item("Undo", Some(sel!(undo:)), "z"),
            item("Redo", Some(sel!(redo:)), "Z"),
            NSMenuItem::separatorItem(mtm),
            item("Cut", Some(sel!(cut:)), "x"),
            item("Copy", Some(sel!(copy:)), "c"),
            item("Paste", Some(sel!(paste:)), "v"),
            item("Select All", Some(sel!(selectAll:)), "a"),
        ],
    );
    let window_menu = submenu(
        "Window",
        vec![
            item("Minimize", Some(sel!(performMiniaturize:)), "m"),
            item("Zoom", Some(sel!(performZoom:)), ""),
        ],
    );

    let bar = NSMenu::new(mtm);
    bar.addItem(&app_menu);
    bar.addItem(&edit_menu);
    bar.addItem(&window_menu);
    NSApp(mtm).setMainMenu(Some(&bar));
}

pub fn setup_app_delegate() -> Retained<QuaoarAppDelegate> {
    let mtm = MainThreadMarker::new().expect("not on the main thread");
    let delegate = QuaoarAppDelegate::new(mtm);
    let proto = ProtocolObject::<dyn NSApplicationDelegate>::from_retained(delegate.clone());
    NSApp(mtm).setDelegate(Some(&proto));
    delegate
}
