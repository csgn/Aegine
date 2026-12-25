use std::collections::{BTreeMap, BTreeSet};

use engine_core::{FieldType, Registry, Schema, Value};

use crate::ast::*;
use crate::diagnostic::{Diagnostic, Pos};
use crate::near::MAX_DIMENSIONS;
use crate::parser::MAX_DEPTH;
use crate::run::MAX_STEPS;

type Fields = BTreeMap<String, FieldType>;

/// Components that a script can use without declaring them.
pub(crate) type Components = BTreeMap<String, Fields>;

pub(crate) fn field_types(schema: &Schema) -> Fields {
    let fields = schema.fields.iter();
    fields.map(|f| (f.name.clone(), f.default.ty())).collect()
}

pub(crate) fn registered(registry: &Registry) -> Components {
    let schemas = registry.schemas();
    schemas.map(|s| (s.name.clone(), field_types(s))).collect()
}

/// Checks names and types against the script itself and the `known` components.
/// Returns every error, in source order.
pub(crate) fn check(script: &Script, known: &Components) -> Vec<Diagnostic> {
    let mut checker = Checker::new(known);
    checker.script(script);
    let mut errors = checker.errors;
    errors.sort_by_key(|e| (e.pos.line, e.pos.column));
    // Every rule of a behavior repeats the errors in the behavior's filter.
    errors.dedup();
    errors
}

/// The type that each function of a checked script returns.
pub(crate) fn function_results(script: &Script) -> BTreeMap<&str, FieldType> {
    static NONE: Components = Components::new();
    let mut checker = Checker::new(&NONE);
    checker.declared_functions(script);
    let functions = checker.functions.into_iter();
    let results = functions.map(|(name, f)| Some((name, f?.result?)));
    results.flatten().collect()
}

struct Checker<'a> {
    known: &'a Components,
    /// Declared in the script.
    components: BTreeMap<&'a str, Fields>,
    events: BTreeMap<&'a str, Fields>,
    /// `None` until the function was checked.
    functions: BTreeMap<&'a str, Option<Signature>>,
    /// The function being checked.
    function: Option<&'a str>,
    effort: Effort,
    /// The current rule's `for` list.
    with: Vec<&'a str>,
    /// The event the current rule handles.
    event: Option<&'a Name>,
    in_fiber: bool,
    locals: Vec<Local<'a>>,
    errors: Vec<Diagnostic>,
}

/// What the callers of a function need to know.
#[derive(Clone)]
struct Signature {
    params: Vec<FieldType>,
    /// `None` if finding it failed.
    result: Option<FieldType>,
    /// How many steps a call takes at most.
    steps: usize,
    /// How deep its expressions are, with those of the functions it calls.
    depth: usize,
    /// Whether this is too much, which was reported.
    failed: bool,
}

/// How much there is to do in the current function, and how much of it by calls.
/// Bounds on this keep a few lines from causing endless work.
#[derive(Default)]
struct Effort {
    /// In the current function.
    steps: usize,
    /// In the calls of the current statement.
    calls: usize,
    /// Depth of the expression being checked.
    depth: usize,
    /// The largest depth so far.
    deepest: usize,
    /// Whether there was too much.
    failed: bool,
}

/// A visible local.
struct Local<'a> {
    name: &'a str,
    /// `None` if finding it already failed.
    ty: Option<FieldType>,
    /// If a `with` or `each` binds the name: the `for` list.
    bound: Option<&'a [Name]>,
}

impl<'a> Checker<'a> {
    fn new(known: &'a Components) -> Self {
        Checker {
            known,
            components: BTreeMap::new(),
            events: BTreeMap::new(),
            functions: BTreeMap::new(),
            function: None,
            effort: Effort::default(),
            with: Vec::new(),
            event: None,
            in_fiber: false,
            locals: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn error(&mut self, pos: Pos, message: String) {
        self.errors.push(Diagnostic::new(pos, message));
    }

    fn script(&mut self, script: &'a Script) {
        for d in &script.components {
            let fields = self.declared_fields(d);
            let name = d.name.text.as_str();
            if self.is_component(name) {
                self.error(d.name.pos, format!("duplicate component '{name}'"));
            } else {
                self.components.insert(name, fields);
            }
        }
        for d in &script.events {
            let fields = self.declared_fields(d);
            let name = d.name.text.as_str();
            if self.events.contains_key(name) {
                self.error(d.name.pos, format!("duplicate event '{name}'"));
            } else {
                self.events.insert(name, fields);
            }
        }
        self.declared_functions(script);
        for name in &script.required {
            self.known_component(name);
        }
        let mut rules = BTreeSet::new();
        for rule in &script.rules {
            let name = &rule.name;
            let kind = match rule.trigger {
                Trigger::Frame => "rule",
                Trigger::Fiber => "fiber",
                Trigger::Event(_) | Trigger::End => "",
            };
            if !kind.is_empty() && !rules.insert(&name.text) {
                self.error(name.pos, format!("duplicate {kind} '{}'", name.text));
            }
            self.rule(rule);
        }
    }

    fn declared_functions(&mut self, script: &'a Script) {
        let names = script
            .functions
            .iter()
            .map(|f| (f.name.text.as_str(), None));
        self.functions = names.collect();
        for f in &script.functions {
            let name = f.name.text.as_str();
            let signature = self.signature(f);
            if self.functions[name].is_some() {
                self.error(f.name.pos, format!("duplicate function '{name}'"));
            } else {
                self.functions.insert(name, Some(signature));
            }
        }
    }

    fn signature(&mut self, f: &'a Function) -> Signature {
        self.function = Some(&f.name.text);
        self.effort = Effort::default();
        for (name, ty) in &f.params {
            self.new_local(name, Some(*ty));
        }
        let mut result = None;
        self.steps(&f.body, &mut result);
        self.locals.clear();
        self.function = None;
        let effort = std::mem::take(&mut self.effort);
        Signature {
            params: f.params.iter().map(|(_, ty)| *ty).collect(),
            result,
            steps: effort.steps,
            depth: effort.deepest,
            failed: effort.failed,
        }
    }

    /// Checks a block of a function. `result` is the type of the first value found.
    fn steps(&mut self, body: &'a [Step], result: &mut Option<FieldType>) {
        let outer = self.locals.len();
        for step in body {
            self.effort.calls = 0;
            self.effort.steps += 1;
            match step {
                Step::Let(name, value) => {
                    let ty = self.infer(value);
                    self.new_local(name, ty);
                }
                Step::If(condition, then) => {
                    self.expect(condition, Some(FieldType::Bool));
                    self.steps(then, result);
                }
                Step::Return(value) => {
                    let found = self.infer(value);
                    match (found, *result) {
                        (Some(found), Some(want)) => self.compare(value, found, want),
                        _ => *result = result.or(found),
                    }
                }
            }
        }
        self.locals.truncate(outer);
    }

    fn declared_fields(&mut self, d: &Declaration) -> Fields {
        let mut fields = Fields::new();
        for (name, value) in &d.fields {
            if fields.contains_key(&name.text) {
                self.error(name.pos, format!("duplicate field '{}'", name.text));
            } else {
                fields.insert(name.text.clone(), value.ty());
            }
        }
        fields
    }

    fn is_component(&self, name: &str) -> bool {
        self.components.contains_key(name) || self.known.contains_key(name)
    }

    fn known_component(&mut self, name: &Name) {
        if !self.is_component(&name.text) {
            self.error(name.pos, format!("unknown component '{}'", name.text));
        }
    }

    fn rule(&mut self, rule: &'a Rule) {
        self.effort = Effort::default();
        self.filter(&rule.with, &rule.without);
        self.with = rule.with.iter().map(|n| n.text.as_str()).collect();
        self.in_fiber = matches!(rule.trigger, Trigger::Fiber);
        self.event = match &rule.trigger {
            Trigger::Frame | Trigger::Fiber | Trigger::End => None,
            Trigger::Event(name) => {
                self.known_event(name);
                Some(name)
            }
        };
        self.block(&rule.body);
    }

    fn filter(&mut self, with: &[Name], without: &[Name]) {
        for name in with.iter().chain(without) {
            self.known_component(name);
        }
        for name in without {
            if with.iter().any(|n| n.text == name.text) {
                let message = format!("'{}' is both required and excluded", name.text);
                self.error(name.pos, message);
            }
        }
    }

    fn known_event(&mut self, name: &Name) -> bool {
        let known = self.events.contains_key(name.text.as_str());
        if !known {
            self.error(name.pos, format!("unknown event '{}'", name.text));
        }
        known
    }

    fn block(&mut self, body: &'a [Stmt]) {
        let outer = self.locals.len();
        for stmt in body {
            self.stmt(stmt);
        }
        self.locals.truncate(outer);
    }

    /// Checks a block in which `name` is an entity that matches `with`.
    fn bound_block(&mut self, name: &'a Name, with: &'a [Name], body: &'a [Stmt]) {
        self.new_name(name);
        self.locals.push(Local {
            name: &name.text,
            ty: Some(FieldType::Entity),
            bound: Some(with),
        });
        self.block(body);
        self.locals.pop();
    }

    /// Returns whether `name` is still free.
    fn new_name(&mut self, name: &Name) -> bool {
        let free = self.local(&name.text).is_none();
        if !free {
            self.error(name.pos, format!("'{}' is already defined", name.text));
        }
        free
    }

    fn new_local(&mut self, name: &'a Name, ty: Option<FieldType>) {
        if self.new_name(name) {
            self.locals.push(Local {
                name: &name.text,
                ty,
                bound: None,
            });
        }
    }

    fn local(&self, name: &str) -> Option<&Local<'a>> {
        self.locals.iter().rfind(|l| l.name == name)
    }

    fn stmt(&mut self, stmt: &'a Stmt) {
        self.effort.calls = 0;
        match &stmt.kind {
            StmtKind::Let { name, value } => {
                let ty = self.infer(value);
                self.new_local(name, ty);
            }
            StmtKind::Assign {
                on,
                component,
                field,
                op,
                value,
            } => {
                let mut ty = match on {
                    Some(name) => self.bound_field(name, component, field),
                    None => self.component_field(component, field),
                };
                if op.is_some() {
                    ty = self.number(ty, field.pos);
                }
                self.expect(value, ty);
            }
            StmtKind::If {
                condition,
                then,
                otherwise,
            } => {
                self.expect(condition, Some(FieldType::Bool));
                self.block(then);
                self.block(otherwise);
            }
            StmtKind::Emit {
                event, fields, to, ..
            } => {
                let known = self.known_event(event);
                self.assigned_fields(fields, |c, name| {
                    known.then(|| c.event_field(event, name)).flatten()
                });
                if let Some(to) = to {
                    self.expect(to, Some(FieldType::Entity));
                }
            }
            StmtKind::Add(init) => self.init(init),
            StmtKind::Spawn(components) => {
                let mut seen = BTreeSet::new();
                for init in components {
                    let name = &init.component;
                    if !seen.insert(&name.text) {
                        self.error(name.pos, format!("duplicate component '{}'", name.text));
                    }
                    self.init(init);
                }
            }
            StmtKind::Remove(name) => self.known_component(name),
            StmtKind::Despawn => {}
            StmtKind::Wait(seconds) => {
                self.may_wait(stmt.pos);
                self.expect(seconds, Some(FieldType::Float));
            }
            StmtKind::WaitUntil(condition) => {
                self.may_wait(stmt.pos);
                self.expect(condition, Some(FieldType::Bool));
            }
            StmtKind::While { condition, body } => {
                self.fiber_only(stmt.pos, "while");
                self.expect(condition, Some(FieldType::Bool));
                self.block(body);
            }
            StmtKind::With {
                target,
                name,
                with,
                without,
                then,
                otherwise,
            } => {
                self.expect(target, Some(FieldType::Entity));
                self.filter(with, without);
                self.bound_block(name, with, then);
                self.block(otherwise);
            }
            StmtKind::Each {
                name,
                with,
                without,
                near,
                body,
            } => {
                self.filter(with, without);
                if let Some(near) = near {
                    self.near(near, name, with);
                }
                self.bound_block(name, with, body);
            }
            StmtKind::Nearest {
                name,
                with,
                without,
                near,
                then,
                otherwise,
            } => {
                self.filter(with, without);
                self.near(near, name, with);
                self.bound_block(name, with, then);
                self.block(otherwise);
            }
        }
    }

    /// Checks how the distance to `name`, which has the components `with`, is
    /// measured.
    fn near(&mut self, near: &Near, name: &Name, with: &[Name]) {
        if let Some((component, _)) = near.fields.get(MAX_DIMENSIONS) {
            let message = format!("expected at most {MAX_DIMENSIONS} fields after 'by'");
            self.error(component.pos, message);
        }
        for (component, field) in &near.fields {
            let ty = self.component_field(component, field);
            let known = self.with.contains(&component.text.as_str());
            if known && !self.is_listed(component, name, with) {
                continue;
            }
            if let Some(ty) = ty.filter(|ty| *ty != FieldType::Float) {
                self.error(field.pos, format!("expected Float, found {ty:?}"));
            }
        }
        if let Some(radius) = &near.radius {
            self.expect(radius, Some(FieldType::Float));
        }
    }

    /// Whether the entity bound to `name` is certain to have the component.
    fn is_listed(&mut self, component: &Name, name: &Name, with: &[Name]) -> bool {
        let listed = with.iter().any(|n| n.text == component.text);
        if !listed {
            let (component, pos) = (&component.text, component.pos);
            let message = format!("'{component}' is not in the 'for' list of '{}'", name.text);
            self.error(pos, message);
        }
        listed
    }

    fn init(&mut self, init: &Init) {
        self.known_component(&init.component);
        self.assigned_fields(&init.fields, |c, name| c.field_type(&init.component, name));
    }

    /// Checks `{ name = value, ... }`; `ty` finds the type of a field.
    fn assigned_fields(
        &mut self,
        fields: &[(Name, Expr)],
        ty: impl Fn(&mut Self, &Name) -> Option<FieldType>,
    ) {
        let mut seen = BTreeSet::new();
        for (name, value) in fields {
            if !seen.insert(&name.text) {
                self.error(name.pos, format!("duplicate field '{}'", name.text));
            }
            let ty = ty(self, name);
            self.expect(value, ty);
        }
    }

    fn fiber_only(&mut self, pos: Pos, word: &str) {
        if !self.in_fiber {
            self.error(pos, format!("'{word}' is only available in fibers"));
        }
    }

    /// A bound entity could die or change during a wait.
    fn may_wait(&mut self, pos: Pos) {
        self.fiber_only(pos, "wait");
        if self.in_fiber && self.locals.iter().any(|l| l.bound.is_some()) {
            let message = "'wait' is not available inside 'with', 'each' or 'nearest'";
            self.error(pos, message.into());
        }
    }

    fn event_field(&mut self, event: &Name, field: &Name) -> Option<FieldType> {
        let ty = self.events.get(event.text.as_str())?.get(&field.text);
        if ty.is_none() {
            let message = format!("event '{}' has no field '{}'", event.text, field.text);
            self.error(field.pos, message);
            return None;
        }
        ty.copied()
    }

    fn component_field(&mut self, component: &Name, field: &Name) -> Option<FieldType> {
        let name = component.text.as_str();
        if !self.with.contains(&name) {
            let message = if self.local(name).is_some_and(|l| l.bound.is_some()) {
                format!("expected a field after '{name}.{}'", field.text)
            } else {
                format!("'{name}' is not in this rule's 'for' list")
            };
            self.error(component.pos, message);
            return None;
        }
        self.field_type(component, field)
    }

    fn bound_field(&mut self, on: &Name, component: &Name, field: &Name) -> Option<FieldType> {
        let name = &on.text;
        let Some(local) = self.local(name) else {
            self.error(on.pos, format!("unknown name '{name}'"));
            return None;
        };
        let Some(with) = local.bound else {
            self.error(
                on.pos,
                format!("'{name}' is not bound by 'with', 'each' or 'nearest'"),
            );
            return None;
        };
        if !self.is_listed(component, on, with) {
            return None;
        }
        self.field_type(component, field)
    }

    /// Reports a missing field. `None` without a report if the component is
    /// unknown, which has been reported already.
    fn field_type(&mut self, component: &Name, field: &Name) -> Option<FieldType> {
        let name = component.text.as_str();
        let declared = self.components.get(name);
        let fields = declared.or_else(|| self.known.get(name))?;
        let ty = fields.get(&field.text).copied();
        if ty.is_none() {
            let message = format!("component '{name}' has no field '{}'", field.text);
            self.error(field.pos, message);
        }
        ty
    }

    /// Checks `e` and that its type is `want`, if that is known.
    fn expect(&mut self, e: &Expr, want: Option<FieldType>) {
        if let (Some(found), Some(want)) = (self.infer(e), want) {
            self.compare(e, found, want);
        }
    }

    fn compare(&mut self, e: &Expr, found: FieldType, want: FieldType) {
        if found == want {
            return;
        }
        let hint = match (&e.kind, found, want) {
            (ExprKind::Literal(Value::Int(v)), _, FieldType::Float) => format!("; write {v}.0"),
            (ExprKind::Random(..), FieldType::Int, FieldType::Float) => {
                "; use bounds like 0.0 and 1.0".into()
            }
            (_, FieldType::Int, FieldType::Float) => "; use float(...)".into(),
            (_, FieldType::Float, FieldType::Int) => "; use int(...)".into(),
            _ => String::new(),
        };
        self.error(e.pos, format!("expected {want:?}, found {found:?}{hint}"));
    }

    /// Reports `ty` unless it is a number; passes numbers through.
    fn number(&mut self, ty: Option<FieldType>, pos: Pos) -> Option<FieldType> {
        let ty = ty?;
        if matches!(ty, FieldType::Int | FieldType::Float) {
            return Some(ty);
        }
        self.error(pos, format!("expected a number, found {ty:?}"));
        None
    }

    /// The type of `e`, or `None` after reporting why it has none.
    fn infer(&mut self, e: &Expr) -> Option<FieldType> {
        let effort = &mut self.effort;
        effort.steps += 1;
        effort.depth += 1;
        effort.deepest = effort.deepest.max(effort.depth);
        let ty = self.infer_kind(e);
        self.effort.depth -= 1;
        ty
    }

    fn infer_kind(&mut self, e: &Expr) -> Option<FieldType> {
        use ExprKind::{BoundField, Dt, EventField, Field, Has, SelfEntity};

        if self.function.is_some()
            && matches!(
                e.kind,
                Dt | SelfEntity | Field { .. } | BoundField { .. } | EventField(_) | Has(_)
            )
        {
            let message = "a function only knows its parameters; pass the value to it";
            self.error(e.pos, message.into());
            return None;
        }
        match &e.kind {
            ExprKind::Literal(v) => Some(v.ty()),
            ExprKind::Dt => Some(FieldType::Float),
            ExprKind::SelfEntity => Some(FieldType::Entity),
            ExprKind::Local(name) => {
                if let Some(local) = self.local(name) {
                    return local.ty;
                }
                self.error(e.pos, format!("unknown name '{name}'"));
                None
            }
            ExprKind::Field { component, field } => self.component_field(component, field),
            ExprKind::BoundField {
                name,
                component,
                field,
            } => self.bound_field(name, component, field),
            ExprKind::EventField(field) => match self.event {
                Some(event) => self.event_field(event, field),
                None => {
                    let message = "'event' is only available in 'on' rules";
                    self.error(e.pos, message.into());
                    None
                }
            },
            ExprKind::Has(name) => {
                self.known_component(name);
                Some(FieldType::Bool)
            }
            ExprKind::Convert(to, value) => {
                let from = match to {
                    FieldType::Int => FieldType::Float,
                    _ => FieldType::Int,
                };
                if let Some(found) = self.infer(value).filter(|found| *found != from) {
                    self.error(value.pos, format!("expected {from:?}, found {found:?}"));
                }
                Some(*to)
            }
            ExprKind::Call(name, args) => self.call(name, args),
            ExprKind::Random(low, high) => {
                let ty = self.infer(low);
                let ty = self.number(ty, low.pos);
                self.right_operand(low, ty, high)
            }
            ExprKind::Unary(UnaryOp::Not, value) => {
                self.expect(value, Some(FieldType::Bool));
                Some(FieldType::Bool)
            }
            ExprKind::Unary(UnaryOp::Sqrt, value) => {
                self.expect(value, Some(FieldType::Float));
                Some(FieldType::Float)
            }
            ExprKind::Unary(UnaryOp::Neg, value) => {
                let ty = self.infer(value);
                self.number(ty, value.pos)
            }
            ExprKind::Binary(op, left, right) => self.binary(*op, left, right),
        }
    }

    fn call(&mut self, name: &Name, args: &[Expr]) -> Option<FieldType> {
        let signature = match self.functions.get(name.text.as_str()) {
            Some(Some(signature)) => signature.clone(),
            missing => {
                let name_text = &name.text;
                let message = if missing.is_none() {
                    format!("unknown function '{name_text}'")
                } else if self.function == Some(name_text) {
                    "a function cannot call itself".into()
                } else {
                    format!(
                        "'{name_text}' is declared further down; a function can only call those above it"
                    )
                };
                self.error(name.pos, message);
                for arg in args {
                    self.infer(arg);
                }
                return None;
            }
        };
        let (want, found) = (signature.params.len(), args.len());
        if want != found {
            let values = if want == 1 { "value" } else { "values" };
            let message = format!("'{}' takes {want} {values}, found {found}", name.text);
            self.error(name.pos, message);
        }
        for (i, arg) in args.iter().enumerate() {
            self.expect(arg, signature.params.get(i).copied());
        }
        let effort = &mut self.effort;
        if signature.failed {
            // Its callers are too much as well, but one error is enough.
            effort.failed = true;
            return signature.result;
        }
        effort.steps = effort.steps.saturating_add(signature.steps);
        effort.calls = effort.calls.saturating_add(signature.steps);
        let depth = effort.depth + signature.depth;
        effort.deepest = effort.deepest.max(depth);
        if depth > MAX_DEPTH && !effort.failed {
            effort.failed = true;
            self.error(name.pos, "nesting is too deep".into());
        } else if effort.calls > MAX_STEPS && !effort.failed {
            effort.failed = true;
            self.error(name.pos, "this calls too many functions".into());
        }
        signature.result
    }

    fn binary(&mut self, op: BinaryOp, left: &Expr, right: &Expr) -> Option<FieldType> {
        use BinaryOp::*;
        match op {
            Or | And => {
                self.expect(left, Some(FieldType::Bool));
                self.expect(right, Some(FieldType::Bool));
                Some(FieldType::Bool)
            }
            Eq | Ne => {
                let ty = self.infer(left);
                self.right_operand(left, ty, right);
                Some(FieldType::Bool)
            }
            Lt | Le | Gt | Ge | Add | Sub | Mul | Div | Rem => {
                let ty = self.infer(left);
                let ty = self.number(ty, left.pos);
                let ty = self.right_operand(left, ty, right);
                if matches!(op, Lt | Le | Gt | Ge) {
                    Some(FieldType::Bool)
                } else {
                    ty
                }
            }
        }
    }

    /// Checks `right` against the type of `left` and returns their common type.
    /// Next to a `Float`, an `Int` literal is what needs fixing, on either side.
    fn right_operand(
        &mut self,
        left: &Expr,
        ty: Option<FieldType>,
        right: &Expr,
    ) -> Option<FieldType> {
        let (Some(found), Some(want)) = (self.infer(right), ty) else {
            return ty;
        };
        let is_int_literal = matches!(left.kind, ExprKind::Literal(Value::Int(_)));
        if is_int_literal && found == FieldType::Float {
            self.compare(left, want, found);
            return Some(found);
        }
        self.compare(right, found, want);
        ty
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;
    use engine_core::FieldDef;

    fn errors(src: &str) -> Vec<String> {
        let mut registry = Registry::default();
        let host = Schema {
            name: "Host".into(),
            fields: vec![FieldDef {
                name: "hp".into(),
                default: Value::Int(1),
            }],
        };
        registry.register_dynamic(host).unwrap();
        let script = parse(src).unwrap();
        let errors = check(&script, &registered(&registry));
        errors.iter().map(ToString::to_string).collect()
    }

    const DECLS: &str = "component P { x = 0.0, n = 0 } component D {} event hit { amount = 1 }\n";

    #[test]
    fn valid_scripts_have_no_errors() {
        for body in [
        "rule r for P, Host without D { let a = P.x * 2.0 P.x = a + dt Host.hp -= 1 }",
        "rule r for P { if has D and not (P.n % 2 == 0) { P.x = float(P.n) } }",
        "rule r for P { if true { let a = 1 } else { let a = 2 } let a = 3 }",
        "on hit for P { P.n += event.amount emit hit { amount = 2 } broadcast hit add D despawn }",
        "on hit for P {} on hit for P {}",
    ] {
        assert_eq!(errors(&format!("{DECLS}{body}")), [""; 0], "{body}");
    }
    }

    #[test]
    fn invalid_scripts_report_messages() {
        for (body, want) in [
            (
                "rule r for P { P.x = 1 }",
                "2:22: expected Float, found Int; write 1.0",
            ),
            (
                "rule r for P { P.x *= 2 }",
                "2:23: expected Float, found Int; write 2.0",
            ),
            (
                "rule r for P { P.x = P.n }",
                "2:22: expected Float, found Int; use float(...)",
            ),
            (
                "rule r for P { P.n = P.x }",
                "2:22: expected Int, found Float; use int(...)",
            ),
            (
                "rule r for P { P.x = P.x * P.n }",
                "2:28: expected Float, found Int; use float(...)",
            ),
            (
                "rule r for P { if P.n { } }",
                "2:19: expected Bool, found Int",
            ),
            (
                "rule r for P { P.y = 1 }",
                "2:18: component 'P' has no field 'y'",
            ),
            (
                "rule r for P { D.x = 1 }",
                "2:16: 'D' is not in this rule's 'for' list",
            ),
            ("rule r for Nope { }", "2:12: unknown component 'Nope'"),
            (
                "rule r for P without P { }",
                "2:22: 'P' is both required and excluded",
            ),
            ("rule r for P { emit nope }", "2:21: unknown event 'nope'"),
            (
                "rule r for P { emit hit { x = 1 } }",
                "2:27: event 'hit' has no field 'x'",
            ),
            (
                "rule r for P { emit hit { amount = 1, amount = 2 } }",
                "2:39: duplicate field 'amount'",
            ),
            (
                "rule r for P { P.n = event.amount }",
                "2:22: 'event' is only available in 'on' rules",
            ),
            ("rule r for P { P.n = a }", "2:22: unknown name 'a'"),
            (
                "rule r for P { let a = 1 let a = 2 }",
                "2:30: 'a' is already defined",
            ),
            (
                "rule r for P { if true { let a = 1 } P.n = a }",
                "2:44: unknown name 'a'",
            ),
            (
                "rule r for P { } rule r for P { }",
                "2:23: duplicate rule 'r'",
            ),
            ("component P { }", "2:11: duplicate component 'P'"),
            ("component Host { }", "2:11: duplicate component 'Host'"),
            ("component Q { a = 1, a = 2 }", "2:22: duplicate field 'a'"),
            ("event hit { }", "2:7: duplicate event 'hit'"),
        ] {
            assert_eq!(errors(&format!("{DECLS}{body}")), [want], "{body}");
        }
    }

    #[test]
    fn int_literal_adapts_its_hint_to_a_float_on_the_right() {
        for (body, want) in [
            (
                "if 0 < P.x { }",
                "2:19: expected Float, found Int; write 0.0",
            ),
            (
                "P.x = 2 * P.x",
                "2:22: expected Float, found Int; write 2.0",
            ),
            ("P.x = 1 + dt", "2:22: expected Float, found Int; write 1.0"),
            (
                "if -1 == P.x { }",
                "2:19: expected Float, found Int; write -1.0",
            ),
        ] {
            let src = format!("{DECLS}rule r for P {{ {body} }}");
            assert_eq!(errors(&src), [want], "{body}");
        }
    }

    #[test]
    fn shared_behavior_filter_is_reported_once() {
        let src = "behavior B { } for Nope { rule a { } rule b { } }";
        assert_eq!(errors(src), ["1:20: unknown component 'Nope'"]);
        let src = "behavior B { } for Nope { }";
        assert_eq!(errors(src), ["1:20: unknown component 'Nope'"]);
    }

    #[test]
    fn all_errors_are_reported_in_order() {
        let e = errors(&format!("{DECLS}rule r for P {{ P.x = 1 P.n = b + 1 }}"));
        assert_eq!(
            e,
            [
                "2:22: expected Float, found Int; write 1.0",
                "2:30: unknown name 'b'"
            ]
        );
    }

    #[test]
    fn fiber_statements_are_checked() {
        for (body, want) in [
            (
                "rule r for P { wait 1.0 }",
                "2:16: 'wait' is only available in fibers",
            ),
            (
                "on hit for P { wait until true }",
                "2:16: 'wait' is only available in fibers",
            ),
            (
                "rule r for P { while true { } }",
                "2:16: 'while' is only available in fibers",
            ),
            (
                "fiber f for P { wait 1 }",
                "2:22: expected Float, found Int; write 1.0",
            ),
            (
                "fiber f for P { wait until P.n }",
                "2:28: expected Bool, found Int",
            ),
            (
                "fiber f for P { while P.n { } }",
                "2:23: expected Bool, found Int",
            ),
            (
                "fiber f for P { P.n = event.amount }",
                "2:23: 'event' is only available in 'on' rules",
            ),
            (
                "fiber f for P { while true { let a = 1 } P.n = a }",
                "2:48: unknown name 'a'",
            ),
            (
                "rule r for P { } fiber r for P { }",
                "2:24: duplicate fiber 'r'",
            ),
            (
                "fiber r for P { } rule r for P { }",
                "2:24: duplicate rule 'r'",
            ),
        ] {
            assert_eq!(errors(&format!("{DECLS}{body}")), [want], "{body}");
        }
        let valid = "fiber f for P without D { let a = 1.0 while P.n < 3 { wait a * 2.0 wait until has D } }";
        assert_eq!(errors(&format!("{DECLS}{valid}")), [""; 0]);
    }

    #[test]
    fn component_inits_are_checked() {
        for (body, want) in [
            (
                "rule r for P { spawn { Nope } }",
                "2:24: unknown component 'Nope'",
            ),
            (
                "rule r for P { spawn { P, P } }",
                "2:27: duplicate component 'P'",
            ),
            (
                "rule r for P { spawn { P { y = 1 } } }",
                "2:28: component 'P' has no field 'y'",
            ),
            (
                "rule r for P { add P { x = 1 } }",
                "2:28: expected Float, found Int; write 1.0",
            ),
            (
                "rule r for P { add P { n = 1, n = 2 } }",
                "2:31: duplicate field 'n'",
            ),
        ] {
            assert_eq!(errors(&format!("{DECLS}{body}")), [want], "{body}");
        }
        let valid = "rule r for P { spawn { P { x = P.x }, D, } add Host { hp = P.n } add D }";
        assert_eq!(errors(&format!("{DECLS}{valid}")), [""; 0]);
    }

    const REFS: &str =
        "component P { x = 0.0, t = none } component D {} event hit { amount = 1, by = none }\n";

    #[test]
    fn entity_values_are_checked() {
        for (body, want) in [
            (
                "rule r for P { P.t = 1 }",
                "2:22: expected Entity, found Int",
            ),
            (
                "rule r for P { P.x = self }",
                "2:22: expected Float, found Entity",
            ),
            (
                "rule r for P { if self < P.t { } }",
                "2:19: expected a number, found Entity",
            ),
            (
                "rule r for P { emit hit to 1 }",
                "2:28: expected Entity, found Int",
            ),
        ] {
            assert_eq!(errors(&format!("{REFS}{body}")), [want], "{body}");
        }
        let valid = "rule r for P { let me = self if P.t != none and P.t != me { P.t = none }
        emit hit { by = self } to P.t emit hit to me spawn { P { t = self } } }";
        assert_eq!(errors(&format!("{REFS}{valid}")), [""; 0]);
    }

    #[test]
    fn with_blocks_are_checked() {
        for (body, want) in [
            (
                "rule r for P { with 1 as t for P { } }",
                "2:21: expected Entity, found Int",
            ),
            (
                "rule r for P { with P.t as t for Nope { } }",
                "2:34: unknown component 'Nope'",
            ),
            (
                "rule r for P { with P.t as t for P without P { } }",
                "2:44: 'P' is both required and excluded",
            ),
            (
                "rule r for P { with P.t as t for D { t.P.x = 1.0 } }",
                "2:40: 'P' is not in the 'for' list of 't'",
            ),
            (
                "rule r for P { with P.t as t for P { t.P.y = 1.0 } }",
                "2:42: component 'P' has no field 'y'",
            ),
            (
                "rule r for P { with P.t as t for P { t.P = 1.0 } }",
                "2:38: expected a field after 't.P'",
            ),
            (
                "rule r for P { let t = P.t t.P.x = 1.0 }",
                "2:28: 't' is not bound by 'with', 'each' or 'nearest'",
            ),
            (
                "rule r for P { with P.t as t for P { } else { t.P.x = 1.0 } }",
                "2:47: unknown name 't'",
            ),
            (
                "rule r for P { let t = 1 with P.t as t for P { } }",
                "2:38: 't' is already defined",
            ),
            (
                "fiber f for P { with P.t as t for P { wait 1.0 } }",
                "2:39: 'wait' is not available inside 'with', 'each' or 'nearest'",
            ),
        ] {
            assert_eq!(errors(&format!("{REFS}{body}")), [want], "{body}");
        }
        let valid = "fiber f for P { with P.t as t for P without D { t.P.x += P.x P.t = t } else { wait 1.0 } }";
        assert_eq!(errors(&format!("{REFS}{valid}")), [""; 0]);
    }

    #[test]
    fn each_blocks_are_checked() {
        for (body, want) in [
            (
                "rule r for P { each e for Nope { } }",
                "2:27: unknown component 'Nope'",
            ),
            (
                "rule r for P { each e for D { P.x = e.P.x } }",
                "2:39: 'P' is not in the 'for' list of 'e'",
            ),
            (
                "rule r for P { each e for D { } P.t = e }",
                "2:39: unknown name 'e'",
            ),
            (
                "fiber f for P { each e for D { wait until true } }",
                "2:32: 'wait' is not available inside 'with', 'each' or 'nearest'",
            ),
        ] {
            assert_eq!(errors(&format!("{REFS}{body}")), [want], "{body}");
        }
        let valid = "rule r for P { each e for P without D { each f for P { if e != f { e.P.x = f.P.x } } } }";
        assert_eq!(errors(&format!("{REFS}{valid}")), [""; 0]);
    }

    #[test]
    fn searches_by_distance_are_checked() {
        const DECLS: &str = "component P { x = 0.0, y = 0.0, n = 0 } component D { x = 0.0 }\n";
        for (body, want) in [
            (
                "each e for P by P.x, P.y, P.x, P.y within 1.0 { }",
                "2:47: expected at most 3 fields after 'by'",
            ),
            (
                "each e for P by P.n within 1.0 { }",
                "2:34: expected Float, found Int",
            ),
            (
                "each e for D by P.x within 1.0 { }",
                "2:32: 'P' is not in the 'for' list of 'e'",
            ),
            (
                "each e for D by D.x within 1.0 { }",
                "2:32: 'D' is not in this rule's 'for' list",
            ),
            (
                "each e for P by P.z within 1.0 { }",
                "2:34: component 'P' has no field 'z'",
            ),
            (
                "each e for P by P.x within 5 { }",
                "2:43: expected Float, found Int; write 5.0",
            ),
            (
                "nearest e for P by P.x within e.P.x { }",
                "2:46: unknown name 'e'",
            ),
            (
                "nearest e for Nope by P.x { }",
                "2:30: unknown component 'Nope'",
            ),
            (
                "nearest e for P by P.x { } else { P.x = e.P.x }",
                "2:56: unknown name 'e'",
            ),
        ] {
            let found = errors(&format!("{DECLS}rule r for P {{ {body} }}"));
            assert_eq!(found[0], want, "{body}");
            assert!(found.len() == 1 || body.contains("Nope"), "{found:?}");
        }
        let waiting = "fiber f for P { nearest e for P by P.x { wait 1.0 } else { wait 1.0 } }";
        let want = "2:42: 'wait' is not available inside 'with', 'each' or 'nearest'";
        assert_eq!(errors(&format!("{DECLS}{waiting}")), [want]);
        let valid = "component Q { within = 1, by = 2, nearest = 3 }
            event hit { by = none }
            on hit for P, D, Q {
                let range = 2.0
                each e for P, D by P.x, P.y, D.x within range + P.y { e.P.x = 1.0 }
                nearest e for P without Q by P.y within range { P.x = e.P.x } else { Q.by = 1 }
                nearest e for D by D.x { if event.by == e { Q.within = Q.nearest } }
            }";
        assert_eq!(errors(&format!("{DECLS}{valid}")), [""; 0]);
    }
}
