//! OS URI scheme registration for 1-click GameBanana mod installs.
//!
//! Registers `deadlock-mod-manager`, `deadlock-modmanager`, `dlmm`,
//! `grimoire`, and `gb1click` per-user (no elevated privileges required).

#[cfg(target_os = "linux")]
use std::fs;
use std::io;
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;
#[cfg(any(target_os = "linux", windows))]
use std::process::Command;

/// URI schemes handled by Shiv for 1-click GameBanana installs.
pub const SCHEMES: [&str; 5] = [
    "deadlock-mod-manager",
    "deadlock-modmanager",
    "dlmm",
    "grimoire",
    "gb1click",
];

#[cfg(target_os = "linux")]
const DESKTOP_NAME: &str = "shiv-uri.desktop";

#[cfg(target_os = "linux")]
fn applications_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .map(|base| base.join("applications"))
}

/// Build the freedesktop `.desktop` file contents routing 1-click URI schemes to `exe`.
///
/// # Errors
///
/// Returns [`io::ErrorKind::InvalidInput`] if `exe` is empty, non-UTF-8, or
/// contains control characters or newlines.
pub fn desktop_entry_contents(exe: &Path) -> io::Result<String> {
    let raw = exe.to_str().map_or("", str::trim);
    if raw.is_empty() || raw.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "executable path must be non-empty UTF-8 without control characters",
        ));
    }
    let escaped = raw
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`")
        .replace('%', "%%");
    let mime_types: String = SCHEMES.iter().fold(String::new(), |mut acc, s| {
        use std::fmt::Write as _;
        let _ = write!(acc, "x-scheme-handler/{s};");
        acc
    });
    Ok(format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=Shiv\n\
         Comment=Deadlock Mod Manager\n\
         Exec=\"{escaped}\" %u\n\
         Terminal=false\n\
         NoDisplay=true\n\
         Categories=Game;Utility;\n\
         MimeType={mime_types}\n"
    ))
}

#[cfg(windows)]
fn reg_cmd() -> Command {
    use std::os::windows::process::CommandExt as _;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = Command::new("reg.exe");
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

#[cfg(any(windows, test))]
fn windows_command_value(exe: &Path) -> io::Result<String> {
    let stripped = crate::fs_util::strip_windows_verbatim(exe);
    let raw = stripped.to_str().map_or("", str::trim);
    if raw.is_empty() || raw.contains('"') || raw.chars().any(char::is_control) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "executable path must be non-empty UTF-8 without quotes or control characters",
        ));
    }
    Ok(format!("\"{raw}\" \"%1\""))
}

#[cfg(any(windows, test))]
fn windows_command_points_to_shiv(reg_query_stdout: &str) -> bool {
    reg_query_stdout.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        (lower.contains("reg_sz") || lower.contains("reg_expand_sz"))
            && (lower.contains("\\shiv.exe\"")
                || lower.ends_with("\\shiv.exe")
                || lower.contains("\"shiv.exe\"")
                || lower.contains("/shiv.exe"))
    })
}

/// True when Shiv's per-user 1-click URI handler appears to be registered on this OS.
#[must_use]
pub fn is_registered() -> bool {
    #[cfg(target_os = "linux")]
    {
        applications_dir().is_some_and(|dir| dir.join(DESKTOP_NAME).is_file())
    }
    #[cfg(windows)]
    {
        let key = format!(r"HKCU\Software\Classes\{}\shell\open\command", SCHEMES[0]);
        reg_cmd()
            .args(["query", &key, "/ve"])
            .output()
            .is_ok_and(|out| {
                out.status.success()
                    && windows_command_points_to_shiv(&String::from_utf8_lossy(&out.stdout))
            })
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        false
    }
}

/// Register per-user 1-click URI handlers pointing to `exe`.
///
/// # Errors
///
/// Returns [`io::Error`] when validating `exe` or updating OS registration fails.
pub fn register(exe: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        let contents = desktop_entry_contents(exe)?;
        let dir = applications_dir().ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "no XDG applications directory")
        })?;
        fs::create_dir_all(&dir)?;
        crate::fs_util::write_atomic(&dir.join(DESKTOP_NAME), contents.as_bytes())?;
        for scheme in SCHEMES {
            let mime = format!("x-scheme-handler/{scheme}");
            let _ = Command::new("xdg-mime")
                .args(["default", DESKTOP_NAME, &mime])
                .status();
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        let cmd_value = windows_command_value(exe)?;
        for scheme in SCHEMES {
            let base_key = format!(r"HKCU\Software\Classes\{scheme}");
            let desc = format!("URL:{scheme} Protocol");
            run_reg(["add", &base_key, "/ve", "/t", "REG_SZ", "/d", &desc, "/f"])?;
            run_reg([
                "add",
                &base_key,
                "/v",
                "URL Protocol",
                "/t",
                "REG_SZ",
                "/d",
                "",
                "/f",
            ])?;
            let cmd_key = format!(r"{base_key}\shell\open\command");
            run_reg([
                "add", &cmd_key, "/ve", "/t", "REG_SZ", "/d", &cmd_value, "/f",
            ])?;
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = exe;
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

/// Remove per-user 1-click URI handlers registered by [`register`].
///
/// # Errors
///
/// Returns [`io::Error`] when removing the registration fails.
pub fn unregister() -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        if let Some(dir) = applications_dir() {
            let path = dir.join(DESKTOP_NAME);
            match fs::remove_file(&path) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        for scheme in SCHEMES {
            let base_key = format!(r"HKCU\Software\Classes\{scheme}");
            let cmd_key = format!(r"{base_key}\shell\open\command");
            let ours = reg_cmd()
                .args(["query", &cmd_key, "/ve"])
                .output()
                .is_ok_and(|out| {
                    out.status.success()
                        && windows_command_points_to_shiv(&String::from_utf8_lossy(&out.stdout))
                });
            if ours {
                let _ = reg_cmd().args(["delete", &base_key, "/f"]).status();
            }
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

#[cfg(windows)]
fn run_reg<const N: usize>(args: [&str; N]) -> io::Result<()> {
    let status = reg_cmd().args(args).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("reg.exe exited with {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_entry_includes_all_schemes_and_escapes_quotes() {
        let entry =
            desktop_entry_contents(Path::new(r#"/opt/shiv "dev"/$HOME/100%/shiv"#)).unwrap();
        assert!(entry.contains(r#"Exec="/opt/shiv \"dev\"/\$HOME/100%%/shiv" %u"#));
        for scheme in SCHEMES {
            assert!(
                entry.contains(&format!("x-scheme-handler/{scheme};")),
                "missing scheme {scheme}:\n{entry}"
            );
        }
    }

    #[test]
    fn windows_command_guards_quotes_verbatim_and_dmm_keys() {
        assert_eq!(
            windows_command_value(Path::new(r"\\?\C:\Program Files\Shiv\shiv.exe")).unwrap(),
            r#""C:\Program Files\Shiv\shiv.exe" "%1""#
        );
        assert!(windows_command_value(Path::new(r#"C:\bad"dir\shiv.exe"#)).is_err());

        assert!(windows_command_points_to_shiv(
            "    (Default)    REG_SZ    \"C:\\Users\\A\\AppData\\Local\\Shiv\\shiv.exe\" \"%1\"\r\n"
        ));
        assert!(!windows_command_points_to_shiv(
            "    (Default)    REG_SZ    \"C:\\Users\\A\\DeadlockModManager\\DeadlockModManager.exe\" \"%1\"\r\n"
        ));
    }

    #[test]
    fn desktop_entry_rejects_empty_and_control_characters() {
        assert!(desktop_entry_contents(Path::new("")).is_err());
        assert!(desktop_entry_contents(Path::new("/tmp/bad\nExec=evil")).is_err());
        assert!(desktop_entry_contents(Path::new("/tmp/bad\0shiv")).is_err());
    }
}
