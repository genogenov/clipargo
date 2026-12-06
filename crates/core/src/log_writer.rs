use std::{
    env, fmt,
    fs::File,
    io::{self, IsTerminal, Write},
    os::{fd::AsFd, unix::fs::MetadataExt},
    panic,
    sync::{
        LazyLock,
        atomic::{self, AtomicBool},
    },
};

// Initialized on first use; color is decided once (honors NO_COLOR, see https://no-color.org).
pub static LOGGER: LazyLock<LogWriter> = LazyLock::new(LogWriter::new);

#[derive(Clone, Copy)]
pub struct Colors {
    pub bold: &'static str,
    pub red: &'static str,
    pub green: &'static str,
    pub yellow: &'static str,
    pub cyan: &'static str,
    pub reset: &'static str,
}

macro_rules! bold {
    () => {
        "\x1b[1m"
    };
}
macro_rules! red {
    () => {
        "\x1b[31m"
    };
}
macro_rules! green {
    () => {
        "\x1b[32m"
    };
}
macro_rules! yellow {
    () => {
        "\x1b[33m"
    };
}
macro_rules! cyan {
    () => {
        "\x1b[36m"
    };
}
macro_rules! reset {
    () => {
        "\x1b[0m"
    };
}

const ANSI: Colors = Colors {
    bold: bold!(),
    red: red!(),
    green: green!(),
    yellow: yellow!(),
    cyan: cyan!(),
    reset: reset!(),
};

const PLAIN: Colors = Colors {
    bold: "",
    red: "",
    green: "",
    yellow: "",
    cyan: "",
    reset: "",
};

pub struct LogWriter {
    pub colors: Colors,
    // stderr is the journal: every prefix starts with its "<N>" priority
    journal: bool,
    info_prefix: &'static str,
    warn_prefix: &'static str,
    error_prefix: &'static str,
    debug_prefix: &'static str,
}

static DEBUG_ENABLED: AtomicBool = AtomicBool::new(cfg!(debug_assertions));

pub fn init_logging() {
    match std::env::var_os("CLIPLEAF_LOG").as_deref().and_then(|v| v.to_str()) {
        Some("debug") => DEBUG_ENABLED.store(true, atomic::Ordering::Relaxed),
        Some("off") => DEBUG_ENABLED.store(false, atomic::Ordering::Relaxed),
        _ => {}
    }
}

pub fn install_panic_logger() {
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("<unnamed>");
        let payload = info.payload();
        let message = payload
            .downcast_ref::<&str>()
            .copied()
            .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
            .unwrap_or("Box<dyn Any>");
        match info.location() {
            Some(at) => LOGGER.error(format_args!("thread '{name}' panicked at {}:{}: {message}", at.file(), at.line())),
            None => LOGGER.error(format_args!("thread '{name}' panicked: {message}")),
        }
        if std::env::var_os("RUST_BACKTRACE").is_some() {
            default_hook(info);
        }
    }));
}

#[doc(hidden)]
#[inline(always)]
pub fn debug_enabled() -> bool {
    DEBUG_ENABLED.load(atomic::Ordering::Relaxed)
}

impl LogWriter {
    fn new() -> Self {
        let no_color = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty());
        let colored = io::stderr().is_terminal() && !no_color;
        // journald reads a "<N>" priority prefix and strips it: `journalctl -p warning` works
        let journal = !colored && stderr_is_journal();
        let pick = |color: &'static str, journal_plain: &'static str, plain: &'static str| {
            if colored {
                color
            } else if journal {
                journal_plain
            } else {
                plain
            }
        };
        Self {
            colors: if colored { ANSI } else { PLAIN },
            journal,
            info_prefix: pick(concat!(bold!(), green!(), "info:", reset!()), "<6>info:", "info:"),
            warn_prefix: pick(concat!(bold!(), yellow!(), "warn:", reset!()), "<4>warn:", "warn:"),
            error_prefix: pick(concat!(bold!(), red!(), "error:", reset!()), "<3>error:", "error:"),
            debug_prefix: pick(concat!(bold!(), cyan!(), "debug:", reset!()), "<7>debug:", "debug:"),
        }
    }

    pub fn info(&self, args: fmt::Arguments<'_>) {
        self.write_line(self.info_prefix, args);
    }

    pub fn warn(&self, args: fmt::Arguments<'_>) {
        self.write_line(self.warn_prefix, args);
    }

    pub fn error(&self, args: fmt::Arguments<'_>) {
        self.write_line(self.error_prefix, args);
    }

    #[cold]
    #[inline(never)]
    pub fn debug(&self, args: fmt::Arguments<'_>) {
        self.write_line(self.debug_prefix, args);
    }

    fn write_line(&self, prefix: &str, args: fmt::Arguments<'_>) {
        let mut line = format!("{prefix} {args}\n");
        // journald makes each line a record of its own: each needs the priority
        if self.journal && line.trim_end().contains('\n') {
            let priority = &prefix[..3];
            line = line.trim_end_matches('\n').replace('\n', &format!("\n{priority}")) + "\n";
        }
        let _ = io::stderr().write_all(line.as_bytes());
    }
}

// systemd sets JOURNAL_STREAM to "dev:ino" of the stream it connected stderr to
fn stderr_is_journal() -> bool {
    let Some(stream) = env::var_os("JOURNAL_STREAM") else {
        return false;
    };
    let Ok(meta) = io::stderr().as_fd().try_clone_to_owned().map(File::from).and_then(|f| f.metadata()) else {
        return false;
    };
    stream.to_str() == Some(&format!("{}:{}", meta.dev(), meta.ino()))
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::LOGGER.info(format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => {
        $crate::LOGGER.warn(format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => {
        $crate::LOGGER.error(format_args!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_debug {
    ($($arg:tt)*) => {
        if $crate::debug_enabled() {
            $crate::LOGGER.debug(format_args!($($arg)*));
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_debug_arguments_are_not_evaluated_when_debug_is_off() {
        let evaluated = std::cell::Cell::new(0);
        let count = || {
            evaluated.set(evaluated.get() + 1);
            evaluated.get()
        };
        let default = DEBUG_ENABLED.load(atomic::Ordering::Relaxed);

        DEBUG_ENABLED.store(false, atomic::Ordering::Relaxed);
        crate::log_debug!("never formatted {}", count());
        assert_eq!(evaluated.get(), 0);

        DEBUG_ENABLED.store(true, atomic::Ordering::Relaxed);
        crate::log_debug!("formatted {}", count());
        assert_eq!(evaluated.get(), 1);

        DEBUG_ENABLED.store(default, atomic::Ordering::Relaxed);
    }
}
