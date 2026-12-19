//! `herdr-nvim app-install` inside a WSL distribution, for a Herdr app on
//! Windows (`src/install/guest.rs`). No WSL here: a folder stands in for the
//! Windows drive, and scripts for what the distribution has of Windows
//! (`wslpath`, `cmd.exe`, the app's `herdr-app.exe`), for `hc` and for nvim.

mod support;

#[cfg(unix)]
mod unix {
    use std::{
        collections::BTreeMap,
        fs,
        os::unix::fs::PermissionsExt,
        path::{Path, PathBuf},
        process::{Command, Output},
    };

    use super::support::Sandbox;

    const BY: &str = concat!("herdr-nvim ", env!("CARGO_PKG_VERSION"));

    struct Guest {
        sandbox: Sandbox,
    }

    impl Guest {
        /// A distribution whose Windows has the Herdr app with herdr-nvim
        /// installed, "This computer" set to the distribution.
        fn new(name: &str) -> Self {
            let guest = Self {
                sandbox: Sandbox::new(name),
            };
            let drive = guest.drive().display().to_string();
            guest.script(
                "wslpath",
                &r#"#!/bin/sh
drive='DRIVE'
back() { printf '%s' "$1" | sed 's|/|\\|g'; }
case "$1" in
  -u) printf '%s%s\n' "$drive" "$(printf '%s' "$2" | sed -e 's|^[A-Za-z]:||' -e 's|\\|/|g')" ;;
  -w) case "$2" in
        "$drive"*) printf 'C:%s\n' "$(back "${2#"$drive"}")" ;;
        *) printf '\\\\wsl.localhost\\Ubuntu%s\n' "$(back "$2")" ;;
      esac ;;
  *) exit 1 ;;
esac
"#
                .replace("DRIVE", &drive),
            );
            // `cmd /U` answers in UTF-16.
            let profile: Vec<u8> = "C:\\Users\\me\r\n"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            fs::write(guest.sandbox.dir.join("profile.utf16"), profile).unwrap();
            guest.script(
                "cmd.exe",
                &format!(
                    "#!/bin/sh\ncat '{}'\n",
                    guest.sandbox.dir.join("profile.utf16").display()
                ),
            );
            // The core has one terminal, `t1`, in the sandbox's folder.
            guest.script(
                "hc",
                &r#"#!/bin/sh
case "$1" in
  --version) echo 'hc 0.0.0' ;;
  get) echo '{"error":{"kind":"not_found"}}'; exit 3 ;;
  connect) while read -r call; do
      id=$(printf '%s' "$call" | sed 's/.*"id":\([0-9]*\).*/\1/')
      printf '{"jsonrpc":"2.0","id":%s,"result":{"terminals":[{"address":"t1","cwd":"DIR"}]}}\n' "$id"
    done ;;
  *) exit 1 ;;
esac
"#
                .replace("DIR", &guest.sandbox.dir.display().to_string()),
            );
            // What nvim's own children would inherit, kept for the checks.
            guest.script(
                "nvim",
                &format!(
                    "#!/bin/sh\nprintf '%s\\n%s\\n' \"$WSLENV\" \"$HERDR_APP_HOME\" > '{}'\n\
                     echo 'NVIM v0.11.0'\n",
                    guest.sandbox.dir.join("nvim-env").display()
                ),
            );
            let app_bin = guest.drive().join("Program Files/Herdr/herdr-app.exe");
            fs::create_dir_all(app_bin.parent().unwrap()).unwrap();
            write_script(&app_bin, "#!/bin/sh\necho '{}'\n");
            guest.install_on_windows(BY);
            fs::write(guest.home().join("settings.json"), r#"{"wsl": "Ubuntu"}"#).unwrap();
            guest
        }

        fn script(&self, name: &str, text: &str) {
            write_script(&self.sandbox.dir.join("bin").join(name), text);
        }

        /// The Windows drive as the distribution has it (`/mnt/c`).
        fn drive(&self) -> PathBuf {
            self.sandbox.dir.join("mnt/c")
        }

        /// The app home, on that drive.
        fn home(&self) -> PathBuf {
            self.drive().join("Users/me/.config/herdr-app")
        }

        /// What `install.ps1 -App` leaves in the app home: the mod, with
        /// the Windows launcher and its record.
        fn install_on_windows(&self, by: &str) {
            let module = self.home().join("mods/herdr-nvim");
            fs::create_dir_all(module.join("gen/0123abcd")).unwrap();
            fs::create_dir_all(module.join("bin")).unwrap();
            fs::write(
                module.join("main.js"),
                "export * from \"./gen/0123abcd/main.js\";\n",
            )
            .unwrap();
            fs::write(module.join("bin/herdr-nvim.exe"), "MZ").unwrap();
            let record = serde_json::json!({
                "schema": 1,
                "home": r"C:\Users\me\.config\herdr-app",
                "app_bin": r"C:\Program Files\Herdr\herdr-app.exe",
                "runtime": r"C:\Users\me\.local\share\herdr-nvim\app\0123456789abcdef",
                "by": by,
            });
            fs::write(module.join("gen/0123abcd/install.json"), record.to_string()).unwrap();
        }

        fn env(&self) -> Vec<(&'static str, String)> {
            vec![
                ("WSL_DISTRO_NAME", "Ubuntu".to_owned()),
                // Elsewhere than ~/.local/share: the launcher stays there.
                (
                    "XDG_DATA_HOME",
                    self.sandbox.dir.join("data").display().to_string(),
                ),
                ("HERDR_APP_HOME", String::new()),
                ("HERDR_APP_BIN", String::new()),
                ("HERDR_NVIM_HOST", String::new()),
                ("HERDR_NVIM_HC", String::new()),
                ("WSLENV", "WT_SESSION".to_owned()),
            ]
        }

        fn install(&self, args: &[&str]) -> Output {
            let env = self.env();
            let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
            self.sandbox
                .run_with_env(&[&["app-install"], args].concat(), None, &env)
        }

        /// Where the mods look for the launcher (`path.js` `bin`).
        fn launcher(&self) -> PathBuf {
            self.sandbox
                .dir
                .join(".local/share/herdr-nvim/wsl/herdr-nvim")
        }

        fn record(&self) -> serde_json::Value {
            let text = fs::read_to_string(self.launcher().with_file_name("install.json")).unwrap();
            serde_json::from_str(&text).unwrap()
        }

        /// Runs the installed launcher, as the mods do.
        fn launch(&self, args: &[&str]) -> Output {
            let path = std::env::join_paths(std::iter::once(self.sandbox.dir.join("bin")).chain(
                std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
            ))
            .unwrap();
            Command::new(self.launcher())
                .args(args)
                .env("PATH", path)
                .env("HERDR_BIN_PATH", self.sandbox.dir.join("bin/herdr"))
                .env("HOME", &self.sandbox.dir)
                .env("HERDR_NVIM_RUNTIME_DIR", self.sandbox.runtime())
                .env("HERDR_NVIM_STATE_DIR", self.sandbox.dir.join("state"))
                .env("XDG_CONFIG_HOME", self.sandbox.dir.join("xdg-config"))
                .env_remove("HERDR_NVIM_CONFIG")
                .envs(self.env())
                .output()
                .expect("run the launcher")
        }
    }

    fn write_script(path: &Path, text: &str) {
        fs::write(path, text).unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn said(output: &Output) -> String {
        format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
    }

    /// Every file under `root` with its bytes.
    fn files(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut found = BTreeMap::new();
        let mut dirs = vec![root.to_path_buf()];
        while let Some(dir) = dirs.pop() {
            for entry in fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                } else {
                    found.insert(path.clone(), fs::read(&path).unwrap());
                }
            }
        }
        found
    }

    #[test]
    fn installs_the_distributions_side_and_leaves_the_app_home_alone() {
        let guest = Guest::new("wsl-install");
        let before = files(&guest.home());

        let output = guest.install(&[]);
        assert!(output.status.success(), "{}", said(&output));
        assert!(
            said(&output).contains("installed in WSL (Ubuntu) for the Herdr app at"),
            "{}",
            said(&output)
        );
        assert!(
            !said(&output).contains("This computer"),
            "the app is set to this distribution already: {}",
            said(&output)
        );

        // The launcher where the mods run it, and what it runs.
        assert!(guest.launcher().is_file());
        let record = guest.record();
        assert_eq!(record["home"], guest.home().display().to_string());
        assert_eq!(
            record["app_bin"],
            guest
                .drive()
                .join("Program Files/Herdr/herdr-app.exe")
                .display()
                .to_string()
        );
        assert_eq!(record["by"], BY);
        let runtime = PathBuf::from(record["runtime"].as_str().unwrap());
        assert!(runtime.starts_with(guest.sandbox.dir.join("data/herdr-nvim/app")));
        assert!(runtime.join("bin/herdr-nvim").is_file());
        assert!(runtime.join("lua/herdr-nvim").is_dir());
        assert_eq!(
            files(&guest.home()),
            before,
            "the app home is the Windows install's"
        );

        // What the launcher starts hands Windows programs the app home.
        let nvim_env = fs::read_to_string(guest.sandbox.dir.join("nvim-env")).unwrap();
        assert_eq!(
            nvim_env,
            format!("WT_SESSION:HERDR_APP_HOME/p\n{}\n", guest.home().display())
        );

        // The preview's cache is the app home's: a staged copy lands there,
        // and a diagram named alone is drawn there.
        let cache = guest.home().join("mods/herdr-nvim/.cache");
        let note = guest.sandbox.dir.join("note.md");
        fs::write(&note, "# hi\n").unwrap();
        let staged = guest.launch(&["app-preview", "--stage", note.to_str().unwrap()]);
        assert!(staged.status.success(), "{}", said(&staged));
        let copy = PathBuf::from(String::from_utf8_lossy(&staged.stdout).trim());
        assert_eq!(copy.parent(), Some(cache.as_path()));
        assert_eq!(fs::read_to_string(&copy).unwrap(), "# hi\n");
        let drawn = guest.launch(&[
            "app-mermaid",
            "--theme",
            "dark",
            "--out",
            "mermaid-dark-1.png",
            "--code",
            "flowchart TD\n  A --> B",
        ]);
        assert!(drawn.status.success(), "{}", said(&drawn));
        assert_eq!(
            &fs::read(cache.join("mermaid-dark-1.png")).unwrap()[1..4],
            b"PNG"
        );

        // What the tab's nvim shows is written there too: the app watches
        // that file from Windows, on its own drive.
        let current = guest.launch(&[
            "app-current",
            "--ctx",
            r#"{"space":"sp1","tab":"tb1","terminal":"t1"}"#,
        ]);
        assert!(current.status.success(), "{}", said(&current));
        let current: serde_json::Value = serde_json::from_slice(&current.stdout).unwrap();
        let watch = PathBuf::from(current["watch"].as_str().unwrap());
        assert_eq!(watch.parent(), Some(cache.join(".current").as_path()));

        // Again: nothing changes.
        let launcher = fs::metadata(guest.launcher()).unwrap().modified().unwrap();
        let again = guest.install(&[]);
        assert!(again.status.success(), "{}", said(&again));
        assert_eq!(guest.record(), record);
        assert_eq!(
            fs::metadata(guest.launcher()).unwrap().modified().unwrap(),
            launcher
        );

        // The uninstall takes the distribution's side out, and only it.
        fs::remove_dir_all(&cache).unwrap();
        let output = guest.install(&["--uninstall"]);
        assert!(output.status.success(), "{}", said(&output));
        assert!(!guest.launcher().parent().unwrap().exists());
        assert!(!runtime.exists());
        assert_eq!(files(&guest.home()), before);
    }

    #[test]
    fn says_what_is_missing_and_changes_nothing() {
        let guest = Guest::new("wsl-refuse");

        // The app's other "This computer", and another version on Windows:
        // installed, with both said.
        fs::write(guest.home().join("settings.json"), "{}").unwrap();
        guest.install_on_windows("herdr-nvim 0.0.1");
        let output = guest.install(&["--home", guest.home().to_str().unwrap()]);
        assert!(output.status.success(), "{}", said(&output));
        assert!(
            said(&output).contains("once \"This computer\" is Ubuntu"),
            "{}",
            said(&output)
        );
        assert!(
            said(&output).contains(&format!(
                "the Windows install is herdr-nvim 0.0.1, this one {BY}"
            )),
            "{}",
            said(&output)
        );
        let output = guest.install(&["--uninstall"]);
        assert!(output.status.success(), "{}", said(&output));

        // `--panel-width` is the Windows install's.
        let output = guest.install(&["--panel-width", "320"]);
        assert!(!output.status.success());
        assert!(said(&output).contains("--panel-width is the Windows install's"));

        // herdr-app.exe is not where the Windows install found it.
        let app_bin = guest.drive().join("Program Files/Herdr/herdr-app.exe");
        fs::rename(&app_bin, app_bin.with_extension("away")).unwrap();
        let output = guest.install(&[]);
        assert!(!output.status.success());
        assert!(
            said(&output).contains("pass --app-bin"),
            "{}",
            said(&output)
        );
        fs::rename(app_bin.with_extension("away"), &app_bin).unwrap();

        // herdr-nvim is not installed in the Windows app.
        fs::remove_dir_all(guest.home().join("mods")).unwrap();
        let output = guest.install(&[]);
        assert!(!output.status.success());
        assert!(
            said(&output).contains("run its Windows install first (install.ps1 -App)"),
            "{}",
            said(&output)
        );
        assert!(!guest.launcher().parent().unwrap().exists());
        assert!(!guest.sandbox.dir.join("data/herdr-nvim/app").exists());
    }

    /// Not WSL: a folder that looks like a Windows app home is an app of
    /// this machine, as before (and here none answers for it).
    #[test]
    fn outside_wsl_the_install_is_this_machines() {
        if ["WSLInterop", "WSLInterop-late"]
            .iter()
            .any(|name| Path::new("/proc/sys/fs/binfmt_misc").join(name).exists())
        {
            eprintln!("skipping: this is a WSL distribution");
            return;
        }
        let guest = Guest::new("wsl-outside");
        let env = guest.env();
        let env: Vec<(&str, &str)> = env
            .iter()
            .map(|(k, v)| {
                (
                    *k,
                    if *k == "WSL_DISTRO_NAME" {
                        ""
                    } else {
                        v.as_str()
                    },
                )
            })
            .collect();
        let output = guest.sandbox.run_with_env(
            &["app-install", "--home", guest.home().to_str().unwrap()],
            None,
            &env,
        );
        assert!(!output.status.success());
        assert!(
            said(&output).contains("cannot find the Herdr app")
                || said(&output).contains("open the Herdr app first"),
            "{}",
            said(&output)
        );
        assert!(!guest.launcher().parent().unwrap().exists());
    }
}
