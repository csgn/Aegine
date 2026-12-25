//! The functions that the page calls.
//!
//! Texts and lists stay here. The page gets their address and length, which are
//! valid until its next call.

use std::cell::RefCell;

use crate::{Arena, RULES};

struct Page {
    arena: Option<Arena>,
    /// The rules that were loaded last without errors.
    rules: String,
    /// Written by the page.
    text: Vec<u8>,
    message: String,
    points: Vec<f32>,
}

thread_local! {
    static PAGE: RefCell<Page> = RefCell::new(Page {
        arena: None,
        rules: RULES.to_owned(),
        text: Vec::new(),
        message: String::new(),
        points: Vec::new(),
    });
}

fn page<T>(run: impl FnOnce(&mut Page) -> T) -> T {
    PAGE.with(|page| run(&mut page.borrow_mut()))
}

/// Starts a new game with the rules that were loaded last.
#[no_mangle]
pub extern "C" fn arena_restart(seed: u32) {
    page(|p| p.arena = Arena::new(&p.rules, seed).ok());
}

/// Makes room for `len` bytes of text, which the page then writes.
#[no_mangle]
pub extern "C" fn arena_text(len: usize) -> *mut u8 {
    page(|p| {
        p.text = vec![0; len];
        p.text.as_mut_ptr()
    })
}

/// Loads the rules in the text. Returns whether they have no errors. Otherwise
/// the message has them.
#[no_mangle]
pub extern "C" fn arena_load() -> bool {
    page(|p| {
        let rules = String::from_utf8_lossy(&p.text).into_owned();
        let loaded = match &mut p.arena {
            Some(arena) => arena.load(&rules),
            None => Arena::new(&rules, 0).map(|_| ()),
        };
        match loaded {
            Ok(()) => {
                p.rules = rules;
                true
            }
            Err(errors) => {
                p.message = errors;
                false
            }
        }
    })
}

/// Puts the original rules into the message.
#[no_mangle]
pub extern "C" fn arena_original_rules() {
    page(|p| p.message = RULES.to_owned());
}

/// Puts the errors of running rules into the message.
#[no_mangle]
pub extern "C" fn arena_errors() {
    page(|p| p.message = p.arena.as_ref().map_or(String::new(), Arena::errors));
}

#[no_mangle]
pub extern "C" fn arena_message() -> *const u8 {
    page(|p| p.message.as_ptr())
}

#[no_mangle]
pub extern "C" fn arena_message_len() -> usize {
    page(|p| p.message.len())
}

#[no_mangle]
pub extern "C" fn arena_step(move_x: f64, move_y: f64) {
    page(|p| {
        if let Some(arena) = &mut p.arena {
            arena.step(move_x, move_y);
        }
    });
}

#[no_mangle]
pub extern "C" fn arena_needs_restart() -> bool {
    page(|p| p.arena.as_ref().is_some_and(Arena::needs_restart))
}

/// Updates the list of what to draw. See `Arena::draw`.
#[no_mangle]
pub extern "C" fn arena_draw() -> *const f32 {
    page(|p| {
        p.points.clear();
        if let Some(arena) = &p.arena {
            arena.draw(&mut p.points);
        }
        p.points.as_ptr()
    })
}

#[no_mangle]
pub extern "C" fn arena_draw_len() -> usize {
    page(|p| p.points.len())
}

fn state(read: impl Fn(&Arena) -> i64) -> f64 {
    page(|p| p.arena.as_ref().map_or(0, read) as f64)
}

#[no_mangle]
pub extern "C" fn arena_score() -> f64 {
    state(|a| a.game().map_or(0, |g| g.score))
}

#[no_mangle]
pub extern "C" fn arena_wave() -> f64 {
    state(|a| a.game().map_or(0, |g| g.wave))
}

#[no_mangle]
pub extern "C" fn arena_over() -> bool {
    state(|a| a.game().map_or(0, |g| g.over.into())) != 0.0
}

#[no_mangle]
pub extern "C" fn arena_health() -> f64 {
    state(Arena::health)
}
