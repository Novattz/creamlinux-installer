//! The log goes to ~/.cache/creamlinux/creamlinux.log, emptied at each start, and to the terminal.

use std::{
    fs::File,
    io::{self, Write},
};

const FILE_NAME: &str = "creamlinux.log";
const DEFAULT_FILTER: &str = "warn,creamlinux=info,creamlinux_core=info";

struct Tee(Option<File>);

impl Write for Tee {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(file) = &mut self.0 {
            // A full disk shouldn't take the terminal output down with it.
            let _ = file.write_all(buf);
        }
        io::stderr().write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        if let Some(file) = &mut self.0 {
            let _ = file.flush();
        }
        io::stderr().flush()
    }
}

pub fn init() {
    let file = crate::paths::cache_dir().and_then(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        File::create(dir.join(FILE_NAME))
            .inspect_err(|error| eprintln!("can't open the log file: {error}"))
            .ok()
    });
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(DEFAULT_FILTER))
        .target(env_logger::Target::Pipe(Box::new(Tee(file))))
        .init();
    log::info!(
        "{} {} started",
        crate::brand::NAME,
        env!("CARGO_PKG_VERSION")
    );
}
