//! Decides whether Chromium's sandbox can be used.
//!
//! On Linux the sandbox isolates renderer processes using unprivileged user
//! namespaces (or, failing that, the setuid `chrome-sandbox` helper). It is
//! on whenever one of those works. It's off, with a warning, when:
//! - running as root (Chromium refuses to start sandboxed as root),
//! - user namespaces are unavailable and `chrome-sandbox` isn't setuid root
//!   (e.g. Ubuntu 24.04's AppArmor restriction), or
//! - `QUAOAR_NO_SANDBOX` is set.
//!
//! macOS and Windows need extra setup (the sandbox feature and its helper /
//! bootstrap executables) that isn't done yet, so they run without it.

/// `Ok` to run sandboxed, or the reason it's off.
pub fn check() -> Result<(), String> {
    if std::env::var_os("QUAOAR_NO_SANDBOX").is_some() {
        return Err("QUAOAR_NO_SANDBOX is set".into());
    }
    if !cfg!(target_os = "linux") {
        return Err("not yet set up on this platform".into());
    }
    #[cfg(target_os = "linux")]
    {
        // SAFETY: geteuid has no preconditions.
        if unsafe { libc::geteuid() } == 0 {
            return Err("running as root".into());
        }
        if !user_namespaces_allowed() && !setuid_helper_ready() {
            return Err(
                "user namespaces are restricted and chrome-sandbox is not setuid root \
                 (on Ubuntu 24.04+: run `sudo chown root:root chrome-sandbox && sudo chmod 4755 \
                 chrome-sandbox` next to libcef.so, or allow user namespaces)"
                    .into(),
            );
        }
    }
    Ok(())
}

#[cfg(target_os = "linux")]
fn read_flag(path: &str) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

#[cfg(target_os = "linux")]
fn user_namespaces_allowed() -> bool {
    let disabled = read_flag("/proc/sys/kernel/unprivileged_userns_clone") == Some(0)
        || read_flag("/proc/sys/user/max_user_namespaces") == Some(0)
        || read_flag("/proc/sys/kernel/apparmor_restrict_unprivileged_userns") == Some(1);
    !disabled
}

/// The setuid helper Chromium falls back to, next to libcef.so (found via
/// the library search path) or next to the executable.
#[cfg(target_os = "linux")]
fn setuid_helper_ready() -> bool {
    use std::os::unix::fs::MetadataExt;
    let mut dirs: Vec<std::path::PathBuf> = std::env::var_os("LD_LIBRARY_PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(Into::into))
    {
        dirs.push(dir);
    }
    dirs.iter().any(|d| {
        std::fs::metadata(d.join("chrome-sandbox"))
            .is_ok_and(|m| m.uid() == 0 && m.mode() & 0o4000 != 0)
    })
}
