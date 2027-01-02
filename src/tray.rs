//! Keep AppKit callbacks separate from GPUI's borrow of the main thread.
use objc2::{AnyThread, MainThreadOnly, define_class, msg_send, rc::Retained, sel};
use objc2_app_kit::{
    NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{MainThreadMarker, NSData, NSObject, NSSize, ns_string};
use std::cell::Cell;

#[derive(Clone, Copy)]
pub enum Command {
    About,
    Show,
    Hide,
    Fullscreen,
    Quit,
}
thread_local! { static REQUEST: Cell<Option<Command>> = const { Cell::new(None) }; }

pub fn request_show() {
    REQUEST.set(Some(Command::Show));
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. AppKit sends these
    // target-action selectors on the main thread with the menu item as sender.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[name = "BTrackTrayActions"]
    struct Actions;

    impl Actions {
        #[unsafe(method(aboutStudio:))]
        fn about(&self, _: &NSMenuItem) { REQUEST.set(Some(Command::About)); }
        #[unsafe(method(showStudio:))]
        fn show(&self, _: &NSMenuItem) { request_show(); }
        #[unsafe(method(hideStudio:))]
        fn hide(&self, _: &NSMenuItem) { REQUEST.set(Some(Command::Hide)); }
        #[unsafe(method(fullscreenStudio:))]
        fn fullscreen(&self, _: &NSMenuItem) { REQUEST.set(Some(Command::Fullscreen)); }
        #[unsafe(method(quitStudio:))]
        fn quit(&self, _: &NSMenuItem) { REQUEST.set(Some(Command::Quit)); }
    }
);

pub struct Tray {
    item: Retained<NSStatusItem>,
    _target: Retained<Actions>,
}
impl Tray {
    pub fn new() -> Self {
        let mtm = MainThreadMarker::new().expect("AppKit main thread");
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = item.button(mtm) {
            let name = ns_string!("BTrack Studio");
            let data = NSData::with_bytes(include_bytes!("../assets/Tray@2x.png"));
            if let Some(icon) = NSImage::initWithData(NSImage::alloc(), &data) {
                icon.setSize(NSSize::new(20., 18.));
                icon.setTemplate(true);
                button.setImage(Some(&icon));
            } else {
                button.setTitle(ns_string!("BT"));
            }
            button.setToolTip(Some(name));
        }
        let menu = NSMenu::new(mtm);
        // SAFETY: NSObject's default initializer, no additional ivars.
        let target: Retained<Actions> = unsafe { msg_send![Actions::alloc(mtm), init] };
        for (title, action) in [
            (ns_string!("Показать BTrack Studio"), sel!(showStudio:)),
            (ns_string!("Скрыть окно"), sel!(hideStudio:)),
            (
                ns_string!("Войти или выйти из полноэкранного режима"),
                sel!(fullscreenStudio:),
            ),
            (ns_string!("О программе"), sel!(aboutStudio:)),
            (ns_string!("Завершить BTrack Studio"), sel!(quitStudio:)),
        ] {
            if action == sel!(quitStudio:) {
                menu.addItem(&NSMenuItem::separatorItem(mtm));
            }
            // SAFETY: all selectors above are implemented by the retained target.
            unsafe {
                let entry =
                    menu.addItemWithTitle_action_keyEquivalent(title, Some(action), ns_string!(""));
                entry.setTarget(Some(&target));
            }
        }
        item.setMenu(Some(&menu));
        Self {
            item,
            _target: target,
        }
    }
}
impl Drop for Tray {
    fn drop(&mut self) {
        NSStatusBar::systemStatusBar().removeStatusItem(&self.item);
    }
}

pub fn dispatch(cx: &mut gpui::App) {
    match REQUEST.take() {
        Some(Command::Quit) => cx.dispatch_action(&crate::QuitStudio),
        Some(Command::Hide) => cx.hide(),
        Some(command) => {
            cx.activate(true);
            if let Some(handle) = cx.windows().first() {
                let _ = handle.update(cx, |_, window, cx| {
                    window.activate_window();
                    if matches!(command, Command::Fullscreen) {
                        window.toggle_fullscreen();
                    } else if matches!(command, Command::About) {
                        window.dispatch_action(Box::new(crate::AboutStudio), cx);
                    }
                });
            }
        }
        None => {}
    }
}
