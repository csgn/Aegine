# Connecting AI assistants with MCP

`aegine-mcp` lets an AI assistant look into a game world, change it, run frames and try out scripts. It speaks the [Model Context Protocol](https://modelcontextprotocol.io) (MCP), so it works with Claude Code and other MCP clients.

The program creates its own world, which is empty except for what your scripts declare. It cannot attach to a game that is already running, but you can [build it into your own program](#in-your-own-program).

## Set up

Build the program from the root of this repository:

```sh
cargo build --release -p engine-mcp
```

Then register it in Claude Code, with the scripts to load:

```sh
claude mcp add aegine -- /path/to/Aegine/target/release/aegine-mcp /path/to/game.script
```

Use absolute paths, because the client chooses the folder in which the program starts. Scripts load in the given order, and later ones can use what earlier ones declare. For other clients, enter the same command and arguments in their settings for a local (stdio) server.

To only let the client look at the world, put `--read-only` before the scripts.

## What the assistant can do

| Tool | Purpose |
|---|---|
| `describe` | List components, events, scripts and systems |
| `query` | Find entities by their components, in pages |
| `get` | Read certain entities |
| `errors` | List runtime errors and script files that did not load |
| `script_guide` | Read how the [script language](../crates/engine-script/LANGUAGE.md) works |
| `read_script` | Read the source of a loaded script |
| `check_script` | Find errors in a script without loading it |
| `spawn`, `despawn` | Create or remove an entity |
| `set`, `remove` | Change values, add or remove components |
| `emit` | Send an event, which rules receive in the next frame |
| `step` | Run up to 10,000 frames, or until something happens |
| `load_script` | Load a script or replace a loaded one |

With `--read-only`, only the first seven exist.

You can ask, for example: "Spawn an enemy with 50 health, hit it twice and tell me how much health it has left." The assistant then makes calls like these:

```text
describe     {}
spawn        {"components": {"Enemy": {}, "Health": {"value": 50}}}
             → {"entity": {"gen": 0, "id": 0}}
emit         {"event": "hit", "fields": {"amount": 20}, "to": {"id": 0, "gen": 0}}
emit         {"event": "hit", "fields": {"amount": 20}, "to": {"id": 0, "gen": 0}}
step         {"frames": 1}
query        {"with": ["Enemy"]}
```

To find out when it dies, the assistant lets `step` stop at a condition. Here it stops after the frame in which the entity gets the component `Dead`, and `frames` in the answer tells how many that took:

```text
step         {"frames": 600, "until": {"entity": {"id": 0, "gen": 0}, "with": ["Dead"]}}
```

A condition can also compare values, or wait until no entity matches:

```text
{"where": [{"component": "Health", "field": "value", "op": "<=", "value": 0}]}
{"with": ["Enemy"], "without": ["Dead"], "none": true}
```

## Good to know

- **Time stands still between calls.** Only `step` runs frames. The same calls therefore give the same result every time.
- **Saved script files take effect with the next call.** If a file has errors, the previous version keeps running and `errors` tells why. A file that you empty takes effect after a second, because many editors empty a file before they write it. `load_script` changes only the running version, not the file.
- **A failed call changes nothing in the world.** The next entity can get another id, though.
- **Answers are limited to 256 KiB.** `query` returns 50 entities unless told otherwise, and at most 1,000. `describe` leaves out the fields if there are too many components. An entity that is too large by itself cannot be shown.
- **`step` stops after about 5 seconds of real time** and reports how many frames ran. It cannot interrupt a frame, so a very slow one takes longer.

## Security

- The program opens no network connection and writes no files. It reads only the scripts you name, and only the client that starts it can talk to it.
- Texts in the world, such as names of entities, reach the assistant. Do not load scripts or data that you do not trust: a text could try to give the assistant instructions, and [some limits on scripts have gaps](../TODO.md#known-problems).

## In your own program

The `engine-mcp` crate does the same for a world of your own, including components written in Rust:

```rust
use engine_core::{Schedule, World};
use engine_mcp::{serve, Access, Server};

fn main() -> std::io::Result<()> {
    let (mut world, mut schedule) = (World::new(), Schedule::default());
    // Register components, load scripts and spawn entities here.
    let mut server = Server::new(Access::Control);
    let (input, output) = (std::io::stdin().lock(), std::io::stdout().lock());
    serve(&mut server, &mut world, &mut schedule, input, output, |_, _, _| {})
}
```

Print nothing else to stdout, because the client reads it. A `Reflect` implementation of your own must return an error for a value it does not accept, and never panic, because the values come from the client.

`serve` waits for messages, so time passes only with `step`. For a game that runs on its own, receive the messages in another thread and pass each one to `Server::handle` between two frames. It returns the line to answer with.

Supported protocol versions are 2026-07-28, 2025-11-25 and 2025-06-18.
