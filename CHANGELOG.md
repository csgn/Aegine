# Changelog

Notable changes to Aegine, newest first. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/). Add new entries under "Unreleased", and move them to a version when it is released.

## Unreleased

### Added

**Engine core**

- Entities with generations, so an old id never refers to a new entity.
- Components stored by archetype, defined in Rust with `#[derive(Reflect)]` or at run time.
- Resources, events that last one frame, queued commands and a fixed-step schedule.
- `World::dump`, which returns every entity as JSON.
- `World::write_json` and `World::write_entities`, which write the same JSON as text without building it in memory.
- Entity references as field values (`Value::Entity`, `Option<Entity>` in Rust).
- `Commands::apply_with`, which reports failed commands instead of panicking.
- `World::get_field_at` and `World::set_field_at`, which access a field by index instead of by name.
- `World::redefine`, which changes the fields of a component at run time, and `Schedule::set_group`, which replaces a group of systems.
- `World::watch`, which records the entities that enter and leave a filter, and `World::forget_ended`.
- `Schedule::step_with`, which reports when each system is done, for example to time it.

**Scripting language**

- Components, events, `rule` and `on`, with types inferred from default values.
- Error messages with line and column. The checker reports all errors at once.
- `fiber`, `wait`, `wait until` and `while` for actions that take several frames.
- `spawn`, and `add` with field values.
- `behavior`, which groups a component with its rules.
- `each ... by ... within` and `nearest`, which find entities by distance without looking at all of them. The sample game takes 0.5 ms per frame instead of 14 ms.
- `none`, `self`, `with`, `each` and `emit ... to` for working with other entities.
- `on end`, which runs when an entity stops matching, with its last values.
- Scripts can be edited while the game runs: `ScriptFile` watches a file, and `load` takes source text from anywhere.
- `ScriptFile::load_again`, which loads a file that did not change.
- `check_script`, which finds the errors in a script without loading it, and `script_text`, which returns its source.
- A [guide to the language](crates/engine-script/LANGUAGE.md), also available as `LANGUAGE`. Tests compile its examples.
- `sqrt(x)`, the square root. `sqrt` is now a reserved word.
- `random(low, high)`, a random number, and `set_random_seed`. The same seed gives the same numbers. `random` is now a reserved word.
- `function`, which gives a calculation a name. `function` and `return` are now reserved words.
- `event_schemas`, `script_names`, `script_name` and `waiting_scripts`, which tell what is loaded into a world.
- Limits on steps, queued changes, events and entities, reported through `runtime_errors`.

**Tools and documentation**

- A sample game for the web browser in `examples/arena`, with rules that can be edited while it runs.
- `aegine-mcp`, which lets Claude Code and other MCP clients inspect a world, change it, run frames and load scripts. The crate `engine-mcp` adds the same to your own program. See [Connecting AI assistants](docs/mcp.md).
- `engine-bench`, which reports time, memory use and the slowest systems.
- Tests, formatting, Clippy and the WebAssembly build are checked on GitHub after every push.
- README, architecture overview, changelog and to-do list.

### Changed

- Names in scripts are looked up once, when the script is compiled. Scripts that read many fields or use many locals run up to twice as fast.
- Fibers that wait for a time no longer cost anything until they wake up.
- `none`, `self`, `with`, `as`, `each`, `to`, `end`, `nearest`, `by` and `within` are now reserved words. Scripts that use them as names for components, events, rules or locals no longer compile.
- Names in scripts have at most 200 bytes, and `load` lists at most 100 errors of each script. Otherwise a small script could fill the memory.

### Fixed

- A script could stall the host with many events and entities, or with long expressions.
- A script could exhaust memory with `add` in an endless loop, or with long strings in events and default values.
- A script could cause a panic by adding a Rust component with a value it refuses.
- A frame that took too long could end a fiber for good.
- Archetypes that no entity uses are now freed.
