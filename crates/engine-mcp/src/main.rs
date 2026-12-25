//! Loads scripts into an empty world and serves it to an MCP client over
//! stdin and stdout.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use engine_core::{Schedule, World};
use engine_mcp::{serve, Access, Server};
use engine_script::{FileError, ScriptFile};

const USAGE: &str = "usage: aegine-mcp [--read-only] [SCRIPT...]";

/// `ScriptFile` loads a file once it stays the same for this long.
const SETTLE: Duration = Duration::from_millis(20);

fn main() -> ExitCode {
    let (access, mut files) = match options(std::env::args_os().skip(1)) {
        Ok(options) => options,
        Err(option) => {
            eprintln!("unknown option '{option}'\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    let (mut world, mut schedule) = (World::new(), Schedule::default());
    let mut server = Server::new(access);
    update(&mut files, &mut server, &mut world, &mut schedule);
    let served = serve(
        &mut server,
        &mut world,
        &mut schedule,
        io::stdin().lock(),
        io::stdout().lock(),
        |server, world, schedule| update(&mut files, server, world, schedule),
    );
    match served {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("aegine-mcp: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Returns an unknown option as an error.
fn options(arguments: impl Iterator<Item = OsString>) -> Result<(Access, Vec<File>), String> {
    let mut access = Access::Control;
    let mut files = Vec::new();
    for argument in arguments {
        if argument == "--read-only" {
            access = Access::Read;
        } else if argument.to_string_lossy().starts_with('-') {
            return Err(argument.to_string_lossy().into_owned());
        } else {
            files.push(File::new(argument.into()));
        }
    }
    Ok((access, files))
}

struct File {
    path: PathBuf,
    script: ScriptFile,
    /// The version that was loaded last, with or without errors.
    loaded: Option<Version>,
    /// Why the current version does not run.
    error: Option<String>,
}

type Version = (SystemTime, u64);

impl File {
    fn new(path: PathBuf) -> File {
        File {
            script: ScriptFile::new(&path),
            path,
            loaded: None,
            error: None,
        }
    }

    /// `None` while the file is missing.
    fn version(&self) -> Option<Version> {
        let file = fs::metadata(&self.path).ok()?;
        Some((file.modified().ok()?, file.len()))
    }

    fn changed(&self) -> bool {
        self.version().is_some_and(|v| self.loaded != Some(v))
    }

    /// Returns whether a version without errors was loaded.
    fn poll(&mut self, world: &mut World, schedule: &mut Schedule) -> bool {
        if self.error.is_some() {
            // Tries the same version again, as other scripts may now have what
            // it needs.
            self.script = ScriptFile::new(&self.path);
        }
        let version = self.version();
        let error = match self.script.poll(world, schedule) {
            Ok(false) => return false,
            Ok(true) => None,
            Err(e @ FileError::Io(_)) => Some(format!("{}: {e}", self.path.display())),
            Err(e) => Some(e.to_string()),
        };
        self.loaded = version;
        if let Some(error) = error.as_ref().filter(|_| error != self.error) {
            eprintln!("{error}");
        }
        self.error = error;
        self.error.is_none()
    }
}

/// Loads the files that changed.
fn update(files: &mut [File], server: &mut Server, world: &mut World, schedule: &mut Schedule) {
    let mut loaded = false;
    for file in &mut *files {
        loaded |= file.poll(world, schedule);
    }
    if files.iter().any(File::changed) {
        sleep(SETTLE);
        for file in files.iter_mut().filter(|f| f.changed()) {
            loaded |= file.poll(world, schedule);
        }
    }
    if loaded {
        for file in files.iter_mut().filter(|f| f.error.is_some()) {
            file.poll(world, schedule);
        }
    }
    server.set_file_errors(files.iter().filter_map(|f| f.error.clone()).collect());
}
