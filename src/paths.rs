//! Where Crtalo keeps its files on each operating system. Every module asks this one place, so
//! the rules for XDG variables, macOS and Windows folders and the scratch `CRTALO_HOME` live
//! together. Linux results are the same as the XDG rules the app always used.
//!
//! `resolve` is pure: it takes the raw inputs and the platform as parameters, so the tests can
//! cover all three layouts on any machine. `current` reads the process environment and is never
//! cached, so a change to the environment (in a test or a scratch run) is seen at once.

use std::path::{Path, PathBuf};

/// The operating system whose folder layout applies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Linux,
    MacOs,
    Windows,
}

impl Platform {
    /// The platform this binary was built for.
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            Self::MacOs
        } else if cfg!(windows) {
            Self::Windows
        } else {
            Self::Linux
        }
    }
}

/// Raw inputs. Empty values are `None`, and so are relative XDG values, because the XDG spec says
/// to ignore them. `resolve` applies the same rule to every field it reads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathEnv {
    /// `CRTALO_HOME`, which puts every Crtalo folder under one absolute root.
    pub crtalo_home: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
    pub xdg_state_home: Option<PathBuf>,
    pub xdg_cache_home: Option<PathBuf>,
    pub xdg_runtime_dir: Option<PathBuf>,
    /// `HOME`, else `USERPROFILE` on Windows.
    pub home: Option<PathBuf>,
    /// `APPDATA` (Windows).
    pub appdata: Option<PathBuf>,
    /// `LOCALAPPDATA` (Windows).
    pub localappdata: Option<PathBuf>,
    /// The system temporary folder, used for the runtime folder when `XDG_RUNTIME_DIR` is unset.
    pub temp_dir: Option<PathBuf>,
}

impl PathEnv {
    /// Reads the process environment only. No file or network access.
    pub fn current() -> Self {
        let text = |name: &str| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let abs_var = |name: &str| text(name).filter(|p| is_absolute_path(p));
        let home = text("HOME").or_else(|| {
            if cfg!(windows) {
                text("USERPROFILE")
            } else {
                None
            }
        });
        Self {
            crtalo_home: abs_var("CRTALO_HOME"),
            xdg_config_home: abs_var("XDG_CONFIG_HOME"),
            xdg_data_home: abs_var("XDG_DATA_HOME"),
            xdg_state_home: abs_var("XDG_STATE_HOME"),
            xdg_cache_home: abs_var("XDG_CACHE_HOME"),
            xdg_runtime_dir: abs_var("XDG_RUNTIME_DIR"),
            home: home.filter(|p| is_absolute_path(p)),
            appdata: text("APPDATA"),
            localappdata: text("LOCALAPPDATA"),
            temp_dir: Some(std::env::temp_dir()),
        }
    }
}

/// The folders Crtalo uses on one machine. Every path is absolute when the inputs are.
#[derive(Clone, Debug, PartialEq)]
pub struct Dirs {
    pub config: PathBuf,
    pub data: PathBuf,
    pub state: PathBuf,
    pub cache: PathBuf,
    /// The per-user runtime folder: `XDG_RUNTIME_DIR` when set, else `temp/crtalo`.
    pub runtime: PathBuf,
    /// The stable installed binary that launchers and services start.
    pub launcher: PathBuf,
    /// macOS only: a `~/.local/bin/crtalo` symlink to the launcher, for command-line use.
    pub bin_link: Option<PathBuf>,
    /// The launcher-entry folder: `.desktop` files, `~/Applications`, or the Start-menu programs.
    pub applications: PathBuf,
    /// The icon root: the hicolor theme on Linux, `data/icons` elsewhere.
    pub icons: PathBuf,
    /// OpenCode's configuration folder. It is the same rule on every operating system.
    pub opencode_config: PathBuf,
    /// The folder other coding agents keep their dot-folders in (`~/.claude`, `~/.agents`,
    /// `~/.gemini`): the home folder, or `integration/agents` under `CRTALO_HOME`. See `agents.rs`.
    pub agent_home: PathBuf,
    /// Where the background service is registered: a systemd user folder, LaunchAgents, or the
    /// data folder on Windows.
    pub services: PathBuf,
    /// The home folder, when one is known.
    pub home: Option<PathBuf>,
}

/// Whether a path is absolute. Windows drive paths (`C:\...`) and UNC paths (`\\server\...`)
/// count too, so `resolve` gives the same answer for Windows inputs on any machine, which the
/// tests on Linux rely on.
fn is_absolute_path(path: &Path) -> bool {
    if path.is_absolute() {
        return true;
    }
    let text = path.to_string_lossy();
    let bytes = text.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    drive || text.starts_with("\\\\")
}

/// Keeps only absolute values. A relative path would depend on the current folder, so it is
/// treated as unset.
fn absolute(value: &Option<PathBuf>) -> Option<PathBuf> {
    value.clone().filter(|p| is_absolute_path(p))
}

fn binary_name(platform: Platform) -> &'static str {
    if platform == Platform::Windows {
        "crtalo.exe"
    } else {
        "crtalo"
    }
}

/// The runtime folder rule, shared by `resolve` and the fallback in `current`.
fn runtime_of(env: &PathEnv) -> Option<PathBuf> {
    absolute(&env.xdg_runtime_dir)
        .or_else(|| absolute(&env.temp_dir).map(|temp| temp.join("crtalo")))
}

/// Works out every Crtalo folder from the raw inputs. This is pure: it never reads the
/// environment. Errors name the missing input and never repeat a path.
pub fn resolve(env: &PathEnv, platform: Platform) -> Result<Dirs, String> {
    let runtime = runtime_of(env).ok_or_else(|| {
        "No runtime folder is known. Set XDG_RUNTIME_DIR to an absolute folder.".to_string()
    })?;
    let home = absolute(&env.home);

    // CRTALO_HOME puts everything under one root on every platform, and the XDG variables do
    // not apply to it. Scratch runs and tests use it so the real system is never touched.
    if let Some(root) = absolute(&env.crtalo_home) {
        let integration = root.join("integration");
        return Ok(Dirs {
            config: root.join("config"),
            data: root.join("data"),
            state: root.join("state"),
            cache: root.join("cache"),
            runtime,
            launcher: root.join("bin").join(binary_name(platform)),
            bin_link: None,
            applications: integration.join("applications"),
            icons: integration.join("icons"),
            opencode_config: integration.join("opencode"),
            agent_home: integration.join("agents"),
            services: integration.join("services"),
            home,
        });
    }

    let home = home.ok_or_else(|| {
        "No home folder is known. Set HOME (or USERPROFILE on Windows), or set CRTALO_HOME to an \
         absolute folder."
            .to_string()
    })?;
    let config_root = absolute(&env.xdg_config_home).unwrap_or_else(|| home.join(".config"));
    let opencode_config = config_root.join("opencode");
    let override_of = |value: &Option<PathBuf>| absolute(value).map(|root| root.join("crtalo"));

    let dirs = match platform {
        Platform::Linux => {
            let data_root =
                absolute(&env.xdg_data_home).unwrap_or_else(|| home.join(".local/share"));
            let state_root =
                absolute(&env.xdg_state_home).unwrap_or_else(|| home.join(".local/state"));
            let cache_root = absolute(&env.xdg_cache_home).unwrap_or_else(|| home.join(".cache"));
            Dirs {
                config: config_root.join("crtalo"),
                data: data_root.join("crtalo"),
                state: state_root.join("crtalo"),
                cache: cache_root.join("crtalo"),
                runtime,
                launcher: home.join(".local/bin/crtalo"),
                bin_link: None,
                applications: data_root.join("applications"),
                icons: data_root.join("icons/hicolor"),
                opencode_config,
                agent_home: home.clone(),
                services: config_root.join("systemd/user"),
                home: Some(home),
            }
        }
        Platform::MacOs => {
            let support = home.join("Library/Application Support/Crtalo");
            let data = override_of(&env.xdg_data_home).unwrap_or_else(|| support.join("data"));
            Dirs {
                config: override_of(&env.xdg_config_home).unwrap_or_else(|| support.join("config")),
                state: override_of(&env.xdg_state_home).unwrap_or_else(|| support.join("state")),
                cache: override_of(&env.xdg_cache_home)
                    .unwrap_or_else(|| home.join("Library/Caches/Crtalo")),
                icons: data.join("icons"),
                data,
                runtime,
                launcher: home.join("Applications/Crtalo.app/Contents/MacOS/crtalo"),
                bin_link: Some(home.join(".local/bin/crtalo")),
                applications: home.join("Applications"),
                opencode_config,
                agent_home: home.clone(),
                services: home.join("Library/LaunchAgents"),
                home: Some(home),
            }
        }
        Platform::Windows => {
            let appdata = absolute(&env.appdata).unwrap_or_else(|| home.join("AppData/Roaming"));
            let localappdata =
                absolute(&env.localappdata).unwrap_or_else(|| home.join("AppData/Local"));
            let local = localappdata.join("Crtalo");
            let data = override_of(&env.xdg_data_home).unwrap_or_else(|| local.join("data"));
            Dirs {
                config: override_of(&env.xdg_config_home)
                    .unwrap_or_else(|| appdata.join("Crtalo/config")),
                state: override_of(&env.xdg_state_home).unwrap_or_else(|| local.join("state")),
                cache: override_of(&env.xdg_cache_home).unwrap_or_else(|| local.join("cache")),
                launcher: localappdata
                    .join("Programs/Crtalo")
                    .join(binary_name(platform)),
                bin_link: None,
                applications: appdata.join("Microsoft/Windows/Start Menu/Programs"),
                icons: data.join("icons"),
                services: data.join("service"),
                data,
                runtime,
                opencode_config,
                agent_home: home.clone(),
                home: Some(home),
            }
        }
    };
    Ok(dirs)
}

/// The folders with the home folder unknown. They sit under the system temporary folder, so
/// `current` never returns a path that depends on the current folder. Absolute XDG variables still
/// apply, because they say where the person wants their files.
fn fallback(env: &PathEnv, platform: Platform) -> Dirs {
    let base = std::env::temp_dir().join("crtalo-nohome");
    let under = |value: &Option<PathBuf>, name: &str| {
        absolute(value)
            .map(|root| root.join("crtalo"))
            .unwrap_or_else(|| base.join(name))
    };
    let runtime = runtime_of(env).unwrap_or_else(|| std::env::temp_dir().join("crtalo"));
    Dirs {
        config: under(&env.xdg_config_home, "config"),
        data: under(&env.xdg_data_home, "data"),
        state: under(&env.xdg_state_home, "state"),
        cache: under(&env.xdg_cache_home, "cache"),
        runtime,
        launcher: base.join("bin").join(binary_name(platform)),
        bin_link: None,
        applications: base.join("applications"),
        icons: base.join("icons"),
        opencode_config: base.join("opencode"),
        agent_home: base.join("agents"),
        services: base.join("services"),
        home: None,
    }
}

/// The folders for this process, from the environment. Falls back to a folder under the system
/// temporary folder when no home can be found, so callers always get usable absolute paths.
pub fn current() -> Dirs {
    try_current().unwrap_or_else(|_| fallback(&PathEnv::current(), Platform::current()))
}

/// The folders for this process, or the reason none can be found. Callers that must not guess
/// (for example, a feature that is turned off without a home) use this rather than `current`.
pub fn try_current() -> Result<Dirs, String> {
    resolve(&PathEnv::current(), Platform::current())
}

/// The runtime root without the Crtalo name: `XDG_RUNTIME_DIR` when set, else the system
/// temporary folder. Call sites that already name their own folder use this, so their location
/// stays as it was.
pub fn runtime_base() -> PathBuf {
    absolute(&PathEnv::current().xdg_runtime_dir).unwrap_or_else(std::env::temp_dir)
}

/// Crtalo's config folder (settings, hand profile, service token).
pub fn config_dir() -> PathBuf {
    current().config
}

/// Crtalo's data folder (stamps, recents, recovery copies, jobs).
pub fn data_dir() -> PathBuf {
    current().data
}

/// Crtalo's state folder (AI instance markers, live sessions).
pub fn state_dir() -> PathBuf {
    current().state
}

/// Crtalo's cache folder (thumbnails, the build target).
#[allow(dead_code)] // The installer and service code, which come in later changes, read these.
pub fn cache_dir() -> PathBuf {
    current().cache
}

/// The per-user runtime folder.
#[allow(dead_code)] // The installer and service code, which come in later changes, read these.
pub fn runtime_dir() -> PathBuf {
    current().runtime
}

/// The stable path of the installed binary.
#[allow(dead_code)] // The installer and service code, which come in later changes, read these.
pub fn launcher_path() -> PathBuf {
    current().launcher
}

/// The folder for background job files.
pub fn jobs_dir() -> PathBuf {
    current().data.join("jobs")
}

/// Folders the AI `place` tool must never read images from, besides hidden folders. These are
/// Crtalo's own config, state and job folders, and on macOS and Windows the account folders
/// that hold application data (`~/Library`, `AppData`). Reading them would expose other apps'
/// secrets, so the guard stays on even though the paths are not hidden. The list is pure: the
/// caller canonicalizes the entries before it compares paths.
pub fn private_folders(env: &PathEnv, platform: Platform, dirs: &Dirs) -> Vec<PathBuf> {
    let mut folders = vec![
        dirs.config.clone(),
        dirs.state.clone(),
        dirs.data.join("jobs"),
    ];
    let home = absolute(&env.home);
    match platform {
        Platform::Linux => {}
        Platform::MacOs => folders.extend(home.map(|home| home.join("Library"))),
        Platform::Windows => {
            let appdata =
                absolute(&env.appdata).or_else(|| home.as_ref().map(|h| h.join("AppData/Roaming")));
            let localappdata = absolute(&env.localappdata)
                .or_else(|| home.as_ref().map(|h| h.join("AppData/Local")));
            folders.extend(appdata);
            folders.extend(localappdata);
        }
    }
    folders
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn win(text: &str) -> PathBuf {
        PathBuf::from(text)
    }

    fn base(home: &str) -> PathEnv {
        PathEnv {
            home: Some(PathBuf::from(home)),
            temp_dir: Some(PathBuf::from("/tmp/scratch-temp")),
            ..Default::default()
        }
    }

    #[test]
    fn linux_layout_matches_the_xdg_rules() {
        let dirs = resolve(&base("/home/u"), Platform::Linux).unwrap();
        let home = Path::new("/home/u");
        assert_eq!(dirs.config, home.join(".config/crtalo"));
        assert_eq!(dirs.data, home.join(".local/share/crtalo"));
        assert_eq!(dirs.state, home.join(".local/state/crtalo"));
        assert_eq!(dirs.cache, home.join(".cache/crtalo"));
        assert_eq!(dirs.runtime, PathBuf::from("/tmp/scratch-temp/crtalo"));
        assert_eq!(dirs.launcher, home.join(".local/bin/crtalo"));
        assert_eq!(dirs.bin_link, None);
        assert_eq!(dirs.applications, home.join(".local/share/applications"));
        assert_eq!(dirs.icons, home.join(".local/share/icons/hicolor"));
        assert_eq!(dirs.opencode_config, home.join(".config/opencode"));
        assert_eq!(dirs.services, home.join(".config/systemd/user"));
        assert_eq!(dirs.home, Some(home.to_path_buf()));
    }

    #[test]
    fn linux_absolute_xdg_variables_win_and_relative_ones_are_ignored() {
        let env = PathEnv {
            xdg_config_home: Some(PathBuf::from("/xdg/config")),
            xdg_data_home: Some(PathBuf::from("/xdg/data")),
            xdg_state_home: Some(PathBuf::from("/xdg/state")),
            xdg_cache_home: Some(PathBuf::from("/xdg/cache")),
            xdg_runtime_dir: Some(PathBuf::from("/run/user/1000")),
            ..base("/home/u")
        };
        let dirs = resolve(&env, Platform::Linux).unwrap();
        assert_eq!(dirs.config, PathBuf::from("/xdg/config/crtalo"));
        assert_eq!(dirs.data, PathBuf::from("/xdg/data/crtalo"));
        assert_eq!(dirs.state, PathBuf::from("/xdg/state/crtalo"));
        assert_eq!(dirs.cache, PathBuf::from("/xdg/cache/crtalo"));
        assert_eq!(dirs.runtime, PathBuf::from("/run/user/1000"));
        assert_eq!(dirs.applications, PathBuf::from("/xdg/data/applications"));
        assert_eq!(dirs.opencode_config, PathBuf::from("/xdg/config/opencode"));
        assert_eq!(dirs.services, PathBuf::from("/xdg/config/systemd/user"));

        let relative = PathEnv {
            xdg_config_home: None,
            ..base("/home/u")
        };
        let dirs = resolve(&relative, Platform::Linux).unwrap();
        assert_eq!(dirs.config, PathBuf::from("/home/u/.config/crtalo"));
    }

    #[test]
    fn macos_layout_uses_the_library_folders() {
        let home = Path::new("/Users/u");
        let dirs = resolve(&base("/Users/u"), Platform::MacOs).unwrap();
        let support = home.join("Library/Application Support/Crtalo");
        assert_eq!(dirs.config, support.join("config"));
        assert_eq!(dirs.data, support.join("data"));
        assert_eq!(dirs.state, support.join("state"));
        assert_eq!(dirs.cache, home.join("Library/Caches/Crtalo"));
        assert_eq!(
            dirs.launcher,
            home.join("Applications/Crtalo.app/Contents/MacOS/crtalo")
        );
        assert_eq!(dirs.bin_link, Some(home.join(".local/bin/crtalo")));
        assert_eq!(dirs.applications, home.join("Applications"));
        assert_eq!(dirs.icons, support.join("data/icons"));
        assert_eq!(dirs.opencode_config, home.join(".config/opencode"));
        assert_eq!(dirs.services, home.join("Library/LaunchAgents"));
    }

    #[test]
    fn macos_absolute_xdg_variables_still_override_the_four_roots() {
        let env = PathEnv {
            xdg_config_home: Some(PathBuf::from("/xdg/config")),
            xdg_cache_home: Some(PathBuf::from("/xdg/cache")),
            ..base("/Users/u")
        };
        let dirs = resolve(&env, Platform::MacOs).unwrap();
        assert_eq!(dirs.config, PathBuf::from("/xdg/config/crtalo"));
        assert_eq!(dirs.cache, PathBuf::from("/xdg/cache/crtalo"));
        assert_eq!(dirs.opencode_config, PathBuf::from("/xdg/config/opencode"));
        let home = Path::new("/Users/u");
        assert_eq!(
            dirs.data,
            home.join("Library/Application Support/Crtalo/data")
        );
    }

    #[test]
    fn windows_layout_uses_appdata_and_localappdata() {
        let home = win(r"C:\Users\u");
        let appdata = win(r"C:\Users\u\AppData\Roaming");
        let local = win(r"C:\Users\u\AppData\Local");
        let env = PathEnv {
            home: Some(home.clone()),
            appdata: Some(appdata.clone()),
            localappdata: Some(local.clone()),
            temp_dir: Some(win(r"C:\Temp")),
            ..Default::default()
        };
        let dirs = resolve(&env, Platform::Windows).unwrap();
        assert_eq!(dirs.config, appdata.join("Crtalo").join("config"));
        assert_eq!(dirs.data, local.join("Crtalo").join("data"));
        assert_eq!(dirs.state, local.join("Crtalo").join("state"));
        assert_eq!(dirs.cache, local.join("Crtalo").join("cache"));
        assert_eq!(dirs.runtime, win(r"C:\Temp").join("crtalo"));
        assert_eq!(
            dirs.launcher,
            local.join("Programs").join("Crtalo").join("crtalo.exe")
        );
        assert_eq!(dirs.bin_link, None);
        assert_eq!(
            dirs.applications,
            appdata.join("Microsoft/Windows/Start Menu/Programs")
        );
        assert_eq!(dirs.icons, dirs.data.join("icons"));
        assert_eq!(dirs.opencode_config, home.join(".config").join("opencode"));
        assert_eq!(dirs.services, dirs.data.join("service"));
    }

    #[test]
    fn windows_app_folders_fall_back_to_the_home_folder_and_xdg_still_applies() {
        let home = win(r"C:\Users\u");
        let env = PathEnv {
            home: Some(home.clone()),
            temp_dir: Some(win(r"C:\Temp")),
            ..Default::default()
        };
        let dirs = resolve(&env, Platform::Windows).unwrap();
        let appdata = home.join("AppData").join("Roaming");
        let local = home.join("AppData").join("Local");
        assert_eq!(dirs.config, appdata.join("Crtalo").join("config"));
        assert_eq!(dirs.data, local.join("Crtalo").join("data"));

        let env = PathEnv {
            xdg_config_home: Some(win(r"D:\xdg\config")),
            xdg_data_home: Some(win(r"D:\xdg\data")),
            ..env
        };
        let dirs = resolve(&env, Platform::Windows).unwrap();
        assert_eq!(dirs.config, win(r"D:\xdg\config").join("crtalo"));
        assert_eq!(dirs.data, win(r"D:\xdg\data").join("crtalo"));
        assert_eq!(dirs.opencode_config, win(r"D:\xdg\config").join("opencode"));
    }

    #[test]
    fn crtalo_home_puts_everything_under_one_root_on_every_platform() {
        let root = win(r"C:\scratch\od");
        let env = PathEnv {
            crtalo_home: Some(root.clone()),
            xdg_config_home: Some(PathBuf::from("/xdg/config")),
            ..base("/home/u")
        };
        for platform in [Platform::Linux, Platform::MacOs, Platform::Windows] {
            let dirs = resolve(&env, platform).unwrap();
            assert_eq!(dirs.config, root.join("config"), "{platform:?}");
            assert_eq!(dirs.data, root.join("data"), "{platform:?}");
            assert_eq!(dirs.state, root.join("state"), "{platform:?}");
            assert_eq!(dirs.cache, root.join("cache"), "{platform:?}");
            assert_eq!(dirs.bin_link, None, "{platform:?}");
            assert_eq!(
                dirs.applications,
                root.join("integration").join("applications"),
                "{platform:?}"
            );
            assert_eq!(dirs.icons, root.join("integration").join("icons"));
            assert_eq!(
                dirs.opencode_config,
                root.join("integration").join("opencode")
            );
            assert_eq!(dirs.services, root.join("integration").join("services"));
        }
        let linux = resolve(&env, Platform::Linux).unwrap();
        assert_eq!(linux.launcher, root.join("bin").join("crtalo"));
        let windows = resolve(&env, Platform::Windows).unwrap();
        assert_eq!(windows.launcher, root.join("bin").join("crtalo.exe"));
    }

    #[test]
    fn relative_crtalo_home_is_ignored() {
        let env = PathEnv {
            crtalo_home: Some(PathBuf::from("relative/od")),
            ..base("/home/u")
        };
        let dirs = resolve(&env, Platform::Linux).unwrap();
        assert_eq!(dirs.config, PathBuf::from("/home/u/.config/crtalo"));
    }

    #[test]
    fn missing_home_is_an_error_unless_crtalo_home_is_set() {
        let env = PathEnv {
            temp_dir: Some(PathBuf::from("/tmp/scratch-temp")),
            ..Default::default()
        };
        for platform in [Platform::Linux, Platform::MacOs, Platform::Windows] {
            let error = resolve(&env, platform).unwrap_err();
            assert!(error.contains("HOME"), "{platform:?}: {error}");
        }
        let with_home = PathEnv {
            crtalo_home: Some(PathBuf::from("/scratch/od")),
            ..env
        };
        assert!(resolve(&with_home, Platform::Linux).is_ok());
    }

    #[test]
    fn runtime_uses_the_temp_folder_when_xdg_runtime_is_unset() {
        let without = resolve(&base("/home/u"), Platform::Linux).unwrap();
        assert_eq!(without.runtime, PathBuf::from("/tmp/scratch-temp/crtalo"));
        let with = PathEnv {
            xdg_runtime_dir: Some(PathBuf::from("/run/user/7")),
            ..base("/home/u")
        };
        assert_eq!(
            resolve(&with, Platform::MacOs).unwrap().runtime,
            PathBuf::from("/run/user/7")
        );
    }

    #[test]
    fn fallback_folders_are_absolute_and_never_depend_on_the_current_folder() {
        let dirs = fallback(&PathEnv::default(), Platform::Linux);
        for path in [
            &dirs.config,
            &dirs.data,
            &dirs.state,
            &dirs.cache,
            &dirs.runtime,
            &dirs.launcher,
            &dirs.applications,
            &dirs.icons,
            &dirs.opencode_config,
            &dirs.services,
        ] {
            assert!(path.is_absolute(), "{}", path.display());
        }
        assert!(dirs.home.is_none());
        let xdg = PathEnv {
            xdg_data_home: Some(PathBuf::from("/xdg/data")),
            ..Default::default()
        };
        assert_eq!(
            fallback(&xdg, Platform::Linux).data,
            PathBuf::from("/xdg/data/crtalo")
        );
    }

    #[test]
    fn private_folders_cover_crtalo_and_the_account_folders_of_each_platform() {
        let env = base("/home/u");
        let dirs = resolve(&env, Platform::Linux).unwrap();
        let linux = private_folders(&env, Platform::Linux, &dirs);
        assert!(linux.contains(&dirs.config));
        assert!(linux.contains(&dirs.state));
        assert!(linux.contains(&dirs.data.join("jobs")));
        assert_eq!(linux.len(), 3);

        let mac_env = base("/Users/u");
        let mac_dirs = resolve(&mac_env, Platform::MacOs).unwrap();
        let mac = private_folders(&mac_env, Platform::MacOs, &mac_dirs);
        assert!(mac.contains(&PathBuf::from("/Users/u/Library")));
        assert!(mac.contains(&mac_dirs.config));

        let win_env = PathEnv {
            home: Some(win(r"C:\Users\u")),
            temp_dir: Some(win(r"C:\Temp")),
            ..Default::default()
        };
        let win_dirs = resolve(&win_env, Platform::Windows).unwrap();
        let windows = private_folders(&win_env, Platform::Windows, &win_dirs);
        assert!(windows.contains(&win(r"C:\Users\u").join("AppData/Roaming")));
        assert!(windows.contains(&win(r"C:\Users\u").join("AppData/Local")));
        // Linux does not guard the account folders, because its own folders are hidden.
        assert!(!linux.contains(&PathBuf::from("/home/u/Library")));
    }

    #[test]
    fn private_folders_for_windows_use_the_app_data_variables_when_set() {
        let env = PathEnv {
            home: Some(win(r"C:\Users\u")),
            appdata: Some(win(r"E:\roam")),
            localappdata: Some(win(r"E:\local")),
            temp_dir: Some(win(r"C:\Temp")),
            ..Default::default()
        };
        let dirs = resolve(&env, Platform::Windows).unwrap();
        let folders = private_folders(&env, Platform::Windows, &dirs);
        assert!(folders.contains(&win(r"E:\roam")));
        assert!(folders.contains(&win(r"E:\local")));
        assert!(!folders.contains(&win(r"C:\Users\u").join("AppData/Roaming")));
    }
}
