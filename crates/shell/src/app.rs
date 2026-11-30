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
            let url = command_line_get_global()
                .map(|cmd| CefString::from(&cmd.switch_value(Some(&CefString::from("url")))).to_string())
                .filter(|u| !u.is_empty());
            shell::start(url);
        }
    }
}
