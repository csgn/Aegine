# To do

Planned work and known problems. The most useful items come first in each section. Remove an item when it is done and add it to the [changelog](CHANGELOG.md).

Measurements come from [docs/benchmarks.md](docs/benchmarks.md) and from Callgrind profiles of the same scenarios. The [README](README.md#benchmarks) explains how to repeat them.

## Features

- [ ] **Let a game run in real time while an MCP client is connected,** with ways to pause and continue it. For now, time only passes with the tool `step`.
- [ ] **Save and restore the progress of fibers,** so that a saved game continues where it was.
- [ ] **Search by distance from any point,** such as the place of an event. For now, spawn an entity there.
- [ ] **Remove a loaded script.** For now, load an empty one under the same name.
- [ ] **Functions in scripts.** Rules that need the direction to another entity repeat the same three lines, as in the [sample game](examples/arena/arena.script).
- [ ] **Random numbers in scripts.** For now, a script has to calculate them itself, as the sample game does.
- [ ] **Refer to an entity that was just spawned.** For now, only the new entity can refer to its spawner.

## Known problems

- [ ] **Some steps cost far more than others, so `MAX_FRAME_STEPS` does not always prevent a long frame.** Known case: `add` or `remove` on entities with hundreds of components (14 s for one frame in an extreme test).
- [ ] **The limit of work per frame is per rule, not for the whole frame.** Many heavy rules together can still take seconds (200 rules with an `each` over 100,000 entities: 2.6 s).
- [ ] **The first search of each `each` is not counted as work.** Thousands of different `each` statements in one rule can use gigabytes of memory.
- [ ] **Stored strings are not limited over several frames.** The limits apply per frame, so many entities with long strings still add up. Sharing strings instead of copying them would solve this.
- [ ] **Compiling extreme scripts is slow or uses much memory.** Examples: 40,000 locals in one rule, or thousands of rules in a behavior with thousands of required components.
- [ ] **Under constant overload, entities with high ids never get a turn,** because each frame starts with the lowest id.
- [ ] **`World::registry` can be replaced from outside,** which breaks existing component ids. Make it read-only.

The first five matter most if the engine runs scripts from untrusted authors.

## Project

- [ ] **Choose a license.** Without one, others may not use the code.
