//! herdr-nvim inside a WSL distribution, for a Herdr app on Windows whose
//! "This computer" is that distribution (the app's Settings > Machines,
//! herdr-app 0.1.19). The app, its home and `herdr-app.exe` stay on Windows;
//! herdr-core, the terminals and every program a mod runs are in the
//! distribution. So the mods run the Linux herdr-nvim that
//! `install::guest` puts here, and this is all it knows of Windows: how the
//! two sides name one path, and how `herdr-app.exe` gets the app home.
//!
//! Outside WSL nothing here does anything.

use std::{
    env,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// Whether this process runs inside a WSL distribution: WSL names the
/// distribution to what it starts, and registers how Windows programs run.
pub(crate) fn inside() -> bool {
    cfg!(target_os = "linux")
        && (env::var_os("WSL_DISTRO_NAME").is_some_and(|name| !name.is_empty())
            || ["WSLInterop", "WSLInterop-late"]
                .iter()
                .any(|name| Path::new("/proc/sys/fs/binfmt_misc").join(name).exists()))
}

/// `wslpath <flag> <path>`: a path as the other side names it.
fn wslpath(flag: &str, path: &str) -> Option<String> {
    let output = Command::new("wslpath")
        .args([flag, path])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success())?;
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.strip_suffix('\n').unwrap_or(&text);
    (!text.is_empty()).then(|| text.to_owned())
}

/// A Windows path (`C:\Users\me`) as this distribution names it
/// (`/mnt/c/Users/me`, by its own mounts).
pub(crate) fn from_windows(path: &str) -> Option<PathBuf> {
    wslpath("-u", path)
        .filter(|path| path.starts_with('/'))
        .map(PathBuf::from)
}

/// Whether `path` is on a Windows drive, not in the distribution itself.
pub(crate) fn on_windows(path: &Path) -> bool {
    wslpath("-w", &path.to_string_lossy()).is_some_and(|windows| is_drive_path(&windows))
}

/// Pure: Windows names a drive's file `C:\…`, the distribution's own
/// `\\wsl.localhost\<distribution>\…`.
fn is_drive_path(windows: &str) -> bool {
    let bytes = windows.as_bytes();
    bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\'
}

/// The Windows profile folder (`%USERPROFILE%`) as this distribution names
/// it. `cmd.exe` says it; `/U` makes its answer UTF-16 whatever the console's
/// code page is.
pub(crate) fn windows_profile() -> Option<PathBuf> {
    ["cmd.exe", "/mnt/c/Windows/System32/cmd.exe"]
        .iter()
        .find_map(|cmd| {
            let output = Command::new(cmd)
                .args(["/U", "/C", "echo", "%USERPROFILE%"])
                .stdin(Stdio::null())
                .stderr(Stdio::null())
                .output()
                .ok()?;
            from_windows(&profile_in(&output.stdout)?)
        })
}

/// Pure: the folder in `cmd /U /C echo %USERPROFILE%`'s output, its last
/// line. `None` when cmd knew no such variable (it echoes the name back).
fn profile_in(utf16: &[u8]) -> Option<String> {
    let units: Vec<u16> = utf16
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    let text = String::from_utf16_lossy(&units);
    let line = text.lines().map(str::trim).rfind(|line| !line.is_empty())?;
    (!line.contains('%')).then(|| line.to_owned())
}

/// Lets the Windows programs this process starts (`herdr-app.exe`) have
/// `HERDR_APP_HOME`: WSL hands a Windows program only the variables `WSLENV`
/// names (`/p`: a path, given as Windows names it). Before any thread
/// (`AppEnv::export`).
pub(crate) fn share_app_home() {
    if inside() {
        let now = env::var("WSLENV").ok();
        env::set_var("WSLENV", wslenv_with(now.as_deref(), "HERDR_APP_HOME/p"));
    }
}

/// Pure: `WSLENV` with `entry` (`NAME/flags`), unless it names that variable
/// already.
fn wslenv_with(now: Option<&str>, entry: &str) -> String {
    let name = |entry: &str| entry.split('/').next().unwrap_or_default().to_owned();
    let now = now.unwrap_or_default();
    if now.split(':').any(|listed| name(listed) == name(entry)) {
        now.to_owned()
    } else if now.is_empty() {
        entry.to_owned()
    } else {
        format!("{now}:{entry}")
    }
}

/// The home of the Windows Herdr app this process serves from inside a
/// distribution, as the distribution names it
/// (`/mnt/c/Users/me/.config/herdr-app`). `None` outside WSL, and for a
/// Herdr app of the distribution's own.
pub(crate) fn windows_app_home() -> Option<PathBuf> {
    static HOME: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    HOME.get_or_init(|| {
        let home = PathBuf::from(env::var_os("HERDR_APP_HOME").filter(|home| !home.is_empty())?);
        (inside() && on_windows(&home)).then_some(home)
    })
    .clone()
}

/// The launcher `install::guest` put in this distribution, if there is one:
/// what a tab nvim's callbacks run here (the app home has only Windows').
pub(crate) fn launcher() -> Option<PathBuf> {
    if !inside() {
        return None;
    }
    let dir = crate::app::launch_record::wsl_dir(&crate::home::home_dir()?);
    Some(dir.join(crate::app::launch_record::exe_name())).filter(|launcher| launcher.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drive_path_is_windows_own_and_a_share_is_the_distributions() {
        assert!(is_drive_path(r"C:\Users\me\.config\herdr-app"));
        assert!(is_drive_path(r"d:\"));
        assert!(!is_drive_path(r"\\wsl.localhost\Ubuntu\home\me"));
        assert!(!is_drive_path(r"\\wsl$\Ubuntu\home\me"));
        assert!(!is_drive_path("/home/me"));
        assert!(!is_drive_path("C:"));
    }

    fn utf16(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn the_profile_is_the_last_line_cmd_wrote_in_any_script() {
        assert_eq!(
            profile_in(&utf16("C:\\Users\\me\r\n")).as_deref(),
            Some(r"C:\Users\me")
        );
        assert_eq!(
            profile_in(&utf16("C:\\Users\\山田 太郎\r\n")).as_deref(),
            Some(r"C:\Users\山田 太郎")
        );
        // cmd started in a folder of the distribution says so first.
        let warned =
            "UNC paths are not supported.  Defaulting to Windows directory.\r\nC:\\Users\\me\r\n";
        assert_eq!(profile_in(&utf16(warned)).as_deref(), Some(r"C:\Users\me"));
        assert_eq!(profile_in(&utf16("%USERPROFILE%\r\n")), None);
        assert_eq!(profile_in(b""), None);
    }

    #[test]
    fn wslenv_gains_the_app_home_once_and_keeps_the_rest() {
        let entry = "HERDR_APP_HOME/p";
        assert_eq!(wslenv_with(None, entry), entry);
        assert_eq!(wslenv_with(Some(""), entry), entry);
        assert_eq!(
            wslenv_with(Some("WT_SESSION:BASH_ENV/u"), entry),
            "WT_SESSION:BASH_ENV/u:HERDR_APP_HOME/p"
        );
        for has in [
            "HERDR_APP_HOME/p",
            "A:HERDR_APP_HOME/up:B",
            "HERDR_APP_HOME",
        ] {
            assert_eq!(wslenv_with(Some(has), entry), has);
        }
        assert_eq!(
            wslenv_with(Some("HERDR_APP_HOME_OLD/p"), entry),
            "HERDR_APP_HOME_OLD/p:HERDR_APP_HOME/p"
        );
    }
}
