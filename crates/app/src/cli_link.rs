//! Links the bundled `marathon` command into `~/.local/bin`, the same place
//! `install.sh` puts it, so an app dragged out of the DMG gets the command
//! too. Runs at every launch, so the link follows the copy of Marathon the
//! user last opened (the CLI and the app must be the same version).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// What is at the link path now.
#[derive(Debug)]
enum Existing {
    Missing,
    Symlink(PathBuf),
    /// A file or folder that isn't a symlink, such as the `marathon`
    /// script uv or pipx install there. Never ours to replace.
    Other,
}

/// Whether `helper` (a canonical path) should be linked at the link path.
fn should_link(helper: &Path, existing: &Existing) -> bool {
    let path = helper.to_string_lossy();
    // A copy that is about to move or go away: the mounted DMG, macOS
    // running a quarantined app from a random read-only folder, or a
    // Homebrew install, which links its own `bin/marathon`.
    let transient = path.starts_with("/Volumes/")
        || path.contains("/AppTranslocation/")
        || path.contains("/Cellar/");
    if transient || !path.ends_with(".app/Contents/Helpers/marathon") {
        return false;
    }
    match existing {
        Existing::Missing => true,
        // Ours already, or another Marathon.app's (an older copy, one
        // that was deleted, or the one install.sh put in ~/Applications).
        Existing::Symlink(target) => {
            target != helper
                && target
                    .to_string_lossy()
                    .contains("Marathon.app/Contents/Helpers/")
        }
        Existing::Other => false,
    }
}

/// Creates or updates `~/.local/bin/marathon`. Failures are logged, never
/// fatal: the menu bar app works without the command.
pub fn ensure() {
    if let Err(e) = try_ensure() {
        eprintln!("Marathon: couldn't link the marathon command into ~/.local/bin: {e}");
    }
}

fn try_ensure() -> io::Result<()> {
    let Some(home) = std::env::var_os("HOME") else {
        return Ok(());
    };
    // Contents/MacOS/Marathon -> Contents/Helpers/marathon, symlinks
    // resolved so a Homebrew copy opened through ~/Applications is seen
    // as the Cellar path it really is.
    let exe = std::env::current_exe()?.canonicalize()?;
    let Some(contents) = exe.parent().and_then(Path::parent) else {
        return Ok(());
    };
    let Ok(helper) = contents.join("Helpers/marathon").canonicalize() else {
        return Ok(()); // a dev build run outside a bundle
    };
    let dir = Path::new(&home).join(".local/bin");
    let link = dir.join("marathon");
    let existing = match fs::read_link(&link) {
        Ok(target) => Existing::Symlink(target),
        Err(_) if fs::symlink_metadata(&link).is_ok() => Existing::Other,
        Err(_) => Existing::Missing,
    };
    if !should_link(&helper, &existing) {
        return Ok(());
    }
    fs::create_dir_all(&dir)?;
    // Swap in the new link atomically, so `marathon` never goes missing.
    let tmp = dir.join(format!(".marathon.{}", std::process::id()));
    let _ = fs::remove_file(&tmp);
    std::os::unix::fs::symlink(&helper, &tmp)?;
    fs::rename(&tmp, &link).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_only_a_settled_app_over_nothing_or_another_marathon() {
        let apps = Path::new("/Applications/Marathon.app/Contents/Helpers/marathon");
        let home_apps =
            PathBuf::from("/Users/a/Applications/Marathon.app/Contents/Helpers/marathon");
        let link = |p: &str, e: &Existing| should_link(Path::new(p), e);

        assert!(should_link(apps, &Existing::Missing));
        assert!(should_link(apps, &Existing::Symlink(home_apps.clone())));
        assert!(!should_link(apps, &Existing::Symlink(apps.to_path_buf())));
        // Someone else's command, or uv/pipx's script, stays.
        assert!(!should_link(
            apps,
            &Existing::Symlink("/opt/tool/bin/marathon".into())
        ));
        assert!(!should_link(apps, &Existing::Other));
        // Copies that move or go away, and Homebrew's own.
        let gone = [
            "/Volumes/Marathon/Marathon.app/Contents/Helpers/marathon",
            "/private/var/folders/x/T/AppTranslocation/1/d/Marathon.app/Contents/Helpers/marathon",
            "/opt/homebrew/Cellar/marathon/0.1.4/Marathon.app/Contents/Helpers/marathon",
            "/Users/a/marathon/target/release/marathon",
        ];
        for p in gone {
            assert!(!link(p, &Existing::Missing), "{p}");
        }
    }
}
