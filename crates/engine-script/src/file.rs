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
    /// Why the last poll could not read the file.
    failed: Option<io::ErrorKind>,
    /// Whether to load the file even if it did not change.
    again: bool,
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
            failed: None,
            again: false,
        }
    }

    /// Lets `poll` load the file again even if it did not change, and report its
    /// problems again. Useful if other scripts have changed.
    pub fn load_again(&mut self) {
        self.failed = None;
        self.again = true;
    }

    /// Loads the file with `load` if it changed since the last time. Returns
    /// whether it did. Call this between frames, as often as every frame.
    ///
    /// The first call loads the file at once. Later changes load when the file
    /// stays the same for one more call, because an editor may write it in
    /// several steps. A file that became empty must stay so for a second. While
    /// the file is missing, the loaded script keeps running.
    ///
    /// Changes are noticed by the time of the last change and the size. Each
    /// problem is reported once.
    pub fn poll(&mut self, world: &mut World, schedule: &mut Schedule) -> Result<bool, FileError> {
        let src = match self.changed() {
            Ok(src) => {
                self.failed = None;
                src
            }
            Err(e) => {
                let kind = e.kind();
                let missing = kind == io::ErrorKind::NotFound && self.read.is_some() && !self.again;
                if missing || self.failed.replace(kind) == Some(kind) {
                    return Ok(false);
                }
                return Err(FileError::Io(e));
            }
        };
        let Some(src) = src else { return Ok(false) };
        load(&self.path.to_string_lossy(), &src, world, schedule).map_err(FileError::Script)?;
        Ok(true)
    }

    /// Reads the file if there is a new version.
    fn changed(&mut self) -> io::Result<Option<String>> {
        let version = self.version()?;
        let settled = self.read.is_none() || self.seen == Some(version) && !just_emptied(version);
        self.seen = Some(version);
        if !settled || self.read == Some(version) && !self.again {
            return Ok(None);
        }
        let src = std::fs::read(&self.path)?;
        // Before the text is checked, so that it is not read again.
        self.read = Some(version);
        self.again = false;
        self.failed = None;
        let src = String::from_utf8(src);
        let invalid = |_| io::Error::new(io::ErrorKind::InvalidData, "the file is not UTF-8");
        src.map(Some).map_err(invalid)
    }

    fn version(&self) -> io::Result<Version> {
        let file = std::fs::metadata(&self.path)?;
        Ok((file.modified()?, file.len()))
    }
}

/// Many editors empty a file before they write it.
fn just_emptied((modified, size): Version) -> bool {
    // An error means that the time is in the future, so it tells nothing.
    size == 0 && modified.elapsed().is_ok_and(|age| age.as_secs() < 1)
}

/// Why `ScriptFile::poll` failed.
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
