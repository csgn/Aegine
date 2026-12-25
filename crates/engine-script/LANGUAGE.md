# The Aegine script language

A script declares components, events and rules. This guide covers what you need to write one. Every example here is a complete script.

```aegine
// Fields need a literal as default value, which also sets their type.
component Health { value = 100 }
component Position { x = 0.0, y = 0.0 }
component Poison { damage = 5 }
component Dead {}
event hit { amount = 10, by = none }

// Runs every frame for each entity that has Position but not Dead.
rule fall for Position without Dead {
    Position.y -= 9.8 * dt
}

// Runs when an entity receives the event.
on hit for Health without Dead {
    Health.value -= event.amount
    if Health.value <= 0 { add Dead } else if has Poison { remove Poison }
}

// Runs over time: once for each entity, from the moment it matches.
fiber hurt for Health, Poison without Dead {
    while true {
        wait 1.0
        Health.value -= Poison.damage
    }
}

// Runs once when an entity stops matching, also when it despawns. It can still
// read the last values.
on end for Health, Position {
    spawn { Position { x = Position.x, y = Position.y }, Dead }
}
```

## Types and expressions

- **Types:** `Int` (`5`), `Float` (`5.0`), `Bool` (`true` or `false`), `Str` (`"text"`, with `\n`, `\"` and `\\`) and `Entity` (`none` or `self`).
- **Numbers never convert by themselves.** Use `float(i)` and `int(f)`, which cuts off the decimals. `sqrt(f)` is the square root of a `Float`. `dt` is a `Float`: the seconds that pass in this frame.
- **Random numbers:** `random(1, 6)` gives a whole number from 1 to 6. `random(0.0, 2.0)` gives a `Float` from 0.0 to just below 2.0. Each use gives another number, but the same seed always gives the same game. The program that runs the script sets the seed.
- **Operators,** from loosest to tightest: `or`, `and`, `not`, `== != < <= > >=`, `+ -`, `* / %`, and `-` in front of a value. Use parentheses for another order. Both sides must have the same type. Arithmetic and order need numbers.
- **`has Dead`** tells whether the entity of the rule has a component. It cannot ask about another entity. **`event.amount`** is a field of the event in an `on` rule, and read-only.
- `let d = Position.x * 2.0` names a value until the end of its block. It cannot be changed, and no inner block can use the name again. Use a field for what changes.
- **Events need braces** in their declaration, and components too, even without fields. Rules outside a behavior need `for`. Two rules, or two fibers, cannot have the same name.
- There is no `break`, `;`, `%=`, `1e3`, `.5` or `/* */`. There are no lists, `for` loops or global variables. Text can only be stored and compared with `==` and `!=`.

## Statements

| Statement | Effect |
|---|---|
| `Health.value = 5`, also `+=`, `-=`, `*=`, `/=` | Changes a field at once. The component must be in the `for` list |
| `if a { } else if b { } else { }` | Braces are required |
| `add Poison { damage = 2 }`, `remove Poison` | Changes which components this entity has. If it has `Poison` already, `add` only sets the given fields |
| `spawn { Position { x = 1.0 }, Dead }` | Creates an entity. `self` in its fields is the entity of the rule |
| `despawn` | Removes this entity. The body still runs to its end |
| `emit hit { amount = 2 }` | Sends an event to this entity |
| `emit hit { amount = 2 } to e` | Sends it to the entity `e`, or to nobody if `e` is `none` |
| `broadcast hit` | Sends it to every entity |
| `wait 0.5`, `wait until Health.value < 10` | Pauses for at least one frame. Only in a `fiber` |
| `while a { }` | Repeats. Only in a `fiber` |

Fields that you leave out get their default. `add`, `remove`, `spawn` and `despawn` take effect after the rule ran for all entities, and events arrive in the next frame. An `on` rule runs once for each event. Rules run in the order in which they are written.

## Functions

A function calculates one value from its parameters. Every rule of the script can use it.

```aegine
component Position { x = 0.0, y = 0.0 }
component Player {}
component Enemy { speed = 2.0 }

function length(x: Float, y: Float) {
    return sqrt(x * x + y * y)
}

function clamp(value: Float, low: Float, high: Float) {
    if value < low { return low }
    if value > high { return high }
    return value
}

rule chase for Enemy, Position {
    nearest p for Player, Position by Position.x, Position.y {
        let dx = p.Position.x - Position.x
        let dy = p.Position.y - Position.y
        let far = clamp(length(dx, dy), 0.001, 1000.0)
        Position.x += dx / far * Enemy.speed * dt
        Position.y += dy / far * Enemy.speed * dt
    }
}
```

- Each parameter needs a type: `Int`, `Float`, `Bool`, `Str` or `Entity`. The type of the result follows from the values after `return`, which must all have the same one.
- A function can only contain `let`, `if`, `else` and `return`. Every way through it must end with `return`.
- It only knows its parameters and its own `let` names. It cannot use fields, `event`, `has`, `self` or `dt`, so pass their values to it. It can use `random`.
- It can call functions above it in the script, but not itself or those further down. Rules can call all functions of their script, but not those of other scripts.
- One statement can lead to at most 10,000 steps in functions. For this limit, each part of a function counts, even in an `if` that does not run. While a rule runs, only what runs counts as steps.

## Doing something regularly

Use a fiber with `while true` and `wait`. It ends when its entity no longer matches. Every pass of such a loop must reach a `wait`. The time counts from the frame that reaches the `wait`: at 60 frames per second, `wait 1.0` in frame 1 goes on in frame 61.

```aegine
component Health { value = 50 }
component Dead {}

// One point per second, up to 100.
fiber heal for Health without Dead {
    while true {
        wait 1.0
        if Health.value < 100 { Health.value += 1 }
    }
}
```

## Entities that come and go

Fibers and `on end` rules compare what matches at their turn with their turn before, once per frame:

- When an entity matches again after a turn at which it did not, its fiber starts from the beginning.
- If a component is removed and is back before the next turn, nothing starts or ends. So removing and adding `Slow` in one frame does not make it last longer.
- If an entity appears and is gone before a rule has its first turn, its fibers and `on end` rules never run for it. Run at least one frame after you create an entity to test them.

## Behaviors

A behavior is a component together with its rules. An entity has the behavior while it has the component. The rules need no `for`, because they always require the component and those after `for`. They can add more with a `for` of their own.

```aegine
component Speed { value = 4.0 }

// A change that is undone at the end must be made only once for each entity. With
// "without Frozen", this fiber would start again after each time it was frozen.
behavior Slow { factor = 0.5 } for Speed {
    fiber run {
        Speed.value *= Slow.factor
        wait 3.0
        remove Slow
    }
    on end { Speed.value /= Slow.factor }
}
```

## Other entities

A rule runs for one entity. These blocks give another one a name, here `e` or `t`:

```aegine
component Position { x = 0.0, y = 0.0 }
component Health { value = 3 }
component Enemy {}
component Turret { target = none, range = 20.0 }
component Bomb { radius = 5.0 }
event hit { amount = 1, by = none }

rule aim for Turret, Position {
    // The nearest other entity. "within" is optional.
    nearest e for Enemy, Position by Position.x, Position.y within Turret.range {
        Turret.target = e
    } else {
        Turret.target = none
    }
}

rule fire for Turret {
    // Follows a stored reference, if that entity still exists and matches.
    with Turret.target as t for Health {
        if t.Health.value > 0 { emit hit { by = self } to t }
    } else {
        Turret.target = none
    }
}

rule explode for Bomb, Position {
    // Every match. Without "by ... within ...", at any distance.
    each e for Health, Position by Position.x, Position.y within Bomb.radius {
        if e != self { emit hit { amount = 2, by = self } to e }
    }
    despawn
}
```

- `by` lists one to three `Float` fields, which both entities must have. `nearest` always needs it. In `each`, `by` and `within` go together.
- `each` also visits the entity of the rule itself if it matches. `nearest` does not.
- Searches by distance find entities where they were before the rule ran in this frame.
- `e.Health.value` can be read and written if `Health` is in the block's `for` list. To add or remove a component of another entity, send it an event and let a rule react.
- `wait` is not allowed inside these blocks.

## Several scripts

A script can use the components of scripts loaded before it without declaring them. An event must be declared in every script that uses it, with the same fields in the same order.

## Errors while a rule runs

`Int` numbers that become too large, and `Int` division or `%` by zero, stop the body. What it changed before stays. A `rule` runs again in the next frame, but a fiber stays stopped until its entity matches again or a script is reloaded. `Float` division by zero gives infinity or "not a number" instead.

These also stop a body: more than 10,000 steps without a `wait`, 10,000 events waiting for the next frame, and spawning with 100,000 entities alive.

## Common mistakes

These lines are errors in a rule for `Health { value = 100 }` and `Speed { value = 1.0 }`:

```wrong
value -= 1                       // Write the component too: Health.value -= 1
Speed.value = 2                  // Float needs a decimal point: 2.0
Speed.value += Health.value      // Types differ: float(Health.value)
let n = 1 n = 2                  // A name cannot be changed
if Health.value { despawn }      // A condition must be a Bool: Health.value > 0
wait 1.0                         // Only fibers can wait
if 0 < Health.value < 9 {}       // Write: 0 < Health.value and Health.value < 9
```

The words of the language, such as `end`, `to`, `by` and `with`, cannot name components, events, rules or values, but fields can have them. Names have at most 200 bytes.
