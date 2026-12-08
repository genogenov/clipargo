use std::{
    fs,
    io::{self, Write},
    mem,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    thread,
};

use clipargo_core::log_error;
use toml_edit::{DocumentMut, value};

use super::{Config, Setting};

impl Config {
    pub fn save(&mut self, setting: Setting) {
        setting.apply(self);
        {
            // a newer value of the same setting replaces the one not written yet
            let mut pending = PENDING.lock().unwrap_or_else(PoisonError::into_inner);
            pending.retain(|s| mem::discriminant(s) != mem::discriminant(&setting));
            pending.push(setting);
        }
        let Some(ref user_path) = self.user_config_path else {
            return log_error!("Failed to save {}: no HOME or XDG_CONFIG_HOME", setting.key());
        };
        let source = self.source_path.clone();
        let user = user_path.clone();

        let saved = thread::Builder::new().name("config-save".into()).spawn(move || {
            // saves run one at a time; each writes whatever is pending, so the last click wins
            let _one_at_a_time = SAVING.lock().unwrap_or_else(PoisonError::into_inner);
            let settings = mem::take(&mut *PENDING.lock().unwrap_or_else(PoisonError::into_inner));
            if settings.is_empty() {
                return; // an earlier save wrote them
            }
            if let Err(e) = write_settings(source, &user, &settings) {
                log_error!("Failed to save the config {}: {e}", &user.display());
            }
        });
        if let Err(e) = saved {
            log_error!("Failed to save the config: {e}");
        }
    }
}

static SAVING: Mutex<()> = Mutex::new(());
static PENDING: Mutex<Vec<Setting>> = Mutex::new(Vec::new());

fn write_settings(source: Option<PathBuf>, path: &Path, settings: &[Setting]) -> io::Result<()> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => match source.filter(|s| *s != *path) {
            Some(source) => fs::read_to_string(source)?,
            None => String::new(),
        },
        Err(e) => return Err(e),
    };
    let mut doc = text.parse::<DocumentMut>().map_err(io::Error::other)?;
    for setting in settings {
        match doc.get_mut(setting.key()).and_then(|item| item.as_value_mut()) {
            // the value's decor holds the spaces and the comment around it on its line
            Some(old) => {
                let decor = old.decor().clone();
                *old = setting.value();
                *old.decor_mut() = decor;
            }
            None => doc[setting.key()] = value(setting.value()),
        }
    }
    write_atomically(path, doc.to_string().as_bytes())
}

// a crash mid-write leaves the old file. a symlink (dotfiles) stays: its target is written,
// with the permissions it had
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    let permissions = fs::metadata(&target).ok().map(|m| m.permissions());
    let tmp = target.with_extension("toml.tmp");
    let mut file = fs::File::create(&tmp)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, &target)
}

#[cfg(test)]
mod tests {
    use std::{
        sync::atomic::{AtomicU32, Ordering},
        time::{Duration, Instant},
    };

    use super::*;

    /// A fresh dir, removed when dropped.
    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let path = std::env::temp_dir().join(format!("clipargo-gui-save-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const COMMENTED: &str = "# my settings\nauto_paste = true # on\nsearch_mode = \"all_words\"\n\n[rows]\ntext_lines = 3\n";

    #[test]
    fn a_save_changes_only_its_key_and_keeps_comments_and_the_other_settings() {
        let dir = Dir::new();
        let path = dir.0.join("config.toml");
        fs::write(&path, COMMENTED).unwrap();

        write_settings(None, &path, &[Setting::AutoPaste(false)]).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            COMMENTED.replace("auto_paste = true", "auto_paste = false")
        );
        assert!(!dir.0.join("config.toml.tmp").exists());
    }

    #[test]
    fn the_first_save_copies_the_system_file_and_creates_the_users_dir() {
        let dir = Dir::new();
        let system = dir.0.join("etc/config.toml");
        fs::create_dir_all(system.parent().unwrap()).unwrap();
        fs::write(&system, COMMENTED).unwrap();
        let user = dir.0.join("home/clipargo-default-gui/config.toml");

        write_settings(Some(system.clone()), &user, &[Setting::AutoPaste(false)]).unwrap();
        assert_eq!(
            fs::read_to_string(&user).unwrap(),
            COMMENTED.replace("auto_paste = true", "auto_paste = false")
        );
        assert_eq!(fs::read_to_string(&system).unwrap(), COMMENTED, "the system file is never written");

        // from then on the user's own file is the one changed
        fs::write(&user, "auto_paste = false\n# mine\n").unwrap();
        write_settings(Some(system), &user, &[Setting::AutoPaste(true)]).unwrap();
        assert_eq!(fs::read_to_string(&user).unwrap(), "auto_paste = true\n# mine\n");
    }

    #[test]
    fn with_no_file_at_all_a_save_writes_just_its_key() {
        let dir = Dir::new();
        let path = dir.0.join("config.toml");
        write_settings(None, &path, &[Setting::AutoPaste(false)]).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "auto_paste = false\n");
    }

    #[test]
    fn a_file_that_is_not_toml_is_never_rewritten() {
        let dir = Dir::new();
        let path = dir.0.join("config.toml");
        fs::write(&path, "auto_paste = \n# half edited\n").unwrap();
        assert!(write_settings(None, &path, &[Setting::AutoPaste(false)]).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "auto_paste = \n# half edited\n");
    }

    #[test]
    fn a_save_keeps_the_files_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = Dir::new();
        let path = dir.0.join("config.toml");
        fs::write(&path, COMMENTED).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

        write_settings(None, &path, &[Setting::AutoPaste(false)]).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn a_symlinked_file_stays_a_link_and_its_target_gets_the_change() {
        let dir = Dir::new();
        let target = dir.0.join("dotfiles/config.toml");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, COMMENTED).unwrap();
        let link = dir.0.join("config.toml");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        write_settings(None, &link, &[Setting::AutoPaste(false)]).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(
            fs::read_to_string(&target).unwrap(),
            COMMENTED.replace("auto_paste = true", "auto_paste = false")
        );
    }

    #[test]
    fn quick_toggles_end_with_the_last_value_in_the_file() {
        let dir = Dir::new();
        let path = dir.0.join("config.toml");
        fs::write(&path, COMMENTED).unwrap();
        let mut config = Config {
            user_config_path: Some(path.clone()),
            source_path: Some(path.clone()),
            ..Config::default()
        };

        for i in 0..5 {
            config.save(Setting::AutoPaste(i % 2 == 1)); // ends on false
        }
        assert!(!config.auto_paste, "applied in memory at once");
        let expected = COMMENTED.replace("auto_paste = true", "auto_paste = false");
        let start = Instant::now();
        while fs::read_to_string(&path).unwrap() != expected {
            assert!(start.elapsed() < Duration::from_secs(5), "{}", fs::read_to_string(&path).unwrap());
            thread::sleep(Duration::from_millis(5));
        }
        // whatever save thread runs last finds nothing left to write
        thread::sleep(Duration::from_millis(100));
        assert_eq!(fs::read_to_string(&path).unwrap(), expected);
    }
}
