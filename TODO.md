# To do

Planned work and known problems. The most useful items come first in each section. Remove an item when it is done and add it to the [changelog](CHANGELOG.md).

Measurements come from [docs/benchmarks.md](docs/benchmarks.md) and from Callgrind profiles of the same scenarios. The [README](README.md#benchmarks) explains how to repeat them.

## Performance

- [ ] **Look up names once, not on every access.** Rules find components, fields and locals by comparing text each time. Comparing names and finding component ids takes 33% of all instructions in `game` and 21% in `script/rule`. Resolve them to indices when a script is installed.
- [ ] **Stop allocating for every local.** Each `let`, `with` and `each` copies the name of its local, which causes 80,000 allocations per frame in `script/each`. Indices for locals, as above, would remove this too.
- [ ] **Add a spatial index.** Finding the nearest enemy takes over 90% of the `game` frame, because every turret looks at every enemy. This needs a language design first, for example a way to limit `each` to a distance.
- [ ] **Make `World::dump` cheaper.** It uses 50 MiB and about 50 ms for 10,000 entities, and over half of the instructions are spent allocating and freeing memory. Do this before the MCP bridge, which will rely on it. Writing JSON directly to a stream would avoid building it in memory.

## Features

- [ ] **MCP bridge,** so that external tools can inspect and control a running world. Next planned phase.
- [ ] **Reload scripts while the game runs,** and save and restore the progress of fibers.
- [ ] **Refer to an entity that was just spawned.** For now, only the new entity can refer to its spawner.

## Known problems

- [ ] **Some steps cost far more than others, so `MAX_FRAME_STEPS` does not always prevent a long frame.** Known cases: rules with thousands of locals, and `add` or `remove` on entities with hundreds of components (14 s for one frame in an extreme test).
- [ ] **The first search of each `each` is not counted as work.** Thousands of different `each` statements in one rule can use gigabytes of memory.
- [ ] **Stored strings are not limited over several frames.** The limits apply per frame, so many entities with long strings still add up. Sharing strings instead of copying them would solve this.
- [ ] **Compiling extreme scripts is slow or uses much memory.** Examples: 40,000 locals in one rule, or thousands of rules in a behavior with thousands of required components.
- [ ] **Under constant overload, entities with high ids never get a turn,** because each frame starts with the lowest id.
- [ ] **`World::registry` can be replaced from outside,** which breaks existing component ids. Make it read-only.

The first four matter most if the engine runs scripts from untrusted authors.

## Project

- [ ] **Choose a license.** Without one, others may not use the code.
- [ ] **Run tests, Clippy and the WebAssembly build automatically** for every push.
