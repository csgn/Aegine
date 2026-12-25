# Aegine Engine Architecture

Aegine is a headless game engine core written in Rust. It stores game state, runs game rules in fixed steps, and lets you write those rules in a small scripting language. It has no renderer, audio, input or window code: a host program supplies those and calls the engine once per frame.

This document explains how the parts fit together. For the exact language rules, see the [language definition](superpowers/plans/2026-12-25-engine-script-phase-2.md) and its additions for [fibers and behaviors](superpowers/plans/2026-12-25-engine-fibers-behaviors-phase-3.md), [entity references](superpowers/plans/2026-12-25-engine-entity-references.md), the [lifecycle](superpowers/plans/2026-12-25-engine-lifecycle.md) and [searching by distance](superpowers/plans/2026-12-25-engine-spatial-search.md) (all in Turkish).

## Overview

```mermaid
flowchart TD
    Host["Host program"]
    Script["engine-script<br/>compiles and runs scripts"]
    Core["engine-core<br/>entities, components, events, schedule"]
    Derive["engine-derive<br/>derive(Reflect) macro"]
    Host -->|"compile, install"| Script
    Host -->|"spawn, emit, step"| Core
    Script -->|"registers components,<br/>adds systems"| Core
    Core -->|"re-exports"| Derive
    Client["MCP client,<br/>such as an AI assistant"] -->|"JSON messages"| Mcp["engine-mcp<br/>tools for one world"]
    Mcp --> Script
    Mcp --> Core
```

| Crate | Responsibility |
|---|---|
| `engine-core` | The world and everything in it. It does not know that scripts exist. |
| `engine-script` | Turns script text into systems that run on the core. |
| `engine-mcp` | Lets AI assistants and other MCP clients inspect and control a world. See [Connecting AI assistants](mcp.md). |
| `engine-derive` | Generates the `Reflect` code for Rust components. Use it through `engine-core`. |

Three principles shape the design:

- **Deterministic.** The same input gives the same result. The engine is single-threaded, never reads a clock, and processes entities in id order.
- **One data model.** Components written in Rust and components declared in a script share one schema, so rules, tools and inspection treat them alike.
- **Scripts cannot take the host down.** A bad script is rejected at compile time or reported at run time. Limits stop runaway scripts.

## Core concepts

| Concept | What it is |
|---|---|
| **Entity** | An id with no data of its own. It has an `index` and a `generation`. |
| **Component** | A named set of fields attached to an entity, such as `Position { x }`. Fields are `Float`, `Int`, `Bool`, `Str` or `Entity`. |
| **World** | Holds all entities, components, resources and events. |
| **Resource** | A single global value, looked up by its Rust type. |
| **Event** | A message with a name, arguments and an optional source entity. |
| **System** | A function that runs once per frame. |
| **Schedule** | The ordered list of systems. |
| **Commands** | A queue of changes, such as spawning or removing, that are applied after a system ends. |

When an entity is despawned, its index can be reused, but with a new generation. An old id therefore never refers to the new entity; using it returns `DeadEntity`.

## How data is stored

Entities with exactly the same set of components share an **archetype**. An archetype is a table with one column per component and one row per entity.

```mermaid
flowchart LR
    subgraph A1["Archetype: Position, Velocity"]
        T1["row 0: entity 0<br/>row 1: entity 3"]
    end
    subgraph A2["Archetype: Position, Velocity, Dead"]
        T2["row 0: entity 1"]
    end
    T1 -->|"add Dead to entity 3"| T2
    T2 -->|"remove Dead from entity 1"| T1
```

- **Queries are cheap.** Finding every entity with `Position` but without `Dead` means checking archetypes, not individual entities.
- **Adding or removing a component moves the entity** to another archetype. Its existing values move with it.
- **Unused archetypes are freed**, so entities that change often do not leave empty tables behind.

A column comes in two forms behind one `Column` trait: typed for Rust components, and dynamic for components declared at run time.

## What happens in a frame

The host calls `schedule.step(&mut world, dt)`. `dt` is the frame's length in seconds.

```mermaid
sequenceDiagram
    participant Host
    participant Schedule
    participant World
    participant System
    Host->>Schedule: step(world, dt)
    Schedule->>World: swap_events()
    Note over World: Last frame's events become readable
    loop each system, in the order added
        Schedule->>System: run(world, commands, dt)
        System->>World: read and write fields
        System-->>World: emit events, readable next frame
        Schedule->>World: apply queued commands
    end
    Schedule-->>Host: done
```

The timing of a change depends on its kind:

| Change | When it becomes visible |
|---|---|
| Writing a field | Immediately |
| Adding or removing a component, spawning, despawning through `Commands` | After the current system ends |
| Emitting an event | In the next frame, for that one frame only |

## Scripts

This chapter explains how scripts work. For how to write them, see the [language guide](../crates/engine-script/LANGUAGE.md).

A script declares components, events and rules. Types are inferred from default values, so `0` is an `Int` and `0.0` is a `Float`.

```
component Position { x = 0.0 }
component Health { value = 100 }
component Dead {}
event hit { amount = 1 }

rule drift for Position without Dead {
    Position.x += 2.0 * dt
}

on hit for Health without Dead {
    Health.value -= event.amount
    if Health.value <= 0 { add Dead }
}

behavior Regen { delay = 0.5, amount = 5 } for Health {
    fiber heal without Dead {
        while Health.value < 100 {
            wait Regen.delay
            Health.value += Regen.amount
        }
    }
}
```

| Construct | When its body runs |
|---|---|
| `rule` | Every frame, for each entity that matches its filter |
| `on end` | Once when an entity no longer matches |
| `on` | For each event with that name. An event with a source reaches only that entity; one without a source reaches every match |
| `fiber` | Starts once when an entity begins to match, and can pause with `wait` |
| `behavior` | Groups a component with its rules. `add Regen` attaches the behavior, `remove Regen` detaches it |

### Lifecycle of an entity

Entities have no class with `start`, `update` and `destroy` methods. Rules react to what an entity has, and each of them is optional:

| Moment | Written as | Example |
|---|---|---|
| Starts to match | `fiber`, which then runs over time | Slow down, `wait 3.0`, recover |
| Every frame | `rule` | Movement |
| Something happens | `on hit` | Take damage |
| Stops matching | `on end` | Drop loot, undo an effect |

```
component Position { x = 0.0 }
component Speed { value = 4.0 }
component Enemy {}
component Loot {}

behavior Slow { factor = 0.5 } for Speed {
    fiber run {
        Speed.value *= Slow.factor
        wait 3.0
        remove Slow
    }
    on end { Speed.value /= Slow.factor }
}

on end for Enemy, Position {
    spawn { Loot, Position { x = Position.x } }
}
```

An entity stops matching when it despawns, loses a component in the `for` list, or gains one in the `without` list. Whether a script or Rust code did it makes no difference. `on end` runs when the rule's turn comes: in the same frame if the change came from an earlier system, otherwise in the next one. It cannot prevent the change.

What the body sees:

- **Components that are gone keep their last values.** Writing to them has no effect after the body ends.
- **Components that the entity still has are live,** so `Slow` can restore the speed. If the entity died as well, they have the values from the moment it stopped matching.
- **`has X` tells what is left.** After a despawn it is always false. `self` then refers to a dead entity.

Things to know:

- A rule compares its turns. An entity that comes and goes between two of them, such as a bullet that lives for less than a frame, neither starts a fiber nor ends.
- If a component was removed and is already back when the body runs, the body still sees the old values, and its writes do not reach the new component.
- If a component is removed and added again in one frame, a fiber and an `on end` rule can disagree about it, because their turns come at different times.
- When you clear a scene from Rust, call `World::forget_ended` afterwards. Otherwise every enemy drops its loot.

**Prefer an event or a `wait` to checking every frame.** A fiber that waits for a time costs nothing until it wakes up. `wait until` checks its condition every frame. Use events for things that happen at one moment, and fields for things that stay true: an event is lost if nothing listens in the frame it arrives.

### Working with other entities

A rule runs for one entity. To reach another one, it needs a reference: a value of type `Entity`. `self` is the entity the rule runs for, and `none` refers to nothing.

```
component Position { x = 0.0 }
component Enemy {}
component Health { value = 3 }
component Turret { target = none, range = 5.0 }
event hit { amount = 1, by = none }

rule aim for Turret, Position {
    Turret.target = none
    each e for Enemy, Position {
        if e.Position.x - Position.x < Turret.range { Turret.target = e }
    }
}

rule fire for Turret {
    with Turret.target as t for Health {
        if t.Health.value > 0 { emit hit { by = self } to t }
    }
}
```

| Construct | What it does |
|---|---|
| `each e for A { }` | Runs the block for every entity that matches, in id order |
| `each e for A by A.x within r { }` | The same, but only for entities at most `r` away |
| `nearest e for A by A.x { } else { }` | Runs the block for the nearest other entity, and the `else` block if there is none. `within r` limits the distance |
| `with x as t for A { } else { }` | Runs the block if `x` is alive and matches, and otherwise the `else` block |
| `emit hit to x` | Sends the event only to `x`. Nothing is sent if `x` is `none` |

Inside the block, `t.Health.value` reads or writes a field of the other entity. Only components in the block's `for` list can be used, so the entity is certain to have them.

- **A reference can outlive its entity.** It never moves on to a new entity in the same slot. `with` then takes the `else` path, so a dead target is not an error.
- **`wait` is not allowed inside `with`, `each` or `nearest`,** because the other entity could die during the wait.
- **Another entity's components cannot be added or removed.** Send it an event and let its own rule react.

### Searching by distance

```
component Position { x = 0.0, y = 0.0 }
component Enemy {}
component Health { value = 3 }
component Turret { target = none, range = 20.0 }
component Bomb { radius = 5.0 }
event hit { amount = 1 }

rule aim for Turret, Position {
    nearest e for Enemy, Position by Position.x, Position.y within Turret.range {
        Turret.target = e
    } else {
        Turret.target = none
    }
}

rule explode for Bomb, Position {
    each e for Health, Position by Position.x, Position.y within Bomb.radius {
        emit hit { amount = 2 } to e
    }
    despawn
}
```

`by` lists one to three `Float` fields that serve as coordinates. The distance is a straight line from the entity the rule runs for, so both entities need these fields, and an entity exactly at the limit is included.

- **This is much faster than comparing distances in an `each`.** The first search of a rule in a frame sorts the matching entities into a tree by position. Later ones in that rule and frame, with the same `for`, `without` and `by`, look at only a few of them.
- **Targets are found where they were before the rule ran in that frame,** even if it moves them. So the result does not depend on the order of the entities. The search itself starts where its own entity is now. Inside the block, `e.Position.x` is the current value.
- **`each ... within` visits entities in id order,** not by distance, and includes the entity itself if it matches. `nearest` leaves it out. If two are equally near, the one with the lower id is found.
- **A negative radius finds nothing,** and neither does a position that is infinite or not a number.
- To search around another point, spawn an entity there and give it a rule.

### From text to systems

```mermaid
flowchart TD
    Text["Script text"] --> Lexer
    Lexer -->|tokens| Parser
    Parser -->|syntax tree| Checker
    Checker -->|valid| Register["Register components"]
    Register --> Program
    Program -->|install| Systems["One system per rule"]
    Lexer -->|error| Diag["Diagnostics<br/>line:column: message"]
    Parser -->|error| Diag
    Checker -->|errors| Diag
```

`compile` checks names and types before it changes anything, so a script with errors leaves the world untouched. The parser stops at the first syntax error; the checker reports every error it finds.

`compile` also turns each rule body into a flat list of steps, in which every name is already resolved to an index. `install` adds the rules to the schedule. Because a body is a list with a current position, a fiber can stop at a `wait` and continue there in a later frame.

### Life of a fiber

Each matching entity has its own copy of the fiber.

```mermaid
stateDiagram-v2
    [*] --> Running: entity starts to match
    Running --> Waiting: wait
    Waiting --> Running: time is up or condition is true
    Running --> Ended: body ends or fails
    Waiting --> [*]: entity stops matching
    Ended --> [*]: entity stops matching
```

There is no start or stop command. An entity that leaves the filter and enters it again starts the fiber from the beginning.

### Reloading scripts

A script loaded with `load`, or through `ScriptFile`, can be replaced between two frames while the game runs. `ScriptFile` checks a file for changes; `load` takes the source from anywhere, such as an editor or the network. A script from `compile` stays as it is.

```mermaid
flowchart LR
    Edit["Script is saved"] --> Check{"Do all loaded scripts<br/>still fit together?"}
    Check -->|no| Old["Report errors,<br/>keep the old version"]
    Check -->|yes| Swap["Update components,<br/>replace the rules"]
    Swap --> Next["New version runs<br/>from the next frame"]
```

| What | After an edit |
|---|---|
| Entities and their components | Stay |
| A field with the same name and type | Keeps its value. If it still had the default, it gets the new default |
| A new field, or one with another type | Gets the default |
| A removed field | Is lost |
| A component that is no longer declared | Stays on its entities, unused, until a script declares it again |
| A fiber that was not edited | Goes on where it was, unless a field of a component it uses changed its type, or a function it calls now returns another type. An edited function applies from its next call |
| An edited fiber, or one that failed | Starts again |
| An `on end` rule with the same components in the same order | Still runs for entities that just stopped matching, with its new body |
| Events that wait for the next frame | Are delivered, with fields matched by name |
| Runtime errors of all loaded scripts | Are cleared |

A fiber that starts again also repeats what it did before its first `wait`. For example, editing `Slow` above while it waits slows the entity a second time, and `on end` restores it only once. Failed fibers start again when any script is replaced.

Entities that already exist do not gain or lose components, so a new behavior affects only entities that have its component. A renamed component or field counts as a new one, so its values are lost.

Scripts run in the order in which they were first given to `load`, and each can use what earlier ones declare. A script waits if it has errors or would cause some in another, and is tried again whenever another one loads. So an edit that spans several files can fail until the last file is saved, and then takes effect as a whole.

## Errors and limits

| Kind | Where it shows up |
|---|---|
| Mistakes in a script | `compile` returns a list of `Diagnostic`, and `load` a list of `LoadError`, which adds the name of the script |
| Errors while a rule runs, such as division by zero | `runtime_errors(&world)`. Repeats are counted, not listed again |
| Wrong use of the Rust API | An `EcsError` result. `Commands::apply` panics instead, except when the target entity is dead or lacks the component |

A runtime error stops the rule for that one entity in that frame. A fiber that fails ends. It starts again when the entity leaves and re-enters its filter, or when a script is replaced. An `on end` body that fails is not repeated.

These limits apply to scripts only. Going over one is reported as a runtime error:

| Limit | Value | Applies to |
|---|---|---|
| `MAX_STEPS` | 10,000 | One run of a body, up to its next `wait`. Each entity that an `each` visits starts the count again |
| `MAX_FRAME_STEPS` | 2,000,000 | One rule in one frame. After that the remaining entities wait for the next frame, but a body that has started may finish |
| `MAX_FRAME_COMMANDS` | 1,000,000 | Changes and events queued by one rule in one frame. Fields count, and long strings count as more |
| `MAX_PENDING_EVENTS` | 10,000 | Events waiting for the next frame |
| `MAX_ENTITIES` | 100,000 | Living entities, when a script spawns |
| `MAX_PENDING_ENDS` | 100,000 | Entities that an `on end` rule keeps for the next frame. It does not run for the others |

An `on end` rule that reaches `MAX_FRAME_STEPS`, `MAX_FRAME_COMMANDS` or `MAX_PENDING_EVENTS` handles the remaining entities in the next frame. Only the body that hit the limit on commands or events is lost. At `MAX_ENTITIES`, every body that tries to spawn fails and is lost.

Searches by distance do not count towards `MAX_STEPS`, but they do towards `MAX_FRAME_STEPS`: four steps for each matching entity when the tree is built, and one for each place looked at and each entity that `each` finds.

The limits are per rule, so many heavy rules together can still make a frame slow.

## Using the engine

```rust
use engine_core::{Event, Reflect, Schedule, Value, World};
use engine_script::{compile, runtime_errors};

#[derive(Reflect, Default)]
struct Health {
    value: i64,
}

fn main() {
    let mut world = World::new();
    let mut schedule = Schedule::default();

    // Rust components must be registered before a script uses them.
    let health = world.registry.register::<Health>().unwrap();
    let script = "
        event hit { amount = 1 }
        on hit for Health { Health.value -= event.amount }
    ";
    match compile(script, &mut world) {
        Ok(program) => program.install(&mut schedule),
        Err(errors) => {
            for e in errors {
                eprintln!("{e}");
            }
            return;
        }
    }

    let player = world.spawn();
    world.add(player, health).unwrap();
    world.get_mut::<Health>(player).unwrap().value = 100;

    world.emit(Event {
        name: "hit".into(),
        args: vec![Value::Int(30)],
        source: Some(player),
    });
    schedule.step(&mut world, 1.0 / 60.0);

    assert_eq!(world.get::<Health>(player).unwrap().value, 70);
    assert!(runtime_errors(&world).is_empty());
    println!("{}", world.dump()); // Every entity and component as JSON
}
```

Run a schedule only with the world its scripts were compiled for.

`dump` builds the whole JSON value in memory. For large worlds, use `world.write_json(&mut out)`, which writes the same text directly to a file, a socket or a `Vec<u8>`. `world.write_entities(&entities, &mut out)` writes only the entities you choose.

## Where to find things

| File | Contents |
|---|---|
| `engine-core/src/world.rs` | `World`: entities, queries, component access |
| `engine-core/src/storage.rs` | Archetypes and columns |
| `engine-core/src/component.rs` | Component registry |
| `engine-core/src/value.rs` | `Value`, `Schema`, `Reflect`, `EcsError` |
| `engine-core/src/watch.rs` | Which entities enter and leave a filter |
| `engine-core/src/schedule.rs`, `command.rs`, `event.rs` | Frame loop, queued changes, events |
| `engine-core/src/inspect.rs` | `World::dump`, `write_json` and `write_entities` |
| `engine-script/src/lexer.rs`, `parser.rs`, `check.rs` | Script front end |
| `engine-script/src/code.rs`, `run.rs`, `fiber.rs` | Script execution |
| `engine-script/src/near.rs` | Search by distance |
| `engine-script/src/live.rs`, `file.rs` | Reloading scripts |
| `engine-mcp/src/protocol.rs`, `tools.rs` | MCP messages, and what clients can do |
| `engine-mcp/src/main.rs` | The `aegine-mcp` program |
| `examples/arena/arena.script` | The rules of the sample game |
| `examples/arena/src/web.rs`, `page.html` | The engine in a web page |

Paths without `examples/` are under `crates/`. Tests in each crate's `tests/` folder double as usage examples; `engine-script/tests/game.rs` runs complete scenarios.

To check a change:

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build -p engine-script --target wasm32-unknown-unknown
```

## Not supported yet

- A search by distance starts at the entity the rule runs for, not at any other point.
- There is no index for conditions other than distance. A rule that uses `each` to compare every entity with every other one does work that grows with the square of their number; a typical rule exceeds `MAX_FRAME_STEPS` somewhere between 300 × 300 and 400 × 400 entities, and the entities with the highest ids are then skipped.
- A script cannot refer to an entity it has just spawned. The new entity can refer back with `spawn { Bullet { owner = self } }`.
- Fiber progress cannot be saved.
- The MCP program runs its own world and only moves time on request. It cannot attach to a running game.
