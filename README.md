# Aegine

Aegine is a headless game engine core in Rust, with a small scripting language for game rules. It stores the game state and runs the rules in fixed steps. Your program supplies rendering, audio, input and the clock.

- **Deterministic:** the same input gives the same result, frame by frame.
- **Scripts cannot crash the host:** they are checked before they run, and limits stop runaway ones.
- **Rust and scripts share one data model:** a script can use components defined in Rust, and the other way round.
- **Portable:** compiles for WebAssembly.

The project is at an early stage. The API and the language can still change, and there is no release yet.

## Quick start

You need a recent stable Rust toolchain. Clone the repository, then run the tests:

```sh
cargo test --workspace
```

To use the engine, add `engine-core` and `engine-script` as path dependencies:

```toml
[dependencies]
engine-core = { path = "../Aegine/crates/engine-core" }
engine-script = { path = "../Aegine/crates/engine-script" }
```

This program regenerates an entity's health once per second:

```rust
use engine_core::{Schedule, World};
use engine_script::{compile, runtime_errors};

const SCRIPT: &str = "
    component Health { value = 50 }

    behavior Regen { amount = 5 } for Health {
        fiber heal {
            while Health.value < 100 {
                wait 1.0
                Health.value += Regen.amount
            }
        }
    }
";

fn main() {
    let mut world = World::new();
    let mut schedule = Schedule::default();
    match compile(SCRIPT, &mut world) {
        Ok(program) => program.install(&mut schedule),
        Err(errors) => {
            for e in errors {
                eprintln!("{e}");
            }
            return;
        }
    }

    let player = world.spawn();
    for name in ["Health", "Regen"] {
        let component = world.registry.id(name).unwrap();
        world.add(player, component).unwrap();
    }

    // Three seconds at 60 frames per second.
    for _ in 0..181 {
        schedule.step(&mut world, 1.0 / 60.0);
    }

    assert!(runtime_errors(&world).is_empty());
    println!("{}", world.dump()); // Health.value is now 65
}
```

For large worlds, `world.write_json(&mut out)` writes the same JSON much faster and with little memory.

## Sample game

In [Arena](examples/arena), you survive waves of enemies in a web browser. All its rules are in one script, which you can edit next to the running game. Build it with:

```sh
rustup target add wasm32-unknown-unknown
cargo run -p arena --bin page
```

Then open `target/arena/index.html`. The file has everything in it and works without a server or a network.

## Edit scripts while the game runs

Load a script with `ScriptFile` instead of `compile`, and every saved edit takes effect without a restart:

```rust
let mut script = ScriptFile::new("game.script");
loop {
    if let Err(e) = script.poll(&mut world, &mut schedule) {
        eprintln!("{e}"); // The previous version keeps running.
    }
    schedule.step(&mut world, dt);
}
```

To try it, run `cargo run -p engine-script --example live` and edit [`live.script`](crates/engine-script/examples/live.script) meanwhile. The [architecture overview](docs/architecture.md#reloading-scripts) explains what an edit keeps and what it resets.

## Let an AI assistant play

`aegine-mcp` connects Claude Code and other MCP clients to a world. They can inspect it, change it, run frames and try out scripts:

```sh
cargo build --release -p engine-mcp
claude mcp add aegine -- /path/to/Aegine/target/release/aegine-mcp /path/to/game.script
```

See [Connecting AI assistants](docs/mcp.md).

## Crates

| Crate | Purpose |
|---|---|
| [`engine-core`](crates/engine-core) | Entities, components, events and the frame loop |
| [`engine-script`](crates/engine-script) | The scripting language |
| [`engine-mcp`](crates/engine-mcp) | Access to a world for AI assistants, over MCP |
| [`engine-derive`](crates/engine-derive) | `#[derive(Reflect)]` for components written in Rust |
| [`engine-bench`](crates/engine-bench) | Benchmarks |
| [`arena`](examples/arena) | The sample game |

## Benchmarks

```sh
cargo run --release -p engine-bench
```

This prints a report with the time, memory use and slowest systems of each scenario. To measure only some of them, name them: `cargo run --release -p engine-bench -- script/each game`. The latest saved report is [docs/benchmarks.md](docs/benchmarks.md).

To see which functions take the time, use [Valgrind](https://valgrind.org):

```sh
CARGO_PROFILE_RELEASE_DEBUG=true cargo build --release -p engine-bench
valgrind --tool=callgrind --callgrind-out-file=callgrind.out target/release/engine-bench game
callgrind_annotate callgrind.out
```

To time the systems of your own game, call `Schedule::step_with` instead of `step`.

## Documentation

- [Architecture](docs/architecture.md): how the engine works, with diagrams and script examples
- [Script language](crates/engine-script/LANGUAGE.md): how to write scripts, with examples
- [Connecting AI assistants](docs/mcp.md): setup, tools and limits of the MCP program
- [Changelog](CHANGELOG.md)
- [To do](TODO.md): planned work and known problems
- [Plans](docs/superpowers/plans): detailed language definition and design decisions (in Turkish)
