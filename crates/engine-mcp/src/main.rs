//! Loads scripts into an empty world and serves it to an MCP client over
//! stdin and stdout.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread::sleep;
use std::time::{Duration, SystemTime};

use engine_core::{Schedule, World};
use engine_mcp::{serve, Access, Server};
use engine_script::{load, waiting_scripts, FileError, ScriptFile};

const USAGE: &str = "usage: aegine-mcp [--read-only] [SCRIPT...]";

/// `ScriptFile` loads a file once it stays the same for this long.
const SETTLE: Duration = Duration::from_millis(20);

fn main() -> ExitCode {
    let (access, mut files) = match options(std::env::args_os().skip(1)) {
        Ok(options) => options,
        Err(option) => {
            say(&format!("unknown option '{option}'\n{USAGE}"));
            return ExitCode::from(2);
        }
    };
    let (mut world, mut schedule) = (World::new(), Schedule::default());
    let mut server = Server::new(access);
    for file in &files {
        // Takes its place in the order, even if the file has errors or is missing.
        let name = file.name();
        load(&name, "", &mut world, &mut schedule).expect("an empty script fits");
    }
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
            say(&format!("aegine-mcp: {e}"));
            ExitCode::FAILURE
        }
    }
}

/// Writes a last message to stderr. Only for the end of the program: a client that
/// does not read stderr would stop the program sooner or later. Problems with
/// scripts are in the tool `errors`.
fn say(message: &str) {
    // The client may have closed stderr.
    let _ = writeln!(io::stderr(), "{message}");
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
    problem: Option<Problem>,
}

type Version = (SystemTime, u64);

/// Why the current version of a file does not run.
enum Problem {
    Unreadable(String),
    /// It waits until other scripts have what it needs.
    Errors(String),
}

impl File {
    fn new(path: PathBuf) -> File {
        File {
            script: ScriptFile::new(&path),
            path,
            loaded: None,
            problem: None,
        }
    }

    /// The name of its script.
    fn name(&self) -> String {
        self.path.to_string_lossy().into_owned()
    }

    /// `None` while the file is missing.
    fn version(&self) -> Option<Version> {
        let file = fs::metadata(&self.path).ok()?;
        Some((file.modified().ok()?, file.len()))
    }

    fn changed(&self) -> bool {
        self.version().is_some_and(|v| self.loaded != Some(v))
    }

    fn has_errors(&self) -> bool {
        matches!(self.problem, Some(Problem::Errors(_)))
    }

    /// Loads the same version again.
    fn retry(&mut self, world: &mut World, schedule: &mut Schedule) -> bool {
        self.script = ScriptFile::new(&self.path);
        self.poll(world, schedule)
    }

    /// Returns whether a version without errors was loaded.
    fn poll(&mut self, world: &mut World, schedule: &mut Schedule) -> bool {
        if self.problem.is_some() && self.changed() || self.unreadable() {
            // Reports a problem again even if it is the same as before.
            self.script = ScriptFile::new(&self.path);
        }
        let version = self.version();
        self.problem = match self.script.poll(world, schedule) {
            Ok(false) => return false,
            Ok(true) => None,
            Err(e @ FileError::Io(_)) => {
                let error = format!("{}: {e}", self.path.display());
                Some(Problem::Unreadable(error))
            }
            Err(e) => Some(Problem::Errors(e.to_string())),
        };
        self.loaded = version;
        self.problem.is_none()
    }

    fn unreadable(&self) -> bool {
        matches!(self.problem, Some(Problem::Unreadable(_)))
    }
}

/// Loads the files that changed.
fn update(files: &mut [File], server: &mut Server, world: &mut World, schedule: &mut Schedule) {
    let mut loaded = server.take_loaded();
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
        let waiting: Vec<String> = waiting_scripts(world).into_iter().map(Into::into).collect();
        for file in files.iter_mut().filter(|f| f.has_errors()) {
            if waiting.contains(&file.name()) {
                // Finds out which errors are left.
                file.retry(world, schedule);
            } else {
                file.problem = None;
            }
        }
    }
    let errors = files.iter().filter_map(|f| match f.problem.as_ref()? {
        Problem::Unreadable(error) | Problem::Errors(error) => Some(error.clone()),
    });
    server.set_file_errors(errors.collect());
}
