use cef::*;

use crate::shell;

wrap_app! {
    pub struct QuaoarApp;

    impl App {
        fn on_before_command_line_processing(
            &self,
            process_type: Option<&CefString>,
            command_line: Option<&mut CommandLine>,
        ) {
            // Only the browser process gets an empty process type.
            let is_browser = process_type.map(|t| t.to_string().is_empty()).unwrap_or(true);
            if let (true, Some(cmd)) = (is_browser, command_line) {
                // Keep Chromium's own first-run / default-browser prompts out of the way.
                cmd.append_switch(Some(&CefString::from("no-first-run")));
                cmd.append_switch(Some(&CefString::from("no-default-browser-check")));
            }
        }

        fn browser_process_handler(&self) -> Option<BrowserProcessHandler> {
            Some(QuaoarBrowserProcessHandler::new())
        }
    }
}

wrap_browser_process_handler! {
    struct QuaoarBrowserProcessHandler;

    impl BrowserProcessHandler {
        fn on_context_initialized(&self) {
            debug_assert_ne!(currently_on(ThreadId::UI), 0);
            let url = command_line_get_global().and_then(|cmd| url_from(&cmd));
            shell::start(url);
        }

        /// Quaoar was launched again (e.g. a link clicked in another app)
        /// while already running with the same profile: open the link here
        /// instead of starting a second browser on the same profile.
        fn on_already_running_app_relaunch(
            &self,
            command_line: Option<&mut CommandLine>,
            _current_directory: Option<&CefString>,
        ) -> ::std::os::raw::c_int {
            let url = command_line.and_then(|cmd| url_from(cmd));
            shell::relaunched(url);
            1
        }
    }
}

/// The page to open: `--url=…`, or the first plain argument (how desktop
/// environments pass links: `quaoar https://example.com`).
fn url_from(cmd: &CommandLine) -> Option<String> {
    let switch = CefString::from(&cmd.switch_value(Some(&CefString::from("url")))).to_string();
    if !switch.is_empty() {
        return Some(switch);
    }
    let mut args = CefStringList::new();
    cmd.arguments(Some(&mut args));
    args.into_iter()
        .map(|a| a.trim().to_string())
        .find(|a| !a.is_empty())
}
