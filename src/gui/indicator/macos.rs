//! The menu bar item stays accessible while the window is hidden.
use eframe::CreationContext;
use objc2::{
    DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, rc::Retained,
    runtime::AnyObject, sel,
};
use objc2_app_kit::{
    NSApplication, NSCellImagePosition, NSFont, NSImage, NSMenu, NSMenuItem, NSStatusBar,
    NSStatusItem, NSVariableStatusItemLength, NSWindow,
};
use objc2_foundation::{NSObject, NSString, ns_string};

use super::{Item, Stage, minutes};

define_class!(
    // SAFETY: NSObject allows subclassing. All access is on the AppKit thread.
    #[unsafe(super = NSObject)]
    #[thread_kind = MainThreadOnly]
    #[ivars = Option<Retained<NSWindow>>]
    struct DropsStatusTarget;

    impl DropsStatusTarget {
        // SAFETY: Standard one-argument AppKit target/action signature.
        #[unsafe(method(showDrops:))]
        fn show_drops(&self, _sender: Option<&AnyObject>) {
            self.reopen();
            super::reopened(false);
        }

        #[unsafe(method(quitDrops:))]
        fn quit_drops(&self, _sender: Option<&AnyObject>) {
            // Restore first so winit processes the close even while occluded.
            self.reopen();
            super::reopened(true);
        }
    }
);

impl DropsStatusTarget {
    fn reopen(&self) {
        let app = NSApplication::sharedApplication(self.mtm());
        app.unhide(None);
        if objc2::available!(macos = 14.0) {
            app.activate();
        }
        if let Some(window) = self.ivars() {
            if window.isMiniaturized() {
                window.deminiaturize(None);
            }
            window.makeKeyAndOrderFront(None);
        }
    }

    fn attach(&self) -> Retained<NSStatusItem> {
        let status =
            NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
        let Some(button) = status.button(self.mtm()) else {
            return status;
        };
        if objc2::available!(macos = 11.0)
            && let Some(image) = NSImage::imageWithSystemSymbolName_accessibilityDescription(
                ns_string!("gift"),
                Some(ns_string!("Twitch Drops")),
            )
        {
            image.setTemplate(true);
            button.setImage(Some(&image));
            button.setImagePosition(NSCellImagePosition::ImageLeading);
        }
        // Keep the menu bar still when the minutes change.
        let size = NSFont::menuBarFontOfSize(0.).pointSize();
        button.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
            size, 0.,
        )));
        status
    }

    fn menu(&self, item: &Item) -> Retained<NSMenu> {
        let main = self.mtm();
        let menu = NSMenu::new(main);
        menu.setAutoenablesItems(false);
        let context = NSString::from_str(&item.context);
        let header = if objc2::available!(macos = 14.0) {
            NSMenuItem::sectionHeaderWithTitle(&context, main)
        } else {
            let header = NSMenuItem::new(main);
            header.setTitle(&context);
            header.setEnabled(false);
            header
        };
        menu.addItem(&header);
        let summary = NSMenuItem::new(main);
        summary.setTitle(&NSString::from_str(&item.summary));
        summary.setEnabled(false);
        menu.addItem(&summary);
        menu.addItem(&NSMenuItem::separatorItem(main));
        let open = NSMenuItem::new(main);
        open.setTitle(ns_string!("Открыть Drops"));
        // SAFETY: The retained DropsStatusTarget implements showDrops: above.
        unsafe {
            open.setTarget(Some(self));
            open.setAction(Some(sel!(showDrops:)));
        }
        open.setEnabled(true);
        menu.addItem(&open);
        let quit = NSMenuItem::new(main);
        quit.setTitle(ns_string!("Завершить Drops"));
        // SAFETY: The retained DropsStatusTarget implements quitDrops: above.
        unsafe {
            quit.setTarget(Some(self));
            quit.setAction(Some(sel!(quitDrops:)));
        }
        quit.setEnabled(true);
        menu.addItem(&quit);
        menu
    }
}

pub(super) struct Indicator {
    status: Option<Retained<NSStatusItem>>,
    // NSMenuItem only has a weak reference to its action target.
    target: Retained<DropsStatusTarget>,
}

impl Indicator {
    pub(super) fn new(cc: &CreationContext<'_>) -> Self {
        let main = MainThreadMarker::new().expect("AppKit must run on the main thread");
        let target = DropsStatusTarget::alloc(main).set_ivars(super::super::window::native(cc));
        // SAFETY: The superclass is NSObject and init takes no arguments.
        let target = unsafe { msg_send![super(target), init] };
        Self {
            status: None,
            target,
        }
    }

    pub(super) fn update(&mut self, item: Option<&Item>) -> bool {
        let Some(item) = item else {
            self.remove();
            return false;
        };
        let status = self.status.get_or_insert_with(|| self.target.attach());
        status.setMenu(Some(&self.target.menu(item)));
        if let Some(button) = status.button(self.target.mtm()) {
            let title = match item.stage {
                Stage::Idle if button.image().is_some() => String::new(),
                Stage::Idle => "Drops".into(),
                Stage::Watching(left) => minutes(left),
                Stage::Ready => "Готово".into(),
                Stage::Waiting => "Ожидание".into(),
                Stage::Error => "Ошибка".into(),
            };
            button.setTitle(&NSString::from_str(&title));
            button.setToolTip(Some(&NSString::from_str(&item.tooltip())));
            return self.target.ivars().is_some();
        }
        false
    }

    fn remove(&mut self) {
        if let Some(status) = self.status.take() {
            NSStatusBar::systemStatusBar().removeStatusItem(&status);
        }
    }
}

impl Drop for Indicator {
    fn drop(&mut self) {
        self.remove();
    }
}
