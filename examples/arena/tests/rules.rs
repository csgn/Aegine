//! Plays the game with its real rules.

use arena::{Arena, Body, Health, Player, Position, RULES};
use engine_core::{Entity, Value};

const SECOND: usize = 60;
/// Half the size of the arena.
const HALF_WIDTH: f32 = 20.0;
const HALF_HEIGHT: f32 = 12.0;

fn start(seed: u32) -> Arena {
    let mut arena = Arena::new(RULES, seed).unwrap_or_else(|e| panic!("{e}"));
    arena.step(0.0, 0.0);
    arena
}

/// Kind, x, y, radius and health of everything with one of these kinds.
fn seen(arena: &Arena, kinds: std::ops::RangeInclusive<i64>) -> Vec<[f32; 5]> {
    let mut out = Vec::new();
    arena.draw(&mut out);
    let all = out.chunks(5).map(|c| <[f32; 5]>::try_from(c).unwrap());
    all.filter(|b| kinds.contains(&(b[0] as i64))).collect()
}

fn player(arena: &Arena) -> [f32; 5] {
    let players = seen(arena, 0..=0);
    assert_eq!(players.len(), 1);
    players[0]
}

/// Runs away from enemies nearby, stays off the walls, and collects gems.
fn careful(arena: &Arena) -> (f64, f64) {
    let [_, x, y, ..] = player(arena);
    let (mut dx, mut dy) = (-x * 0.02, -y * 0.04);
    for [_, ex, ey, ..] in seen(arena, 1..=3) {
        let square = ((x - ex).powi(2) + (y - ey).powi(2)).max(0.1);
        if square < 49.0 {
            dx += (x - ex) / square * 2.0;
            dy += (y - ey) / square * 2.0;
        }
    }
    for [_, gx, gy, ..] in seen(arena, 5..=5) {
        let square = ((x - gx).powi(2) + (y - gy).powi(2)).max(0.1);
        dx += (gx - x) / square * 0.8;
        dy += (gy - y) / square * 0.8;
    }
    (f64::from(dx) * 4.0, f64::from(dy) * 4.0)
}

#[test]
fn a_game_starts_with_one_healthy_player() {
    let arena = start(1);
    let [_, x, y, _, health] = player(&arena);
    assert_eq!((x, y, health), (0.0, 0.0, 1.0));
    assert_eq!(arena.health(), 5);
    let game = arena.game().unwrap();
    assert_eq!((game.wave, game.score, game.over), (1, 0, false));
}

#[test]
fn the_player_walks_but_stays_in_the_arena() {
    for (x, y) in [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0), (1.0, 1.0)] {
        let mut arena = start(1);
        for _ in 0..30 {
            arena.step(x, y);
        }
        let [_, px, py, radius, _] = player(&arena);
        let walked = f64::from(px).hypot(f64::from(py));
        assert!((2.0..6.0).contains(&walked), "{walked}");
        assert!(f64::from(px) * x + f64::from(py) * y > 2.0);
        for _ in 0..10 * SECOND {
            arena.step(x, y);
        }
        let [_, px, py, ..] = player(&arena);
        assert!(
            px.abs() <= HALF_WIDTH - radius && py.abs() <= HALF_HEIGHT - radius,
            "{px} {py}"
        );
    }
}

#[test]
fn enemies_are_equally_fast_in_every_direction() {
    let mut arena = start(1);
    let mut place = |x: f64, y: f64| -> Entity {
        let w = &mut arena.world;
        let e = w.spawn();
        for name in ["Position", "Body", "Health", "Enemy"] {
            let c = w.registry.id(name).unwrap();
            w.add(e, c).unwrap();
        }
        let speed = w.registry.id("Enemy").unwrap();
        w.set_field(e, speed, "speed", Value::Float(3.0)).unwrap();
        *w.get_mut::<Position>(e).unwrap() = Position { x, y };
        w.get_mut::<Health>(e).unwrap().value = 100;
        w.get_mut::<Body>(e).unwrap().radius = 0.5;
        e
    };
    let enemies = [
        place(10.0, 0.0),
        place(0.0, -9.0),
        place(-8.0, 8.0),
        place(12.0, 5.0),
    ];
    let distance = |arena: &Arena, e: Entity| {
        let at = arena.world.get::<Position>(e).unwrap();
        at.x.hypot(at.y)
    };
    let before = enemies.map(|e| distance(&arena, e));
    for _ in 0..30 {
        arena.step(0.0, 0.0);
    }
    for (e, before) in enemies.into_iter().zip(before) {
        let walked = before - distance(&arena, e);
        assert!((walked - 1.5).abs() < 0.015, "{walked}");
    }
}

#[test]
fn who_stands_still_loses() {
    for seed in 1..4 {
        let mut arena = start(seed);
        let frames = (0..180 * SECOND).take_while(|_| {
            arena.step(0.0, 0.0);
            !arena.game().unwrap().over
        });
        let seconds = frames.count() / SECOND;
        assert!((15..180).contains(&seconds), "{seconds}");
        assert_eq!(arena.health(), 0);
        let game = arena.game().unwrap();
        let end = (game.score, game.wave);
        let place = player(&arena);
        for _ in 0..20 * SECOND {
            arena.step(1.0, 0.0);
        }
        let game = arena.game().unwrap();
        assert_eq!((game.score, game.wave), end);
        assert_eq!(player(&arena), place);
        assert_eq!(arena.errors(), "");
    }
}

#[test]
fn a_careful_player_gets_far() {
    let mut waves = Vec::new();
    for (seed, seconds) in [(1, 300), (2, 90), (3, 90)] {
        let mut arena = start(seed);
        let mut most = 0;
        for _ in 0..seconds * SECOND {
            let (x, y) = careful(&arena);
            arena.step(x, y);
            most = most.max(arena.world.entity_count());
            if arena.game().unwrap().over {
                break;
            }
        }
        let game = arena.game().unwrap();
        waves.push((game.wave, game.score));
        assert!(game.wave >= 3 && game.score > 10, "{waves:?}");
        assert!(most < 1000, "{most}");
        assert_eq!(arena.errors(), "");
    }
    println!("{waves:?}");
}

#[test]
fn every_kind_appears_and_a_hit_costs_one_health() {
    let mut arena = start(2);
    let mut kinds = std::collections::BTreeSet::new();
    let mut health = arena.health();
    for frame in 0..120 * SECOND {
        // Keeps the player alive.
        let e = {
            let id = arena.world.registry.id("Player").unwrap();
            arena.world.query(&[id], &[])[0]
        };
        if arena.health() < 3 {
            arena.world.get_mut::<Health>(e).unwrap().value = 5;
            health = 5;
        }
        assert!(arena.world.get::<Player>(e).is_some());
        let (x, y) = careful(&arena);
        arena.step(x, y);
        assert!(arena.health() >= health - 1, "frame {frame}");
        health = arena.health();
        kinds.extend(seen(&arena, 0..=9).iter().map(|b| b[0] as i64));
    }
    assert_eq!(kinds.into_iter().collect::<Vec<_>>(), [0, 1, 2, 3, 4, 5, 6]);
}

#[test]
fn the_same_seed_gives_the_same_game() {
    let play = |seed: u32| {
        let mut arena = start(seed);
        for frame in 0..20 * SECOND {
            arena.step(if frame % 120 < 60 { 1.0 } else { -1.0 }, 0.3);
        }
        seen(&arena, 0..=9)
    };
    assert_eq!(play(1), play(1));
    assert_ne!(play(1), play(2));
}

#[test]
fn an_edit_of_the_waves_does_not_skip_one() {
    let mut arena = start(1);
    for pause in ["0.3", "0.2", "0.1"] {
        let edited = RULES.replace("wait 0.4", &format!("wait {pause}"));
        assert_ne!(edited, RULES);
        arena.load(&edited).unwrap();
        for _ in 0..SECOND {
            arena.step(0.0, 0.0);
        }
        assert_eq!(arena.game().unwrap().wave, 1);
    }
}
