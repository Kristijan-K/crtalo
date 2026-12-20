//! `crtalo uninstall`: removes the program, the integration files Crtalo wrote, the service and the build
//! folders. It keeps everything the person made: drawings, the OpenCode config, other skills, and any desktop
//! entry they edited. Their settings and data folders go only with `--remove-data`.

use super::exec::{Exec, ServiceCommands};
use super::integrate::{self, MANAGED_MARKER};
use super::manifest;
use super::report::{ask_line, ask_yes_no};
use crate::agents;
use crate::paths::{self, Dirs};
use crate::service_manager;
use std::fs;
use std::io::IsTerminal;
use std::path::{Path, PathBuf};

const USAGE: &str = "Usage: crtalo uninstall [--remove-data] [--yes]";
/// The phrase the person types before the settings and data are deleted.
const CONFIRM_PHRASE: &str = "remove-data";
/// The bundle identifier that the macOS app bundle carries, so a bundle is only removed when it is ours.
const BUNDLE_ID: &str = "app.crtalo.Crtalo";

/// What the uninstall removed and what it kept, for the summary.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removal {
    pub removed: Vec<PathBuf>,
    pub kept: Vec<(PathBuf, String)>,
    pub notes: Vec<String>,
    pub service: Option<String>,
}

/// Runs `crtalo uninstall [--remove-data] [--yes]`.
pub fn run(args: &[String]) -> Result<(), String> {
    let mut remove_data = false;
    let mut yes = false;
    for arg in args {
        match arg.as_str() {
            "--remove-data" => remove_data = true,
            "--yes" => yes = true,
            other => return Err(format!("Unknown option {other}. {USAGE}")),
        }
    }
    let dirs = paths::current();
    let terminal = std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    if !yes {
        if !terminal {
            return Err("This needs --yes: there is no terminal to ask in.".to_string());
        }
        if !ask_yes_no("Remove the Crtalo program and the files Crtalo wrote for it?") {
            return Err("Cancelled. Nothing was removed.".to_string());
        }
    }
    if remove_data && !yes {
        let folders = data_folders(&dirs)
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join("\n  ");
        let answer = ask_line(&format!(
            "This also deletes Crtalo's settings, data and cache folders:\n  {folders}\nType {CONFIRM_PHRASE} to confirm: "
        ));
        if answer.trim() != CONFIRM_PHRASE {
            return Err("Cancelled. Nothing was removed.".to_string());
        }
    }
    let exec = super::exec::SystemExec;
    let removal = uninstall_with(&dirs, &exec, remove_data);
    print_removal(&removal, &dirs, remove_data);
    Ok(())
}

/// The folders that `--remove-data` deletes: config, data, state and cache.
pub fn data_folders(dirs: &Dirs) -> Vec<PathBuf> {
    vec![
        dirs.config.clone(),
        dirs.data.clone(),
        dirs.state.clone(),
        dirs.cache.clone(),
    ]
}

/// The removal itself, with every program run through `exec`. Never deletes a drawing or a file that is not
/// Crtalo's.
pub fn uninstall_with(dirs: &Dirs, exec: &dyn Exec, remove_data: bool) -> Removal {
    let mut removal = Removal::default();

    if let service_manager::Status::Installed { .. } =
        service_manager::status_using(dirs, &ServiceCommands(exec))
    {
        match service_manager::uninstall_using(dirs, &ServiceCommands(exec)) {
            Ok(message) => removal.service = Some(message),
            Err(error) => removal
                .notes
                .push(format!("The service could not be removed: {error}")),
        }
    }

    match bundle_of(dirs) {
        // The whole bundle goes, viewer inside it included.
        Some(bundle) => remove_path(&bundle, &mut removal),
        None => {
            remove_launcher(dirs, &mut removal);
            // The browser viewer Crtalo installed is removed only when it carries
            // Crtalo's ownership marker. Anything else at that folder — the person's
            // own web build, a symlink, a folder that predates marking — is kept and
            // named in the summary, never deleted on a guess.
            if let Some(web) = super::viewer_install_dir(dirs) {
                match fs::symlink_metadata(&web) {
                    Err(_) => {}
                    Ok(meta) if meta.file_type().is_symlink() => removal
                        .kept
                        .push((web, "a symlink; Crtalo leaves it alone".to_string())),
                    Ok(_) if super::is_owned_viewer_dir(&web) => {
                        remove_path_if_exists(&web, &mut removal);
                    }
                    Ok(_) => removal.kept.push((
                        web,
                        "a folder Crtalo did not install as its viewer; Crtalo leaves it alone"
                            .to_string(),
                    )),
                }
            }
        }
    }
    remove_path_if_exists(&dirs.launcher.with_extension("com"), &mut removal);
    if let Some(link) = &dirs.bin_link {
        remove_link_to(link, &dirs.launcher, &mut removal);
    }

    let desktop = dirs.applications.join("crtalo.desktop");
    match fs::read_to_string(&desktop) {
        Ok(text) if is_ours_desktop(&text, &dirs.launcher) => remove_path(&desktop, &mut removal),
        Ok(_) => removal.kept.push((
            desktop,
            "a desktop entry you edited; Crtalo leaves it alone".to_string(),
        )),
        Err(_) => {}
    }
    remove_path_if_exists(&dirs.icons.join("scalable/apps/crtalo.svg"), &mut removal);
    remove_path_if_exists(&dirs.icons.join("256x256/apps/crtalo.png"), &mut removal);
    remove_path_if_exists(&dirs.applications.join("Crtalo.lnk"), &mut removal);

    remove_skill(dirs, &mut removal);

    remove_path_if_exists(&dirs.data.join("versions"), &mut removal);
    remove_path_if_exists(&dirs.data.join("source"), &mut removal);
    remove_path_if_exists(&dirs.cache.join("target"), &mut removal);
    remove_path_if_exists(&manifest::path(dirs), &mut removal);

    if remove_data {
        for folder in data_folders(dirs) {
            if folder_is_safe_to_delete(&folder, dirs) {
                remove_path_if_exists(&folder, &mut removal);
            } else {
                removal.notes.push(format!(
                    "Did not delete {}: it contains your OpenCode settings or your home folder.",
                    folder.display()
                ));
            }
        }
    } else {
        for folder in data_folders(dirs) {
            if folder.exists() {
                removal.kept.push((
                    folder,
                    "your settings and data; use --remove-data to delete them".to_string(),
                ));
            }
        }
    }
    removal.kept.push((
        dirs.opencode_config.clone(),
        "your OpenCode config and other skills".to_string(),
    ));
    removal
}

/// Removes the skill from every agent's skills folder, then the shared copy. A link goes only when it
/// points at the shared copy, and a folder only when it carries Crtalo's `VERSION` file. The person's
/// own folders, links and other skills stay.
fn remove_skill(dirs: &Dirs, removal: &mut Removal) {
    let canonical = agents::canonical_skill_dir(dirs);
    for (_, path) in agents::skill_targets(dirs) {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            if integrate::points_at(&path, &canonical) {
                remove_path(&path, removal);
            } else {
                removal.kept.push((
                    path,
                    "a link that does not point at Crtalo's skill; Crtalo leaves it alone"
                        .to_string(),
                ));
            }
        } else if meta.is_dir() && path.join("VERSION").is_file() {
            remove_path(&path, removal);
        } else {
            removal.kept.push((
                path,
                "a skill folder that is not Crtalo's (no VERSION file)".to_string(),
            ));
        }
    }
    if canonical.join("VERSION").is_file() {
        remove_path(&canonical, removal);
        // The skills folder under the data folder is removed only when nothing else is in it.
        let _ = fs::remove_dir(dirs.data.join("skills"));
    } else if canonical.exists() {
        removal.kept.push((
            canonical,
            "a skill folder that is not Crtalo's (no VERSION file)".to_string(),
        ));
    }
}

/// The macOS app bundle that holds the launcher, when it is Crtalo's own bundle.
fn bundle_of(dirs: &Dirs) -> Option<PathBuf> {
    let bundle = super::bundle_root(&dirs.launcher)?;
    let plist = fs::read_to_string(bundle.join("Contents").join("Info.plist")).ok()?;
    plist.contains(BUNDLE_ID).then_some(bundle)
}

/// Removes the launcher. A running Windows program cannot delete itself, so it is renamed aside instead and the
/// person is told to delete the renamed file by hand.
fn remove_launcher(dirs: &Dirs, removal: &mut Removal) {
    if !dirs.launcher.exists() && fs::symlink_metadata(&dirs.launcher).is_err() {
        return;
    }
    if cfg!(windows) {
        let aside = dirs.launcher.with_file_name("crtalo.old.exe");
        match fs::rename(&dirs.launcher, &aside) {
            Ok(()) => {
                removal.removed.push(dirs.launcher.clone());
                removal.notes.push(format!(
                    "{} is renamed to {}: Windows cannot delete a program while it runs. Delete it by hand, or it is removed the next time Crtalo starts.",
                    dirs.launcher.display(),
                    aside.display()
                ));
            }
            Err(error) => removal.kept.push((
                dirs.launcher.clone(),
                format!("it could not be renamed ({error})"),
            )),
        }
    } else {
        remove_path(&dirs.launcher, removal);
    }
}

/// Removes the command-line link, but only when it points at this launcher.
fn remove_link_to(link: &Path, launcher: &Path, removal: &mut Removal) {
    let Ok(meta) = fs::symlink_metadata(link) else {
        return;
    };
    if meta.file_type().is_symlink() && fs::read_link(link).is_ok_and(|target| target == launcher) {
        remove_path(link, removal);
    }
}

/// A desktop entry is Crtalo's when it carries the managed switch or the marker, or is the old script's
/// entry that runs this launcher.
fn is_ours_desktop(text: &str, launcher: &Path) -> bool {
    let legacy = format!("Exec={} --file %F", launcher.display());
    text.contains(MANAGED_MARKER)
        || text
            .lines()
            .any(|line| line.trim() == "X-Crtalo-Managed=true")
        || text.lines().any(|line| line.trim_end() == legacy)
}

/// A folder that `--remove-data` must never delete: the home folder itself, or any folder that holds the
/// OpenCode config.
fn folder_is_safe_to_delete(folder: &Path, dirs: &Dirs) -> bool {
    if dirs.home.as_deref() == Some(folder) {
        return false;
    }
    !dirs.opencode_config.starts_with(folder)
}

fn remove_path_if_exists(path: &Path, removal: &mut Removal) {
    if fs::symlink_metadata(path).is_ok() {
        remove_path(path, removal);
    }
}

fn remove_path(path: &Path, removal: &mut Removal) {
    let result = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(_) => return,
    };
    match result {
        Ok(()) => removal.removed.push(path.to_path_buf()),
        Err(error) => removal
            .notes
            .push(format!("Could not remove {}: {error}", path.display())),
    }
}

fn print_removal(removal: &Removal, dirs: &Dirs, remove_data: bool) {
    if let Some(message) = &removal.service {
        println!("{message}");
    }
    for path in &removal.removed {
        println!("Removed {}", path.display());
    }
    for (path, why) in &removal.kept {
        println!("Kept {}: {why}", path.display());
    }
    for note in &removal.notes {
        println!("{note}");
    }
    println!("Crtalo is uninstalled. Your drawings were not touched.");
    if !remove_data {
        println!(
            "Your settings and data were kept. To delete them too, run crtalo uninstall --remove-data (in {}).",
            dirs.config.display()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::super::exec::{Exec, Output};
    use super::*;
    use crate::paths::{PathEnv, Platform};
    use std::cell::RefCell;

    /// An Exec that answers every program with a failure, so no service manager is ever reached.
    struct Silent(RefCell<Vec<String>>);

    impl Exec for Silent {
        fn run(
            &self,
            program: &str,
            _args: &[String],
            _cwd: Option<&Path>,
            _env: &[(String, String)],
            _on_stderr_line: &mut dyn FnMut(&str),
        ) -> Result<Output, String> {
            self.0.borrow_mut().push(program.to_string());
            Ok(Output::default())
        }
    }

    fn scratch(name: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "crtalo-uninstall-{name}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("scratch folder");
        dir
    }

    fn dirs_in(root: &Path) -> Dirs {
        let env = PathEnv {
            crtalo_home: Some(root.join("home")),
            xdg_runtime_dir: Some(root.join("run")),
            home: Some(root.join("user")),
            ..PathEnv::default()
        };
        paths::resolve(&env, Platform::Linux).expect("resolve")
    }

    fn write(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    #[test]
    fn removes_the_viewer_beside_the_launcher_only_when_it_is_a_build() {
        let root = scratch("viewer");
        let dirs = dirs_in(&root);
        write(&dirs.launcher, "binary");
        let web = dirs.launcher.parent().unwrap().join("web");
        write(&web.join("index.html"), "page");
        write(&web.join("app_bg.wasm"), "wasm");
        write(
            &web.join(".crtalo-viewer"),
            "Installed by Crtalo for the browser viewer. Safe for Crtalo to replace or remove.\n",
        );

        let removal = uninstall_with(&dirs, &Silent(RefCell::new(Vec::new())), false);

        assert!(!web.exists(), "the installed viewer goes with the program");
        assert!(removal.removed.contains(&web));

        // A web folder that is not a viewer build is the person's own folder: it stays.
        let root = scratch("viewer-keep");
        let dirs = dirs_in(&root);
        write(&dirs.launcher, "binary");
        let web = dirs.launcher.parent().unwrap().join("web");
        write(&web.join("notes.txt"), "mine");

        let removal = uninstall_with(&dirs, &Silent(RefCell::new(Vec::new())), false);

        assert!(web.join("notes.txt").is_file());
        assert!(!removal.removed.contains(&web));

        // A viewer-looking build without Crtalo's marker is likewise not Crtalo's to delete,
        // however viewer-like its contents are.
        let root = scratch("viewer-unmarked");
        let dirs = dirs_in(&root);
        write(&dirs.launcher, "binary");
        let web = dirs.launcher.parent().unwrap().join("web");
        write(&web.join("index.html"), "page");
        write(&web.join("app_bg.wasm"), "wasm");
        write(&web.join("mine.txt"), "mine");

        let removal = uninstall_with(&dirs, &Silent(RefCell::new(Vec::new())), false);

        assert!(web.join("mine.txt").is_file());
        assert!(!removal.removed.contains(&web));
        assert!(removal.kept.iter().any(|(p, _)| p == &web));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn removes_managed_files_and_keeps_customised_ones_and_user_data() {
        let root = scratch("managed");
        let dirs = dirs_in(&root);
        write(&dirs.launcher, "binary");
        let managed = format!("[Desktop Entry]\nName=Crtalo\n# {MANAGED_MARKER}.\n");
        write(&dirs.applications.join("crtalo.desktop"), &managed);
        write(&dirs.icons.join("scalable/apps/crtalo.svg"), "<svg/>");
        write(&dirs.data.join("versions/0.2.0-abc/crtalo"), "old");
        write(&dirs.data.join("install.json"), "{}");
        write(&dirs.cache.join("target/release/crtalo"), "build");
        let skill = dirs.opencode_config.join("skills/crtalo");
        write(&skill.join("VERSION"), "0.2.0");
        write(&skill.join("SKILL.md"), "skill");
        let other_skill = dirs.opencode_config.join("skills/other");
        write(&other_skill.join("SKILL.md"), "other");
        write(&dirs.opencode_config.join("opencode.json"), "{}");
        write(&dirs.data.join("jobs/1/job.json"), "{}");
        let drawing = root.join("user/drawing.rune-canvas.json");
        write(&drawing, "{}");

        let exec = Silent(RefCell::new(Vec::new()));
        let removal = uninstall_with(&dirs, &exec, false);

        assert!(!dirs.launcher.exists());
        assert!(!dirs.applications.join("crtalo.desktop").exists());
        assert!(!dirs.icons.join("scalable/apps/crtalo.svg").exists());
        assert!(!dirs.data.join("versions").exists());
        assert!(!dirs.data.join("install.json").exists());
        assert!(!dirs.cache.join("target").exists());
        assert!(!skill.exists());
        assert!(
            other_skill.join("SKILL.md").is_file(),
            "another skill is kept"
        );
        assert!(
            dirs.opencode_config.join("opencode.json").is_file(),
            "opencode.json is kept"
        );
        assert!(
            dirs.data.join("jobs/1/job.json").is_file(),
            "user job data is kept without --remove-data"
        );
        assert!(drawing.is_file(), "drawings are never touched");
        assert!(removal.removed.contains(&dirs.launcher));
        assert!(removal.kept.iter().any(|(p, _)| p == &dirs.opencode_config));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn keeps_a_desktop_entry_the_person_wrote_and_a_skill_folder_without_a_version_file() {
        let root = scratch("customised");
        let dirs = dirs_in(&root);
        write(
            &dirs.applications.join("crtalo.desktop"),
            "[Desktop Entry]\nName=My Crtalo\n",
        );
        let skill = dirs.opencode_config.join("skills/crtalo");
        write(&skill.join("SKILL.md"), "mine");

        let removal = uninstall_with(&dirs, &Silent(RefCell::new(Vec::new())), false);

        assert!(dirs.applications.join("crtalo.desktop").is_file());
        assert!(skill.join("SKILL.md").is_file());
        assert_eq!(
            removal
                .kept
                .iter()
                .filter(|(p, _)| p.ends_with("crtalo.desktop") || p == &skill)
                .count(),
            2
        );
        let _ = fs::remove_dir_all(root);
    }

    #[cfg(unix)]
    #[test]
    fn uninstall_removes_the_skill_links_and_shared_copy_and_keeps_the_persons_own() {
        use crate::agents::Agent;
        use crate::install::integrate::{install_skill, link_skills};
        let root = scratch("skill-links");
        let dirs = dirs_in(&root);
        let shared = install_skill(&dirs).expect("shared copy");
        let present = |agent: Agent| matches!(agent, Agent::Claude | Agent::Codex);
        let (_, warnings) = link_skills(&dirs, &present, false);
        assert!(warnings.is_empty());
        let gemini = Agent::Gemini.skill_path(&dirs);
        write(&gemini.join("SKILL.md"), "mine");
        let other = Agent::Claude.skills_dir(&dirs).join("other");
        write(&other.join("SKILL.md"), "other");
        let claude_config = Agent::Claude.config_dir(&dirs);
        write(&claude_config.join("settings.json"), "{}");

        let removal = uninstall_with(&dirs, &Silent(RefCell::new(Vec::new())), false);

        assert!(fs::symlink_metadata(Agent::Claude.skill_path(&dirs)).is_err());
        assert!(fs::symlink_metadata(Agent::Codex.skill_path(&dirs)).is_err());
        assert!(!shared.exists(), "the shared copy is removed");
        assert!(
            gemini.join("SKILL.md").is_file(),
            "the person's folder stays"
        );
        assert!(other.join("SKILL.md").is_file(), "another skill stays");
        assert!(
            claude_config.join("settings.json").is_file(),
            "the agent's config stays"
        );
        assert!(removal.kept.iter().any(|(p, _)| p == &gemini));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn remove_data_deletes_settings_and_data_folders_but_never_the_home_folder() {
        let root = scratch("data");
        let dirs = dirs_in(&root);
        write(&dirs.config.join("settings.json"), "{}");
        write(&dirs.data.join("schema.json"), "{}");
        write(&dirs.state.join("service.json"), "{}");
        let exec = Silent(RefCell::new(Vec::new()));

        let removal = uninstall_with(&dirs, &exec, true);

        assert!(!dirs.config.exists());
        assert!(!dirs.data.exists());
        assert!(!dirs.state.exists());
        assert!(removal.removed.contains(&dirs.config));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_folder_holding_the_opencode_config_is_never_deleted() {
        let root = scratch("guard");
        let dirs = dirs_in(&root);
        assert!(!folder_is_safe_to_delete(
            dirs.opencode_config.parent().unwrap(),
            &dirs
        ));
        assert!(!folder_is_safe_to_delete(
            dirs.home.as_ref().unwrap(),
            &dirs
        ));
        assert!(folder_is_safe_to_delete(&dirs.data, &dirs));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn the_command_line_link_is_removed_only_when_it_points_at_the_launcher() {
        let root = scratch("link");
        let launcher = root.join("bin/crtalo");
        write(&launcher, "binary");
        let other = root.join("other/crtalo");
        write(&other, "other");
        let link = root.join("local-bin/crtalo");
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&other, &link).unwrap();
        let mut removal = Removal::default();
        remove_link_to(&link, &launcher, &mut removal);
        #[cfg(unix)]
        assert!(
            fs::symlink_metadata(&link).is_ok(),
            "a link to another program stays"
        );
        let _ = fs::remove_dir_all(root);
    }
}
