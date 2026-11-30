//! macOS helper executable for Chromium's renderer, GPU and utility processes.
//! On other platforms the main `quaoar` binary serves this role and this
//! binary is unused.

#[cfg(target_os = "macos")]
fn main() {
    use cef::*;

    let args = args::Args::new();
    let loader = library_loader::LibraryLoader::new(&std::env::current_exe().unwrap(), true);
    assert!(loader.load());
    let _ = api_hash(sys::CEF_API_VERSION_LAST, 0);
    execute_process(
        Some(args.as_main_args()),
        None::<&mut App>,
        std::ptr::null_mut(),
    );
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("quaoar_helper is only used on macOS; run `quaoar` instead.");
    std::process::exit(1);
}
