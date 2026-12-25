use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use engine_core::{Schedule, World};

use crate::live::{load, LoadError};

/// A script file that is loaded again whenever it changes.
pub struct ScriptFile {
    path: PathBuf,
    /// The version that was read last.
    read: Option<Version>,
    /// The version at the last poll.
    seen: Option<Version>,
}

/// Tells versions of a file apart without reading it: when it was modified, and
/// its size.
type Version = (SystemTime, u64);

impl ScriptFile {
    /// Does not read the file yet.
    pub fn new(path: impl AsRef<Path>) -> ScriptFile {
        ScriptFile {
            path: path.as_ref().to_owned(),
            read: None,
            seen: None,
        }
    }

    /// Loads the file with `load` if it changed since the last time. Returns
    /// whether it did. Call this between frames, as often as every frame.
    ///
    /// The first call loads the file at once. Later changes load when the file
    /// stays the same for one more call, because an editor may write it in
    /// several steps. While the file is missing, the loaded script keeps running.
    pub fn poll(&mut self, world: &mut World, schedule: &mut Schedule) -> Result<bool, FileError> {
        let version = match self.version() {
            Err(e) if e.kind() == io::ErrorKind::NotFound && self.read.is_some() => {
                return Ok(false);
            }
            version => Some(version?),
        };
        let settled = self.seen == version || self.read.is_none();
        self.seen = version;
        if !settled || self.read == version {
            return Ok(false);
        }
        let src = std::fs::read_to_string(&self.path)?;
        self.read = version;
        load(&self.path.to_string_lossy(), &src, world, schedule).map_err(FileError::Script)?;
        Ok(true)
    }

    fn version(&self) -> io::Result<Version> {
        let file = std::fs::metadata(&self.path)?;
        Ok((file.modified()?, file.len()))
    }
}

/// Why `ScriptFile::poll` failed. A version of the file with errors in the script
/// is reported once.
#[derive(Debug)]
pub enum FileError {
    Io(io::Error),
    Script(Vec<LoadError>),
}

impl From<io::Error> for FileError {
    fn from(e: io::Error) -> Self {
        FileError::Io(e)
    }
}

/// Writes one line per error.
impl fmt::Display for FileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let errors = match self {
            FileError::Io(e) => return write!(f, "cannot read the script: {e}"),
            FileError::Script(errors) => errors,
        };
        for (i, e) in errors.iter().enumerate() {
            let separator = if i == 0 { "" } else { "\n" };
            write!(f, "{separator}{e}")?;
        }
        Ok(())
    }
}

impl std::error::Error for FileError {}
