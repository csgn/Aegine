//! Lets MCP clients, such as AI assistants, inspect and control a world.

mod protocol;
mod tools;
mod values;

use engine_core::{Schedule, World};

use tools::Tools;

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
