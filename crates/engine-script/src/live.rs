//! Scripts that can be replaced while the game runs.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::Rc;

use engine_core::{ComponentId, FieldDef, FieldType, Schedule, Value, World};

use crate::ast::{Name, Rule, Script, Trigger};
use crate::check::{field_types, function_results, registered};
use crate::code::{lower_functions, Events, Names};
use crate::diagnostic::Diagnostic;
use crate::fiber::Progress;
use crate::lexer::TokenKind;
use crate::parser::parse;
use crate::run::{clear_errors, RuleSystem};
use crate::{compiled, errors, events_of, same_fields, schema, Compiled};

/// An error in a script given to `load`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LoadError {
    /// The name of the script that has the error. It can be another one than the
    /// script being loaded, if that one no longer has what the other needs.
    pub script: String,
    pub diagnostic: Diagnostic,
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.script, self.diagnostic)
    }
}

impl std::error::Error for LoadError {}

/// The text of a script given to `load`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ScriptText<'a> {
    /// `None` until a version without errors was loaded.
    pub running: Option<&'a str>,
    /// The version loaded last. If it is not the running one, it waits.
    pub latest: &'a str,
}

/// Everything loaded into a world.
#[derive(Default)]
pub(crate) struct Live {
    scripts: Vec<LiveScript>,
    /// Every component a script ever declared here, even if none does now.
    components: BTreeMap<String, ComponentId>,
    /// The events the running scripts declare.
    pub(crate) events: Events,
}

impl Live {
    pub(crate) fn running(&self) -> impl Iterator<Item = &str> {
        let empty = |s: &Rc<Source>| s.text.trim().is_empty();
        let runs = move |s: &&LiveScript| s.running.as_ref().is_some_and(|s| !empty(s));
        self.scripts.iter().filter(runs).map(|s| s.name.as_str())
    }

    pub(crate) fn waiting(&self) -> impl Iterator<Item = &str> {
        let waits = |s: &&LiveScript| s.running.as_ref() != Some(&s.latest);
        self.scripts.iter().filter(waits).map(|s| s.name.as_str())
    }

    pub(crate) fn text(&self, name: &str) -> Option<ScriptText<'_>> {
        let script = self.scripts.iter().find(|s| s.name == name)?;
        Some(ScriptText {
            running: script.running.as_ref().map(|s| s.text.as_str()),
            latest: &script.latest.text,
        })
    }

    pub(crate) fn name(&self, script: u32) -> Option<&str> {
        let found = self.scripts.iter().find(|s| s.index == script);
        found.map(|s| s.name.as_str())
    }
}

struct LiveScript {
    name: String,
    index: u32,
    /// `None` until a version without errors was loaded.
    running: Option<Rc<Source>>,
    /// The latest source. If it is not running, it waits.
    latest: Rc<Source>,
    rules: Vec<LiveRule>,
}

impl LiveScript {
    fn new(name: &str, index: u32) -> LiveScript {
        LiveScript {
            name: name.to_owned(),
            index,
            running: None,
            latest: Source::new(""),
            rules: Vec::new(),
        }
    }
}

/// One version of a script. It is parsed only once, although each load can check
/// it many times.
struct Source {
    text: String,
    script: Result<Script, Diagnostic>,
}

impl Source {
    fn new(text: &str) -> Rc<Source> {
        Rc::new(Source {
            text: text.to_owned(),
            script: parse(text),
        })
    }
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

/// Lets a rule go on after its script was replaced.
struct LiveRule {
    key: RuleKey,
    /// The rule must start again if one of these changes the type of a field.
    used: BTreeSet<ComponentId>,
    progress: Rc<RefCell<Progress>>,
}

/// A rule goes on if one in the new version has the same key.
#[derive(PartialEq)]
enum RuleKey {
    /// Two fibers with the same key do the same.
    Fiber {
        /// The name and the filter, which a behavior adds to.
        names: Vec<String>,
        tokens: Vec<TokenKind>,
        /// The types of the functions it calls. A local can hold their values.
        results: BTreeMap<String, FieldType>,
    },
    /// An `on end` rule takes over what waits for one with the same filter.
    End {
        with: Vec<String>,
        without: Vec<String>,
    },
}

impl RuleKey {
    /// `functions` are those of the script, with the types they return. `None`
    /// for rules that remember nothing.
    fn new(rule: &Rule, functions: &BTreeMap<&str, FieldType>) -> Option<RuleKey> {
        let texts = |names: &[Name]| names.iter().map(|n| n.text.clone()).collect();
        match rule.trigger {
            Trigger::Frame | Trigger::Event(_) => None,
            Trigger::Fiber => {
                let mut names: Vec<String> = texts(&rule.with);
                names.push(rule.name.text.clone());
                let tokens = rule.tokens.clone();
                let called = |pair: &[TokenKind]| match pair {
                    [TokenKind::Ident(name), TokenKind::Symbol("(")] => {
                        let result = functions.get(name.as_str())?;
                        Some((name.clone(), *result))
                    }
                    _ => None,
                };
                let results = tokens.windows(2).filter_map(called).collect();
                Some(RuleKey::Fiber {
                    names,
                    tokens,
                    results,
                })
            }
            Trigger::End => Some(RuleKey::End {
                with: texts(&rule.with),
                without: texts(&rule.without),
            }),
        }
    }
}

/// Loads a script, or replaces the one that was loaded under the same `name`.
/// Call it between two frames, always with the same `schedule` for a `world`.
///
/// Scripts run in the order in which their names were first given to `load`, and
/// can use what earlier ones declare. If a script has errors, everything stays as
/// it was. The script then waits, and is tried again whenever another one loads,
/// because a change can span several scripts. Only the first 100 errors of each
/// script are listed.
///
/// When a script is replaced, entities and their components stay. A component's
/// fields follow its new declaration: see `World::redefine`. Fibers that were
/// not edited go on where they were; edited and failed ones start again. The
/// runtime errors of all loaded scripts are cleared.
pub fn load(
    name: &str,
    src: &str,
    world: &mut World,
    schedule: &mut Schedule,
) -> Result<(), Vec<LoadError>> {
    // Taken out, so that the world can change meanwhile.
    let mut state = std::mem::take(compiled(world));
    let result = state.load(name, src, world, schedule);
    *compiled(world) = state;
    result
}

/// Finds the errors that `load` would find with the same arguments, but loads
/// nothing.
pub fn check_script(name: &str, src: &str, world: &mut World) -> Result<(), Vec<LoadError>> {
    let mut state = std::mem::take(compiled(world));
    let result = state.check_script(name, src, world);
    *compiled(world) = state;
    result
}

/// Which source of each script to run, in the order of `Live::scripts`. `None`
/// leaves the script out.
type Sources = Vec<Option<Rc<Source>>>;

impl Compiled {
    fn load(
        &mut self,
        name: &str,
        src: &str,
        world: &mut World,
        schedule: &mut Schedule,
    ) -> Result<(), Vec<LoadError>> {
        let known = self.live.scripts.iter().position(|s| s.name == name);
        let loaded = known.unwrap_or_else(|| {
            let index = self.new_script();
            self.live.scripts.push(LiveScript::new(name, index));
            // Takes its place in the order, even if it has errors for now.
            schedule.set_group(&group(name), Vec::new());
            self.live.scripts.len() - 1
        });
        self.live.scripts[loaded].latest = Source::new(src);
        let sources = self.newest_that_fit(loaded, world)?;
        let running = self.live.scripts.iter().map(|s| &s.running);
        if !running.eq(&sources) {
            self.replace(sources, world, schedule);
        }
        Ok(())
    }

    fn check_script(&mut self, name: &str, src: &str, world: &World) -> Result<(), Vec<LoadError>> {
        let known = self.live.scripts.iter().position(|s| s.name == name);
        let checked = known.unwrap_or_else(|| {
            // Only for the check, so it needs no index of its own.
            self.live.scripts.push(LiveScript::new(name, u32::MAX));
            self.live.scripts.len() - 1
        });
        let latest = &mut self.live.scripts[checked].latest;
        let before = std::mem::replace(latest, Source::new(src));
        let result = self.newest_that_fit(checked, world);
        self.live.scripts[checked].latest = before;
        if known.is_none() {
            self.live.scripts.pop();
        }
        result.map(|_| ())
    }

    /// Finds sources without errors that include the latest one of the script
    /// `loaded`. The errors, if there are none, are those in the latest sources.
    fn newest_that_fit(&self, loaded: usize, world: &World) -> Result<Sources, Vec<LoadError>> {
        let scripts = &self.live.scripts;
        // Edits that have no errors themselves, but cause some in other scripts.
        let mut causes = BTreeSet::new();
        let mut reported = None;
        let mut sources = loop {
            let (sources, errors) = match self.fit_without(&causes, loaded, world) {
                Ok(found) => break found,
                Err(failed) => failed,
            };
            let found = self.causes(self.failing(&errors), &causes, &sources, loaded, world);
            let errors = reported.get_or_insert(errors);
            if found.is_empty() {
                return Err(std::mem::take(errors));
            }
            causes.extend(found);
        };
        // Some may have been left out needlessly, or fit again without another.
        let waiting = (0..scripts.len()).filter(|_| !causes.is_empty());
        for i in waiting {
            let latest = Some(Rc::clone(&scripts[i].latest));
            if sources[i] == latest {
                continue;
            }
            let left_out = std::mem::replace(&mut sources[i], latest);
            if self.check(&sources, 0, world).is_err() {
                sources[i] = left_out;
            }
        }
        Ok(sources)
    }

    /// The first script with an error.
    fn failing(&self, errors: &[LoadError]) -> usize {
        let mut scripts = self.live.scripts.iter();
        let failing = scripts.position(|s| errors.iter().any(|e| e.script == s.name));
        failing.expect("errors name a script")
    }

    /// Checks the latest sources, but the running ones for scripts in `causes` and
    /// those with errors. Fails if that is not enough.
    fn fit_without(
        &self,
        causes: &BTreeSet<usize>,
        loaded: usize,
        world: &World,
    ) -> Result<Sources, (Sources, Vec<LoadError>)> {
        let scripts = &self.live.scripts;
        let source = |(i, s): (usize, &LiveScript)| {
            if causes.contains(&i) {
                s.running.clone()
            } else {
                Some(Rc::clone(&s.latest))
            }
        };
        let mut sources: Sources = scripts.iter().enumerate().map(source).collect();
        let mut left_out = BTreeMap::new();
        loop {
            let errors = match self.check(&sources, 0, world) {
                Ok(()) => return Ok(sources),
                Err(errors) => errors,
            };
            // Only the first one, as it can cause the errors in others.
            let failing = self.failing(&errors);
            let script = &scripts[failing];
            if failing != loaded && sources[failing] != script.running {
                sources[failing] = script.running.clone();
                let own = errors.into_iter().filter(|e| e.script == script.name);
                left_out.insert(&script.name, own.collect());
                continue;
            }
            // An error in a version that only still runs would point to text that
            // its author no longer sees.
            let mut reported = Vec::new();
            for e in &errors {
                match left_out.get_mut(&e.script) {
                    Some(latest) => reported.append(latest),
                    None => reported.push(e.clone()),
                }
            }
            return Err((sources, reported));
        }
    }

    /// Finds waiting edits that cause the errors in the script `failing`, and none
    /// that have nothing to do with it. `known` are causes found before. Empty if
    /// it has errors whatever is left out.
    fn causes(
        &self,
        failing: usize,
        known: &BTreeSet<usize>,
        sources: &Sources,
        loaded: usize,
        world: &World,
    ) -> Vec<usize> {
        let scripts = &self.live.scripts;
        let edits = (0..failing).filter(|&i| {
            // Scripts only depend on those before them.
            i != loaded && sources[i] != scripts[i].running
        });
        let edits: Vec<usize> = edits.collect();
        let fits_without = |edits: &[usize]| {
            let mut without = sources[..=failing].to_vec();
            for &i in edits {
                without[i] = scripts[i].running.clone();
            }
            self.check(&without, failing, world).is_ok()
        };
        if let Some(&single) = edits.iter().find(|&&i| fits_without(&[i])) {
            return vec![single];
        }
        // It can need some of them, so all could be too many.
        let enough = (0..edits.len()).rev().find(|&i| fits_without(&edits[i..]));
        let Some(enough) = enough else {
            // Another edit may help that was only left out because of one of these.
            let left_out = |i: usize| {
                let latest = Some(&scripts[i].latest);
                sources[i].as_ref() != latest && !known.contains(&i)
            };
            let last = edits.last().filter(|_| (0..failing).any(left_out));
            return last.copied().into_iter().collect();
        };
        let mut causes = edits[enough..].to_vec();
        for i in causes.clone() {
            let mut fewer = causes.clone();
            fewer.retain(|&e| e != i);
            if fits_without(&fewer) {
                causes = fewer;
            }
        }
        causes
    }

    /// Checks scripts, given in order. Later ones can be missing. Does not look
    /// for errors in those before `first`.
    fn check(
        &self,
        sources: &[Option<Rc<Source>>],
        first: usize,
        world: &World,
    ) -> Result<(), Vec<LoadError>> {
        let mut known = registered(&world.registry);
        known.retain(|name, _| !self.live.components.contains_key(name));
        let mut events = Events::new();
        let mut all = Vec::new();
        for (i, (live, src)) in self.live.scripts.iter().zip(sources).enumerate() {
            let Some(src) = src else { continue };
            let located = |diagnostic| LoadError {
                script: live.name.clone(),
                diagnostic,
            };
            let script = match &src.script {
                Ok(script) => script,
                Err(e) => {
                    // Nothing is known of what it declares, so the scripts after
                    // it would only have misleading errors.
                    all.push(located(e.clone()));
                    return Err(all);
                }
            };
            if i >= first {
                let mut found = errors(script, &known, &[&self.events, &events]);
                found.extend(self.fixed_components(script, world));
                found.sort_by_key(|e| (e.pos.line, e.pos.column));
                shorten(&mut found);
                all.extend(found.into_iter().map(located));
            }
            for component in &script.components {
                let schema = schema(component);
                let fields = field_types(&schema);
                known.entry(schema.name).or_insert(fields);
            }
            events.extend(events_of(script));
        }
        if all.is_empty() {
            Ok(())
        } else {
            Err(all)
        }
    }

    /// Finds changes to components that scripts from `compile` rely on.
    fn fixed_components(&self, script: &Script, world: &World) -> Vec<Diagnostic> {
        let changed = script.components.iter().filter(|d| {
            let id = self.live.components.get(&d.name.text);
            id.is_some_and(|id| {
                self.fixed.contains(id) && !same_fields(world.registry.schema(*id), d)
            })
        });
        changed
            .map(|d| {
                let message = format!(
                    "'{}' is used by a script that cannot be reloaded, so its fields must stay the same",
                    d.name.text
                );
                Diagnostic::new(d.name.pos, message)
            })
            .collect()
    }

    /// Makes `sources` the running ones. They must have passed `check`.
    fn replace(&mut self, sources: Sources, world: &mut World, schedule: &mut Schedule) {
        let parsed = sources.iter().flatten().map(|s| s.script.as_ref());
        let scripts: Vec<&Script> = parsed.map(|s| s.expect("the source was checked")).collect();
        let retyped = self.declare_components(&scripts, world);
        let mut events = Events::new();
        let present = self.live.scripts.iter_mut().zip(&sources);
        let present = present.filter_map(|(live, src)| Some((live, src.as_ref()?)));
        for ((live, src), script) in present.zip(scripts) {
            live.running = Some(Rc::clone(src));
            // An edit to one script can fix an error in another.
            clear_errors(world, live.index);
            let own_events = events_of(script);
            let mut old = std::mem::take(&mut live.rules);
            let mut systems = Vec::new();
            let functions = lower_functions(&script.functions);
            let results = function_results(script);
            for rule in &script.rules {
                let names = Names {
                    functions: &functions,
                    registry: &world.registry,
                    events: &own_events,
                    used: RefCell::default(),
                };
                let system = RuleSystem::new(live.index, rule, &names);
                let mut progress = Rc::default();
                if let Some(key) = RuleKey::new(rule, &results) {
                    let same = |r: &LiveRule| r.key == key && r.used.is_disjoint(&retyped);
                    if let Some(i) = old.iter().position(same) {
                        progress = old.remove(i).progress;
                        progress.borrow_mut().restart_failed();
                    }
                    let used = match key {
                        RuleKey::Fiber { .. } => names.used.into_inner(),
                        // `World::redefine` updates the values that wait.
                        RuleKey::End { .. } => BTreeSet::new(),
                    };
                    live.rules.push(LiveRule {
                        key,
                        used,
                        progress: Rc::clone(&progress),
                    });
                }
                systems.push(system.into_system(progress));
            }
            for rule in old {
                if let Some(watch) = rule.progress.borrow().watch {
                    world.unwatch(watch);
                }
            }
            schedule.set_group(&group(&live.name), systems);
            events.extend(own_events);
        }
        self.update_pending_events(&events, world);
        self.live.events = events;
    }

    /// Registers or redefines every component. Returns those with a field that
    /// changed its type.
    fn declare_components(
        &mut self,
        scripts: &[&Script],
        world: &mut World,
    ) -> BTreeSet<ComponentId> {
        const CHECKED: &str = "components were checked";
        let mut retyped = BTreeSet::new();
        for schema in scripts.iter().flat_map(|s| &s.components).map(schema) {
            let Some(&id) = self.live.components.get(&schema.name) else {
                let name = schema.name.clone();
                let id = world.registry.register_dynamic(schema).expect(CHECKED);
                self.live.components.insert(name, id);
                continue;
            };
            let old = world.registry.schema(id);
            if *old == schema {
                continue;
            }
            let (old, new) = (field_types(old), field_types(&schema));
            if new
                .iter()
                .any(|(f, ty)| old.get(f).is_some_and(|old| old != ty))
            {
                retyped.insert(id);
            }
            world.redefine(id, schema.fields).expect(CHECKED);
        }
        retyped
    }

    /// Passes on the arguments of events that wait for the next frame by name,
    /// because their positions may have changed. Drops those that are no longer
    /// declared: they could be declared differently before they are delivered.
    fn update_pending_events(&self, new: &Events, world: &mut World) {
        world.retain_pending_events(|event| {
            let Some(old) = self.live.events.get(&event.name) else {
                return true;
            };
            let Some(new) = new.get(&event.name) else {
                return self.events.contains_key(&event.name);
            };
            // Leaves alone what the host emitted with wrong arguments.
            let types = old.fields.iter().map(|f| f.default.ty());
            if old == new || !types.eq(event.args.iter().map(Value::ty)) {
                return true;
            }
            let args = new.fields.iter().map(|field| {
                let same =
                    |f: &FieldDef| f.name == field.name && f.default.ty() == field.default.ty();
                let i = old.fields.iter().position(same);
                i.map_or(&field.default, |i| &event.args[i]).clone()
            });
            event.args = args.collect();
            true
        });
    }
}

/// How many errors of one script are listed. Each repeats the script's name.
const MAX_ERRORS: usize = 100;

fn shorten(errors: &mut Vec<Diagnostic>) {
    if errors.len() > MAX_ERRORS {
        let message = format!("{} more errors", errors.len() - MAX_ERRORS);
        let more = Diagnostic::new(errors[MAX_ERRORS].pos, message);
        errors.truncate(MAX_ERRORS);
        errors.push(more);
    }
}

/// The group of systems that belongs to a script. The host may use the plain name
/// for its own.
fn group(script: &str) -> String {
    format!("script {script}")
}
