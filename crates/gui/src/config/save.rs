use std::{
    fs,
    io::{self, Write},
    mem,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    thread,
};

use clipleaf_core::log_error;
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
            if let Err(e) = write_settings(source, user, &settings) {
                log_error!("Failed to save the config: {e}");
            }
        });
        if let Err(e) = saved {
            log_error!("Failed to save the config: {e}");
        }
    }
}

static SAVING: Mutex<()> = Mutex::new(());
static PENDING: Mutex<Vec<Setting>> = Mutex::new(Vec::new());

fn write_settings(source: Option<PathBuf>, path: PathBuf, settings: &[Setting]) -> io::Result<()> {
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => match source.filter(|s| *s != path) {
            Some(source) => fs::read_to_string(source)?,
            None => String::new(),
        },
        Err(e) => return Err(e),
    };
    let mut doc = text.parse::<DocumentMut>().map_err(io::Error::other)?;
    for setting in settings {
        doc[setting.key()] = value(setting.value());
    }
    write_atomically(&path, doc.to_string().as_bytes())
}

// a crash mid-write leaves the old file
fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    fs::rename(&tmp, path)
}
