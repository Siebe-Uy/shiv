//! OS-specific code: process scanning and default Steam locations.

use std::path::PathBuf;

/// One running process: the names it is known by, its executable if that
/// path could be read, and argv[0] when the command line could be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessView {
    pub names: Vec<String>,
    /// `None` when `/proc/pid/exe` could not be read.
    pub exe: Option<std::path::PathBuf>,
    pub exe_unreadable: bool,
    /// argv[0] as the process wrote it. Under Proton this is a Windows path.
    pub argv0: Option<String>,
    /// Working directory when readable (`/proc/<pid>/cwd` on Linux).
    pub cwd: Option<std::path::PathBuf>,
}

/// Names (process name and argv[0] basename) of every running process.
#[cfg(target_os = "linux")]
pub fn process_names() -> Vec<String> {
    scan_proc_with(true, &mut |_, _| false)
        .into_iter()
        .flat_map(|view| view.names)
        .collect()
}

#[cfg(target_os = "linux")]
pub(crate) fn matching_process_views(
    mut want_exe: impl FnMut(&[String], Option<&str>) -> bool,
) -> Vec<ProcessView> {
    scan_proc_with(false, &mut want_exe)
}

#[cfg(target_os = "linux")]
fn read_proc_comm(path: &std::path::Path) -> Option<String> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path).ok()?;
    let mut buf = [0u8; 64];
    let n = file.read(&mut buf).ok()?;
    let text = String::from_utf8_lossy(&buf[..n]);
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

#[cfg(target_os = "linux")]
fn scan_proc_with(
    keep_all: bool,
    want_exe: &mut impl FnMut(&[String], Option<&str>) -> bool,
) -> Vec<ProcessView> {
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    let mut views = Vec::new();
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let is_pid = file_name
            .to_str()
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if !is_pid {
            continue;
        }
        let dir = entry.path();
        let mut names = Vec::new();
        if let Some(comm) = read_proc_comm(&dir.join("comm")) {
            names.push(comm);
        }
        let argv0 = std::fs::read(dir.join("cmdline")).ok().and_then(|cmdline| {
            let argv0 = cmdline.split(|b| *b == 0).next()?;
            let argv0 = String::from_utf8_lossy(argv0);
            if argv0.is_empty() {
                return None;
            }
            if let Some(base) = argv0.rsplit(['/', '\\']).next()
                && !base.is_empty()
            {
                names.push(base.to_string());
            }
            Some(argv0.into_owned())
        });
        if want_exe(&names, argv0.as_deref()) {
            let exe = std::fs::read_link(dir.join("exe"));
            let cwd = std::fs::read_link(dir.join("cwd")).ok();
            views.push(ProcessView {
                names,
                exe: exe.as_ref().ok().cloned(),
                exe_unreadable: exe.is_err(),
                argv0,
                cwd,
            });
        } else if keep_all {
            views.push(ProcessView {
                names,
                exe: None,
                exe_unreadable: false,
                argv0,
                cwd: None,
            });
        }
    }
    views
}

/// Whether [`process_names`] can see running processes on this platform.
pub const CAN_SCAN_PROCESSES: bool = cfg!(target_os = "linux");

/// Process scanning is only implemented on Linux; other platforms report no processes.
#[cfg(not(target_os = "linux"))]
pub fn process_names() -> Vec<String> {
    Vec::new()
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn matching_process_views(
    mut _want_exe: impl FnMut(&[String], Option<&str>) -> bool,
) -> Vec<ProcessView> {
    Vec::new()
}

/// Steam installation roots to try when steamlocate finds none (Linux).
#[cfg(target_os = "linux")]
pub fn default_steam_dirs() -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return Vec::new();
    };
    vec![
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ]
}

/// No fallback Steam locations on other platforms; steamlocate's own lookup is used.
#[cfg(not(target_os = "linux"))]
pub fn default_steam_dirs() -> Vec<PathBuf> {
    Vec::new()
}

/// Program (and leading arguments) that hands a URI to its registered handler.
#[cfg(target_os = "linux")]
pub fn uri_opener() -> (&'static str, &'static [&'static str]) {
    ("xdg-open", &[])
}

/// Program (and leading arguments) that hands a URI to its registered handler.
#[cfg(target_os = "macos")]
pub fn uri_opener() -> (&'static str, &'static [&'static str]) {
    ("open", &[])
}

/// Program (and leading arguments) that hands a URI to its registered handler.
/// `explorer.exe <uri>` avoids `cmd /C start`, whose parsing of `&` and `^`
/// would need escaping.
#[cfg(windows)]
pub fn uri_opener() -> (&'static str, &'static [&'static str]) {
    ("explorer.exe", &[])
}

/// Other Unix-likes follow the freedesktop convention.
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub fn uri_opener() -> (&'static str, &'static [&'static str]) {
    ("xdg-open", &[])
}

/// Whether a non-zero exit from [`uri_opener`] means the URI was not opened.
/// `explorer.exe` returns 1 even on success, so Windows ignores it.
#[cfg(windows)]
pub fn opener_exit_status_is_meaningful() -> bool {
    false
}

/// Whether a non-zero exit from [`uri_opener`] means the URI was not opened.
#[cfg(not(windows))]
pub fn opener_exit_status_is_meaningful() -> bool {
    true
}

/// The user's cache folder (`$XDG_CACHE_HOME`, else `~/.cache`).
#[cfg(target_os = "linux")]
pub fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
}

/// The user's cache folder (`%LOCALAPPDATA%`).
#[cfg(windows)]
pub fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

/// The user's cache folder (`~/Library/Caches`).
#[cfg(target_os = "macos")]
pub fn cache_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Caches"))
}

/// No known cache folder on other platforms.
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub fn cache_dir() -> Option<PathBuf> {
    None
}

/// The user's settings folder (`$XDG_CONFIG_HOME`, else `~/.config`).
#[cfg(target_os = "linux")]
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
}

/// The user's settings folder (`%APPDATA%`).
#[cfg(windows)]
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

/// The user's settings folder (`~/Library/Application Support`).
#[cfg(target_os = "macos")]
pub fn config_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library").join("Application Support"))
}

/// No known settings folder on other platforms.
#[cfg(not(any(target_os = "linux", windows, target_os = "macos")))]
pub fn config_dir() -> Option<PathBuf> {
    None
}
