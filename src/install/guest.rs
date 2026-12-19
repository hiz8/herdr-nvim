//! `herdr-nvim app-install` inside a WSL distribution, for a Herdr app on
//! Windows whose "This computer" is that distribution (`crate::wsl`).
//!
//! The app's side (the mods, the keys, the layout) is the Windows install's
//! (`install.ps1 -App`, run first), and this one never writes to the app
//! home. It adds the distribution's side, which the mods run while the app
//! is set to it (`path.js` `bin`):
//!
//! ```text
//! <data>/herdr-nvim/app/<stamp>/              the runtime, as on every OS
//! ~/.local/share/herdr-nvim/wsl/herdr-nvim    the launcher
//! ~/.local/share/herdr-nvim/wsl/install.json  its record: that runtime, and the
//!                                             app home and herdr-app.exe as the
//!                                             distribution names them
//! ```
//!
//! Like the app's install it converges: a second run changes nothing.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use anyhow::{anyhow, bail, Context, Result};

use super::{runtime::RuntimeStore, source::Source, Request};
use crate::{
    app::{
        env::AppEnv,
        launch_record::{exe_name, mod_dir, wsl_dir, InstallRecord},
    },
    osfs,
};

/// The launcher waiting to be renamed into place.
const NEXT: &str = ".next-";

/// The home of the Windows Herdr app this distribution serves, as the
/// distribution names it (`/mnt/c/Users/me/.config/herdr-app`): `--home` or
/// `$HERDR_APP_HOME` when that is on a Windows drive; with neither, the
/// Windows profile's, unless a Herdr app of the distribution's own has its
/// home here. `None`: not WSL, or an app of this machine (`locate`).
pub fn windows_home(explicit: Option<&Path>) -> Option<PathBuf> {
    if !crate::wsl::inside() {
        return None;
    }
    let given = explicit.map(Path::to_path_buf).or_else(|| {
        env::var_os("HERDR_APP_HOME")
            .filter(|home| !home.is_empty())
            .map(PathBuf::from)
    });
    match given {
        Some(home) => crate::wsl::on_windows(&home).then_some(home),
        None if crate::app::env::home_from_env().is_dir() => None,
        None => crate::wsl::windows_profile()
            .map(|profile| profile.join(".config").join("herdr-app"))
            .filter(|home| home.is_dir()),
    }
}

pub fn run(request: &Request, home: &Path, store: &RuntimeStore) -> Result<()> {
    if request.panel_width.is_some() {
        bail!("--panel-width is the Windows install's (install.ps1 -App -PanelWidth); nothing changed");
    }
    let dir = wsl_dir(&crate::home::home_dir().context("no home folder (HOME)")?);
    let windows = InstallRecord::read_live(&mod_dir(home));
    // `herdr-app.exe` as the Windows install found it, else as the install
    // here recorded it (an uninstall after Windows').
    let app_bin = request
        .app_bin
        .clone()
        .or_else(|| {
            let recorded = windows
                .as_ref()
                .ok()?
                .app_bin
                .to_string_lossy()
                .into_owned();
            crate::wsl::from_windows(&recorded)
        })
        .or_else(|| InstallRecord::read(&dir).ok().map(|record| record.app_bin));
    let app = AppEnv {
        home: home.to_path_buf(),
        app_bin: app_bin.unwrap_or_else(|| "herdr-app.exe".into()),
    };
    // From here this process serves that app, as `app_install_cmd` says.
    app.export();
    crate::host::choose();
    if request.uninstall {
        let _store_lock = store.lock()?;
        store.sweep_leftovers();
        return uninstall(request, store, &dir);
    }
    let windows = windows.map_err(|why| {
        anyhow!(
            "{why}\nherdr-nvim is not installed in the Herdr app on Windows ({}): run its \
             Windows install first (install.ps1 -App); nothing changed",
            home.display()
        )
    })?;
    if !app.app_bin.is_file() {
        bail!(
            "cannot find the Herdr app's {} from this distribution; pass --app-bin <its path \
             here>; nothing changed",
            windows.app_bin.display()
        );
    }
    super::ensure_nvim(request.install_nvim)?;
    let _store_lock = store.lock()?;
    store.sweep_leftovers();
    install(request, &app, &windows, store, &dir)
}

fn install(
    request: &Request,
    app: &AppEnv,
    windows: &InstallRecord,
    store: &RuntimeStore,
    dir: &Path,
) -> Result<()> {
    let source = Source::locate(request.source.as_deref())?;
    crate::app::rpc::check_hc().context("nothing changed")?;
    let runtime = store.put(&source)?;
    let record = InstallRecord {
        schema: InstallRecord::SCHEMA,
        home: app.home.clone(),
        app_bin: app.app_bin.clone(),
        runtime: runtime.path().to_path_buf(),
        by: format!("herdr-nvim {}", env!("CARGO_PKG_VERSION")),
    };
    fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    osfs::sweep(dir, &[NEXT]);
    // The record, then the launcher that reads it; each whole or not at all.
    let text = serde_json::to_string_pretty(&record)? + "\n";
    osfs::replace_file(&dir.join(InstallRecord::FILE), text.as_bytes())?;
    let launcher = dir.join(exe_name());
    if fs::read(&launcher).ok() != Some(fs::read(&source.launcher)?) {
        let next = dir.join(osfs::unique(NEXT));
        fs::copy(&source.launcher, &next)?;
        osfs::rename_retrying(&next, &launcher)
            .with_context(|| format!("cannot put the launcher at {}", launcher.display()))?;
    }
    // As the app's install does: the watcher runs the runtime it started with.
    if let Err(error) = crate::app::watch::stop() {
        eprintln!("herdr-nvim: {error:#}; the old watcher may keep its runtime until it ends");
    }
    // Through the launcher, as the mods run it: one that doesn't work fails
    // the install (and nothing is pruned).
    super::run(&launcher, None, &["app-nvim-check"])?;
    if let Some(tree) = &request.tree {
        super::run(&launcher, None, &["app-config", "tree", tree])?;
    }
    super::report_prune(store.prune(Some(&runtime), &super::runtime::live_runtimes()));
    if windows.by != record.by {
        println!(
            "herdr-nvim: the Windows install is {}, this one {}: install the same version on \
             both sides",
            windows.by, record.by
        );
    }
    let distro = env::var("WSL_DISTRO_NAME").unwrap_or_default();
    println!(
        "herdr-nvim: installed in WSL ({distro}) for the Herdr app at {}",
        app.home.display()
    );
    if this_computer(&app.home).as_deref() != Some(distro.as_str()) {
        println!(
            "herdr-nvim: the app uses it once \"This computer\" is {distro} (Settings > Machines, \
             then Restart)"
        );
    }
    Ok(())
}

/// The distribution the app's settings name as "This computer"
/// (`settings.json` `wsl`), if any.
fn this_computer(home: &Path) -> Option<String> {
    let text = fs::read_to_string(home.join("settings.json")).ok()?;
    let settings: serde_json::Value = serde_json::from_str(&text).ok()?;
    Some(settings.get("wsl")?.as_str()?.trim().to_owned())
}

/// Takes the distribution's side out: its nvims (those with unsaved work
/// kept unless `--force`), the launcher and its record, the runtimes nothing
/// runs. The app's side stays the Windows uninstall's.
fn uninstall(request: &Request, store: &RuntimeStore, dir: &Path) -> Result<()> {
    super::stop_nvims(request.force);
    osfs::remove_tree(dir).with_context(|| format!("cannot remove {}", dir.display()))?;
    super::prune_all(store)?;
    println!(
        "herdr-nvim: uninstalled from WSL; the Herdr app's side is the Windows uninstall's \
         (install.ps1 -App -Uninstall)"
    );
    Ok(())
}
