//! What the page does with the engine, tried with small scripts.

use arena::{Arena, Player};

const SETUP: &str = "
component Ready {}
rule setup for Game without Ready {
    add Ready
    spawn {
        Player, Position { x = 1.0, y = 2.0 }, Body { kind = 0, radius = 0.5 },
        Health { value = 3, max = 4 }
    }
    spawn { Position, Body { kind = 5, radius = 0.25 } }
}
";

fn started(script: &str) -> Arena {
    let mut arena = Arena::new(&format!("{SETUP} {script}"), 7).unwrap();
    arena.step(0.0, 0.0);
    arena
}

fn draw(arena: &Arena) -> Vec<f32> {
    let mut out = vec![9.0];
    arena.draw(&mut out);
    out
}

#[test]
fn a_new_game_has_only_the_game_itself() {
    let arena = Arena::new(SETUP, 7).unwrap();
    assert_eq!(arena.world.entity_count(), 1);
    let game = arena.game().unwrap();
    assert_eq!((game.score, game.wave, game.over), (0, 0, false));
    assert!(draw(&arena).is_empty());
}

#[test]
fn draws_everything_with_a_body() {
    let arena = started("");
    let player = [0.0, 1.0, 2.0, 0.5, 0.75];
    let gem = [5.0, 0.0, 0.0, 0.25, 1.0];
    assert_eq!(draw(&arena), [player, gem].concat());
    assert_eq!(arena.health(), 3);
}

#[test]
fn leaves_out_what_has_no_place() {
    for value in [
        "1.0 / 0.0",
        "-1.0 / 0.0",
        "0.0 / 0.0",
        "1000000000000000000000000000000000000000000.0",
    ] {
        for field in ["Position.x", "Position.y", "Body.radius"] {
            let rule = format!("rule lose for Player, Position, Body {{ {field} = {value} }}");
            let mut arena = started(&rule);
            arena.step(0.0, 0.0);
            assert_eq!(draw(&arena).len(), 5, "{rule}");
        }
    }
    let mut arena = started("rule r for Health { Health.max = 0 }");
    arena.step(0.0, 0.0);
    assert_eq!(draw(&arena)[4], 1.0);
}

#[test]
fn players_get_the_direction() {
    let mut arena = started("");
    for ((x, y), (want_x, want_y)) in [
        ((0.0, 0.0), (0.0, 0.0)),
        ((0.5, 0.0), (0.5, 0.0)),
        ((0.0, -1.0), (0.0, -1.0)),
        ((3.0, 4.0), (0.6, 0.8)),
        ((f64::NAN, 1.0), (0.0, 0.0)),
        ((f64::INFINITY, 1.0), (0.0, 0.0)),
    ] {
        arena.step(x, y);
        let e = arena
            .world
            .query(&[arena.world.registry.id("Player").unwrap()], &[])[0];
        let player = arena.world.get::<Player>(e).unwrap();
        assert!((player.move_x - want_x).abs() < 1e-9, "{x} {y}");
        assert!((player.move_y - want_y).abs() < 1e-9, "{x} {y}");
    }
}

#[test]
fn rules_change_while_the_game_runs() {
    let mut arena = started("rule go for Player, Position { Position.x += 1.0 }");
    assert_eq!(draw(&arena)[1], 2.0);
    arena.step(0.0, 0.0);
    assert_eq!(draw(&arena)[1], 3.0);
    let error = arena
        .load(&format!("{SETUP}\nrule go for Nobody {{}}"))
        .unwrap_err();
    assert_eq!(error, "12:13: unknown component 'Nobody'");
    arena.step(0.0, 0.0);
    assert_eq!(draw(&arena)[1], 4.0);
    let back = "rule go for Player, Position { Position.x -= 1.0 }";
    arena.load(&format!("{SETUP} {back}")).unwrap();
    arena.step(0.0, 0.0);
    assert_eq!(draw(&arena)[1], 3.0);
}

#[test]
fn scripts_cannot_take_away_what_the_page_needs() {
    for name in ["Position", "Body", "Health", "Player", "Game"] {
        let error = Arena::new(&format!("component {name} {{ a = 1 }}"), 1)
            .err()
            .unwrap();
        assert_eq!(error, format!("1:11: duplicate component '{name}'"));
    }
    assert!(Arena::new("rule", 1).is_err());
}

#[test]
fn bad_rules_do_not_end_the_program() {
    for (rules, reported) in [
        ("rule gone for Game { despawn }", false),
        ("rule gone for Player { despawn }", false),
        ("fiber busy for Game { while true { } }", true),
        ("rule fail for Game { Game.score = 1 / 0 }", true),
        ("rule many for Position { spawn { Position, Body } }", true),
    ] {
        let mut arena = started(rules);
        for _ in 0..40 {
            arena.step(1.0, 0.0);
        }
        draw(&arena);
        arena.health();
        arena.game();
        assert_eq!(
            !arena.errors().is_empty(),
            reported,
            "{rules}: {}",
            arena.errors()
        );
        let clear = "rule clear for Position { despawn }";
        arena.load(clear).unwrap();
        arena.step(0.0, 0.0);
        assert!(draw(&arena).is_empty(), "{rules}");
        assert_eq!(arena.errors(), "", "{rules}");
    }
    let mut arena = Arena::new("", 1).unwrap();
    arena.step(1.0, 1.0);
    assert_eq!((arena.health(), draw(&arena).len()), (0, 0));
}

#[test]
fn errors_tell_where() {
    let arena = started("\nrule fail for Game { Game.score = 1 / 0 }");
    let errors = arena.errors();
    assert!(errors.starts_with("12:37: "), "{errors}");
    assert!(errors.contains("fail"), "{errors}");
}

#[test]
fn tells_when_only_a_restart_helps() {
    for (rules, broken) in [
        ("", false),
        ("rule fail for Game { Game.score = 1 / 0 }", false),
        ("rule gone for Player { despawn }", true),
        ("rule gone for Game { despawn }", true),
        (
            "rule nan for Player, Position { Position.x = 0.0 / 0.0 }",
            true,
        ),
        ("rule many for Position { spawn { Position } }", true),
    ] {
        let mut arena = started(rules);
        for _ in 0..20 {
            arena.step(0.0, 0.0);
        }
        assert_eq!(arena.needs_restart(), broken, "{rules}");
    }
}

#[test]
fn errors_use_plain_words() {
    // Together, the entities broadcast more events than one frame may have.
    let mut arena = started(
        "event e {}
        fiber fill for Game { while Game.score < 1000 { spawn { Position } Game.score += 1 } }
        rule many for Position { each p for Position { broadcast e } }",
    );
    for _ in 0..3 {
        arena.step(0.0, 0.0);
    }
    let errors = arena.errors();
    assert!(errors.contains("stopped: too many events"), "{errors}");
}

#[test]
fn the_seed_decides_the_random_numbers() {
    let place = |seed| {
        let rule = "rule jump for Player, Position { Position.x = random(0.0, 1.0) }";
        let mut arena = Arena::new(&format!("{SETUP} {rule}"), seed).unwrap();
        arena.step(0.0, 0.0);
        arena.step(0.0, 0.0);
        draw(&arena)[1]
    };
    assert_eq!(place(1), place(1));
    assert_ne!(place(1), place(2));
}
