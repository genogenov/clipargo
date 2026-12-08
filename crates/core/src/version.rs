/// "`<binary> <version>`", plus " (`<commit>`)" when `CLIPARGO_COMMIT` was set at build time. A macro, so the
/// binary name and version are the calling crate's; a commit read from the environment keeps builds
/// reproducible, where running `git` at build time wouldn't work from a source tarball.
#[macro_export]
macro_rules! version_line {
    () => {
        match option_env!("CLIPARGO_COMMIT") {
            Some(commit) => format!("{} {} ({commit})", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION")),
            None => format!("{} {}", env!("CARGO_BIN_NAME"), env!("CARGO_PKG_VERSION")),
        }
    };
}
