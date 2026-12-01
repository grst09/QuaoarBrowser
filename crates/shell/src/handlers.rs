//! CEF callback objects. They hold no state of their own beyond a tab id and
//! forward everything to [`crate::shell`].

use cef::*;
use quaoar_core::TabId;

use crate::shell;

/// Prefix the sidebar page uses for messages to the browser process. Only
/// console messages from the sidebar's own client are interpreted, so web
/// pages cannot send commands this way.
const SIDEBAR_MSG_PREFIX: &str = "quaoar:";

#[cfg(target_os = "linux")]
type OsEvent<'a> = Option<&'a mut sys::XEvent>;
#[cfg(target_os = "windows")]
type OsEvent<'a> = Option<&'a mut MSG>;
#[cfg(target_os = "macos")]
type OsEvent = *mut u8;

const EVENTFLAG_SHIFT_DOWN: u32 = 1 << 1;
const EVENTFLAG_CONTROL_DOWN: u32 = 1 << 2;
const EVENTFLAG_ALT_DOWN: u32 = 1 << 3;
const EVENTFLAG_COMMAND_DOWN: u32 = 1 << 7;

/// Cmd on macOS, Ctrl elsewhere.
fn primary_flag() -> u32 {
    if cfg!(target_os = "macos") {
        EVENTFLAG_COMMAND_DOWN
    } else {
        EVENTFLAG_CONTROL_DOWN
    }
}

fn handle_shortcut(event: Option<&KeyEvent>) -> i32 {
    let Some(event) = event else { return 0 };
    if event.type_ != KeyEventType::RAWKEYDOWN {
        return 0;
    }
    let primary = event.modifiers & primary_flag() != 0;
    const VK_ESCAPE: i32 = 0x1B;
    if event.windows_key_code == VK_ESCAPE
        && event.modifiers & (primary_flag() | EVENTFLAG_ALT_DOWN) == 0
    {
        return shell::escape() as i32;
    }
    let shift = event.modifiers & EVENTFLAG_SHIFT_DOWN != 0;
    let alt = event.modifiers & EVENTFLAG_ALT_DOWN != 0;
    shell::shortcut(event.windows_key_code, primary, shift, alt) as i32
}

// ------------------------------------------------------------------ window

wrap_window_delegate! {
    pub struct MainWindowDelegate {}

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 1280, height: 820 }
        }

        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 640, height: 400 }
        }
    }

    impl PanelDelegate {}

    impl WindowDelegate {
        fn on_window_created(&self, window: Option<&mut Window>) {
            if let Some(window) = window {
                shell::on_window_created(window);
            }
        }

        fn can_close(&self, _window: Option<&mut Window>) -> i32 {
            shell::on_window_close_requested() as i32
        }

        fn window_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }

        fn on_window_bounds_changed(&self, _window: Option<&mut Window>, _new_bounds: Option<&Rect>) {
            shell::on_window_resized();
        }
    }
}

// Gives a view a fixed width (used for the sidebar).
wrap_browser_view_delegate! {
    pub struct FixedWidthViewDelegate {
        width: i32,
    }

    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: 600 }
        }

        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: self.width, height: 100 }
        }
    }

    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }
    }
}

wrap_browser_view_delegate! {
    pub struct TabViewDelegate {}

    // Small preferred/minimum sizes so split panes share the space evenly
    // through their layout flex instead of overflowing.
    impl ViewDelegate {
        fn preferred_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 100, height: 100 }
        }

        fn minimum_size(&self, _view: Option<&mut View>) -> Size {
            Size { width: 80, height: 60 }
        }
    }

    impl BrowserViewDelegate {
        fn browser_runtime_style(&self) -> RuntimeStyle {
            RuntimeStyle::ALLOY
        }
    }
}

// ----------------------------------------------------------------- sidebar

wrap_client! {
    pub struct SidebarClient;

    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(SidebarDisplayHandler::new())
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(CountingLifeSpanHandler::new(None, false))
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(ShortcutKeyboardHandler::new())
        }
    }
}

wrap_display_handler! {
    struct SidebarDisplayHandler;

    impl DisplayHandler {
        fn on_console_message(
            &self,
            _browser: Option<&mut Browser>,
            _level: LogSeverity,
            message: Option<&CefString>,
            _source: Option<&CefString>,
            _line: ::std::os::raw::c_int,
        ) -> ::std::os::raw::c_int {
            let message = message.map(CefString::to_string).unwrap_or_default();
            match message.strip_prefix(SIDEBAR_MSG_PREFIX) {
                Some(payload) => {
                    shell::sidebar_message(payload);
                    1
                }
                None => 0,
            }
        }
    }
}

// -------------------------------------------------------------------- tabs

wrap_client! {
    pub struct TabClient {
        tab: TabId,
    }

    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(TabDisplayHandler::new(self.tab))
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(CountingLifeSpanHandler::new(Some(self.tab), false))
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(ShortcutKeyboardHandler::new())
        }

        fn focus_handler(&self) -> Option<FocusHandler> {
            Some(TabFocusHandler::new(self.tab))
        }

        fn jsdialog_handler(&self) -> Option<JsdialogHandler> {
            Some(TabDialogHandler::new(self.tab))
        }
    }
}

wrap_jsdialog_handler! {
    struct TabDialogHandler {
        tab: TabId,
    }

    impl JsdialogHandler {
        fn on_before_unload_dialog(
            &self,
            _browser: Option<&mut Browser>,
            _message_text: Option<&CefString>,
            is_reload: ::std::os::raw::c_int,
            callback: Option<&mut JsdialogCallback>,
        ) -> ::std::os::raw::c_int {
            shell::on_before_unload(self.tab, is_reload != 0, callback.cloned()) as i32
        }
    }
}

wrap_focus_handler! {
    struct TabFocusHandler {
        tab: TabId,
    }

    impl FocusHandler {
        fn on_got_focus(&self, _browser: Option<&mut Browser>) {
            shell::on_tab_focused(self.tab);
        }
    }
}

wrap_display_handler! {
    struct TabDisplayHandler {
        tab: TabId,
    }

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            if frame.is_some_and(|f| f.is_main() != 0) {
                shell::on_address_change(self.tab, &url.map(CefString::to_string).unwrap_or_default());
            }
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            shell::on_title_change(self.tab, &title.map(CefString::to_string).unwrap_or_default());
        }

        fn on_favicon_urlchange(
            &self,
            _browser: Option<&mut Browser>,
            icon_urls: Option<&mut CefStringList>,
        ) {
            let first = icon_urls.and_then(|list| {
                // Re-wrap the borrowed list (no ownership change) to iterate it.
                let raw: *mut sys::_cef_string_list_t = list.into();
                CefStringList::from(raw).into_iter().next()
            });
            shell::on_favicon(self.tab, first);
        }
    }
}

wrap_life_span_handler! {
    struct CountingLifeSpanHandler {
        tab: Option<TabId>,
        is_peek: bool,
    }

    impl LifeSpanHandler {
        fn on_before_popup(
            &self,
            _browser: Option<&mut Browser>,
            _frame: Option<&mut Frame>,
            _popup_id: ::std::os::raw::c_int,
            target_url: Option<&CefString>,
            _target_frame_name: Option<&CefString>,
            _target_disposition: WindowOpenDisposition,
            _user_gesture: ::std::os::raw::c_int,
            _popup_features: Option<&PopupFeatures>,
            _window_info: Option<&mut WindowInfo>,
            _client: Option<&mut Option<Client>>,
            _settings: Option<&mut BrowserSettings>,
            _extra_info: Option<&mut Option<DictionaryValue>>,
            _no_javascript_access: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            // Popups and target=_blank links become regular tabs.
            if let Some(url) = target_url.map(CefString::to_string).filter(|u| !u.is_empty()) {
                shell::open_popup(self.tab, &url);
            }
            1
        }

        fn do_close(&self, _browser: Option<&mut Browser>) -> ::std::os::raw::c_int {
            match self.tab {
                Some(tab) => shell::tab_do_close(tab) as i32,
                None => 0,
            }
        }

        fn on_after_created(&self, browser: Option<&mut Browser>) {
            shell::on_browser_created(self.tab, self.is_peek, browser.cloned());
        }

        fn on_before_close(&self, browser: Option<&mut Browser>) {
            shell::on_browser_closed(self.tab, browser.cloned());
        }
    }
}

wrap_keyboard_handler! {
    struct ShortcutKeyboardHandler;

    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: OsEvent,
            _is_keyboard_shortcut: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            handle_shortcut(event)
        }
    }
}

// -------------------------------------------------------------------- peek

wrap_client! {
    pub struct PeekClient;

    impl Client {
        fn display_handler(&self) -> Option<DisplayHandler> {
            Some(PeekDisplayHandler::new())
        }

        fn life_span_handler(&self) -> Option<LifeSpanHandler> {
            Some(CountingLifeSpanHandler::new(None, true))
        }

        fn keyboard_handler(&self) -> Option<KeyboardHandler> {
            Some(PeekKeyboardHandler::new())
        }
    }
}

wrap_display_handler! {
    struct PeekDisplayHandler;

    impl DisplayHandler {
        fn on_address_change(
            &self,
            _browser: Option<&mut Browser>,
            frame: Option<&mut Frame>,
            url: Option<&CefString>,
        ) {
            if frame.is_some_and(|f| f.is_main() != 0) {
                shell::on_peek_change(url.map(CefString::to_string), None);
            }
        }

        fn on_title_change(&self, _browser: Option<&mut Browser>, title: Option<&CefString>) {
            shell::on_peek_change(None, title.map(CefString::to_string));
        }
    }
}

wrap_keyboard_handler! {
    struct PeekKeyboardHandler;

    impl KeyboardHandler {
        fn on_pre_key_event(
            &self,
            _browser: Option<&mut Browser>,
            event: Option<&KeyEvent>,
            _os_event: OsEvent,
            _is_keyboard_shortcut: Option<&mut ::std::os::raw::c_int>,
        ) -> ::std::os::raw::c_int {
            const VK_RETURN: i32 = 0x0D;
            const VK_ESCAPE: i32 = 0x1B;
            let Some(e) = event else { return 0 };
            if e.type_ != KeyEventType::RAWKEYDOWN {
                return 0;
            }
            let primary = e.modifiers & primary_flag() != 0;
            match (primary, e.windows_key_code) {
                (false, VK_ESCAPE) => shell::close_peek(),
                (true, k) if k == 'W' as i32 => shell::close_peek(),
                (true, VK_RETURN) => shell::promote_peek(),
                _ => return handle_shortcut(event),
            }
            1
        }
    }
}

// ------------------------------------------------------------------- tasks

wrap_task! {
    pub struct ArchiveTick;

    impl Task {
        fn execute(&self) {
            shell::archive_tick();
        }
    }
}
