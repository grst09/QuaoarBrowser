//! Quaoar: a sidebar-first browser on Chromium (CEF).
//!
//! Process model and macOS application setup follow the `cefsimple` example
//! from <https://github.com/tauri-apps/cef-rs> (Apache-2.0 OR MIT).

mod app;
mod handlers;
#[cfg(target_os = "macos")]
mod mac;
mod sandbox;
mod shell;

use cef::*;

fn main() {
    #[cfg(target_os = "macos")]
    let _loader = {
        let loader = library_loader::LibraryLoader::new(&std::env::current_exe().unwrap(), false);
        assert!(
            loader.load(),
            "failed to load the Chromium Embedded Framework"
        );
        loader
    };

    // Initialize the CEF API version.
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);

    #[cfg(target_os = "macos")]
    mac::setup_application();

    let args = args::Args::new();
    let Some(cmd_line) = args.as_cmd_line() else {
        eprintln!("failed to parse command line arguments");
        std::process::exit(1);
    };

    // Chromium re-launches this executable for its renderer, GPU and utility
    // processes (on Linux and Windows; macOS uses `quaoar_helper`).
    let ret = execute_process(Some(args.as_main_args()), None, std::ptr::null_mut());
    let is_browser_process = cmd_line.has_switch(Some(&CefString::from("type"))) != 1;
    if !is_browser_process {
        std::process::exit(ret);
    }
    assert_eq!(ret, -1, "cannot execute browser process");

    let data_dir = shell::data_dir();
    let mut app = app::QuaoarApp::new();
    let no_sandbox = match sandbox::check() {
        Ok(()) => 0,
        Err(reason) => {
            eprintln!("quaoar: running without Chromium's sandbox: {reason}");
            1
        }
    };
    let settings = Settings {
        no_sandbox,
        root_cache_path: CefString::from(data_dir.to_string_lossy().as_ref()),
        cache_path: CefString::from(data_dir.join("profile").to_string_lossy().as_ref()),
        ..Default::default()
    };
    if initialize(
        Some(args.as_main_args()),
        Some(&settings),
        Some(&mut app),
        std::ptr::null_mut(),
    ) != 1
    {
        // Already running with this profile: CEF passed our command line
        // (e.g. a link to open) to that instance. A normal, quiet exit.
        const PROCESS_NOTIFIED: i32 = 24; // CEF_RESULT_CODE_NORMAL_EXIT_PROCESS_NOTIFIED
        let code = get_exit_code();
        if code == PROCESS_NOTIFIED {
            std::process::exit(0);
        }
        eprintln!("quaoar: failed to start Chromium (CEF exit code {code})");
        std::process::exit(if code == 0 { 1 } else { code });
    }

    #[cfg(target_os = "macos")]
    let _delegate = mac::setup_app_delegate();
    #[cfg(target_os = "macos")]
    mac::setup_main_menu();

    run_message_loop();
    shell::save_session();
    shutdown();
}
