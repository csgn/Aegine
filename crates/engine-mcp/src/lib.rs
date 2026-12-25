//! Lets MCP clients, such as AI assistants, inspect and control a world.

mod protocol;
mod tools;
mod until;
mod values;

use std::io::{self, BufRead, ErrorKind, Write};

use engine_core::{Schedule, World};
use serde_json::Value as Json;

use protocol::Error;
use tools::Tools;

/// How long a message can be, in bytes.
const MAX_MESSAGE: usize = 4 << 20;

/// What clients may do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Access {
    /// Only look at the world.
    Read,
    /// Also change it, run frames and load scripts.
    Control,
}

/// Answers MCP messages about one world. Does no input or output itself.
pub struct Server {
    /// Whether a client that needs a handshake has sent it.
    initialized: bool,
    tools: Tools,
}

impl Server {
    pub fn new(access: Access) -> Server {
        Server {
            initialized: false,
            tools: Tools::new(access),
        }
    }

    /// Problems with script files, which the tool `errors` lists.
    pub fn set_file_errors(&mut self, errors: Vec<String>) {
        self.tools.file_errors = errors;
    }

    /// Whether `load_script` loaded a script since the last call of this function.
    /// Other scripts may then no longer have errors.
    pub fn take_loaded(&mut self) -> bool {
        std::mem::take(&mut self.tools.loaded)
    }

    /// Handles one message, without its line break. Returns the answer, also
    /// without one, or `None` if the message needs no answer. Call it between two
    /// frames, always with the same world and schedule.
    pub fn handle(
        &mut self,
        message: &str,
        world: &mut World,
        schedule: &mut Schedule,
    ) -> Option<String> {
        let request = match protocol::parse(message) {
            Ok(request) => request?,
            Err((id, error)) => return Some(protocol::refuse(&id, error)),
        };
        let result = self.answer(&request, world, schedule);
        Some(match result {
            Ok(result) => protocol::accept(&request.id, result),
            Err(error) => protocol::refuse(&request.id, error),
        })
    }
}

/// Answers every line of `input` until it ends. Calls `before` ahead of each one,
/// for example to load changed scripts.
pub fn serve(
    server: &mut Server,
    world: &mut World,
    schedule: &mut Schedule,
    mut input: impl BufRead,
    mut output: impl Write,
    mut before: impl FnMut(&mut Server, &mut World, &mut Schedule),
) -> io::Result<()> {
    let mut line = Vec::new();
    while let Some(complete) = read_line(&mut input, &mut line)? {
        let refuse = |error| Some(protocol::refuse(&Json::Null, error));
        let answer = match std::str::from_utf8(&line) {
            _ if !complete => {
                let error = format!("the message is longer than {MAX_MESSAGE} bytes");
                refuse(Error::not_a_request(error))
            }
            Err(_) => refuse(Error::unreadable("the message is not UTF-8")),
            Ok(message) if message.trim().is_empty() => continue,
            Ok(message) => {
                before(server, world, schedule);
                server.handle(message, world, schedule)
            }
        };
        if let Some(answer) = answer {
            output.write_all(answer.as_bytes())?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}

/// Reads a line into `line`, without its line break. Returns whether all of it
/// fits into `MAX_MESSAGE` bytes, or `None` at the end of the input. The rest of
/// a longer line is skipped.
fn read_line(input: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<Option<bool>> {
    line.clear();
    let (mut started, mut complete) = (false, true);
    loop {
        let bytes = match input.fill_buf() {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        if bytes.is_empty() {
            return Ok(started.then_some(complete));
        }
        started = true;
        let end = bytes.iter().position(|&b| b == b'\n');
        let part = &bytes[..end.unwrap_or(bytes.len())];
        complete &= line.len() + part.len() <= MAX_MESSAGE;
        if complete {
            line.extend(part);
        }
        let used = part.len() + usize::from(end.is_some());
        input.consume(used);
        if end.is_some() {
            return Ok(Some(complete));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_lines_are_not_kept() {
        let mut text = vec![b'x'; 3 * MAX_MESSAGE];
        text.extend(b"\nnext");
        let (mut input, mut line) = (io::BufReader::new(&text[..]), Vec::new());
        assert_eq!(read_line(&mut input, &mut line).unwrap(), Some(false));
        assert!(line.len() <= MAX_MESSAGE);
        assert_eq!(read_line(&mut input, &mut line).unwrap(), Some(true));
        assert_eq!(line, b"next");
        assert_eq!(read_line(&mut input, &mut line).unwrap(), None);
    }
}
