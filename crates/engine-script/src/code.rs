use crate::ast::{Expr, Name, Stmt, StmtKind};
use crate::diagnostic::Pos;

/// One step of a rule body. A flat list can stop at any step and go on later.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Op {
    /// Any statement without a body of its own.
    Do(Stmt),
    /// Continues at the index if the condition is false.
    JumpIfNot(Expr, usize),
    Jump(usize),
    /// Ends a block: keeps only the first n locals.
    KeepLocals(usize),
    /// Starts a `with` block: adds the target as a local if it matches the
    /// filter, or else continues at `otherwise`.
    Bind {
        target: Expr,
        name: String,
        with: Vec<Name>,
        without: Vec<Name>,
        otherwise: usize,
    },
    /// Starts a loop over the entities that match.
    EachStart {
        with: Vec<Name>,
        without: Vec<Name>,
        pos: Pos,
    },
    /// Adds the loop's next entity as a local, or ends the loop and continues
    /// at `end`.
    EachNext {
        name: String,
        end: usize,
        pos: Pos,
    },
    /// Stops for a number of seconds.
    Wait(Expr),
    /// Stops until the condition is true.
    WaitUntil(Expr),
}

impl Op {
    /// Where the op comes from, if it stands for something in the source.
    pub(crate) fn pos(&self) -> Option<Pos> {
        match self {
            Op::Do(stmt) => Some(stmt.pos),
            Op::JumpIfNot(e, _) | Op::Wait(e) | Op::WaitUntil(e) => Some(e.pos),
            Op::Bind { target, .. } => Some(target.pos),
            Op::EachStart { pos, .. } | Op::EachNext { pos, .. } => Some(*pos),
            Op::Jump(_) | Op::KeepLocals(_) => None,
        }
    }

    /// How many steps the op counts as: one, plus its expressions.
    pub(crate) fn cost(&self) -> usize {
        let fields = |fields: &[(Name, Expr)]| fields.iter().map(|(_, e)| e.cost()).sum::<usize>();
        1 + match self {
            Op::JumpIfNot(e, _) | Op::Wait(e) | Op::WaitUntil(e) => e.cost(),
            Op::Bind {
                target,
                with,
                without,
                ..
            } => target.cost() + with.len() + without.len(),
            Op::EachStart { .. } | Op::EachNext { .. } | Op::Jump(_) | Op::KeepLocals(_) => 0,
            Op::Do(stmt) => match &stmt.kind {
                StmtKind::Let { value, .. } | StmtKind::Assign { value, .. } => value.cost(),
                StmtKind::Emit { fields: f, to, .. } => {
                    fields(f) + to.as_ref().map_or(0, Expr::cost)
                }
                StmtKind::Add(init) => fields(&init.fields),
                StmtKind::Spawn(components) => {
                    components.iter().map(|init| 1 + fields(&init.fields)).sum()
                }
                _ => 0,
            },
        }
    }
}

pub(crate) fn lower(body: &[Stmt]) -> Vec<Op> {
    let mut lowering = Lowering {
        ops: Vec::new(),
        locals: 0,
    };
    // The locals of the outermost block end with the run itself.
    for stmt in body {
        lowering.stmt(stmt);
    }
    lowering.ops
}

struct Lowering {
    ops: Vec<Op>,
    /// How many locals are visible at this point.
    locals: usize,
}

impl Lowering {
    fn block(&mut self, body: &[Stmt]) {
        let outer = self.locals;
        for stmt in body {
            self.stmt(stmt);
        }
        if self.locals > outer {
            self.ops.push(Op::KeepLocals(outer));
            self.locals = outer;
        }
    }

    /// Lowers a block that begins with one local added by the op before it.
    fn bound_block(&mut self, body: &[Stmt]) {
        let outer = self.locals;
        self.locals += 1;
        for stmt in body {
            self.stmt(stmt);
        }
        self.ops.push(Op::KeepLocals(outer));
        self.locals = outer;
    }

    /// Lowers the `else` block, if any, of the branch at `from`.
    fn otherwise(&mut self, from: usize, body: &[Stmt]) {
        if body.is_empty() {
            self.land(from);
            return;
        }
        let skip = self.ops.len();
        self.ops.push(Op::Jump(0));
        self.land(from);
        self.block(body);
        self.land(skip);
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::If {
                condition,
                then,
                otherwise,
            } => {
                let branch = self.jump_if_not(condition);
                self.block(then);
                self.otherwise(branch, otherwise);
            }
            StmtKind::With {
                target,
                name,
                with,
                without,
                then,
                otherwise,
            } => {
                let branch = self.ops.len();
                self.ops.push(Op::Bind {
                    target: target.clone(),
                    name: name.text.clone(),
                    with: with.clone(),
                    without: without.clone(),
                    otherwise: 0,
                });
                self.bound_block(then);
                self.otherwise(branch, otherwise);
            }
            StmtKind::While { condition, body } => {
                let start = self.jump_if_not(condition);
                self.block(body);
                self.ops.push(Op::Jump(start));
                self.land(start);
            }
            StmtKind::Each {
                name,
                with,
                without,
                body,
            } => {
                let pos = stmt.pos;
                self.ops.push(Op::EachStart {
                    with: with.clone(),
                    without: without.clone(),
                    pos,
                });
                let next = self.ops.len();
                self.ops.push(Op::EachNext {
                    name: name.text.clone(),
                    end: 0,
                    pos,
                });
                self.bound_block(body);
                self.ops.push(Op::Jump(next));
                self.land(next);
            }
            StmtKind::Wait(seconds) => self.ops.push(Op::Wait(seconds.clone())),
            StmtKind::WaitUntil(condition) => self.ops.push(Op::WaitUntil(condition.clone())),
            _ => {
                if matches!(stmt.kind, StmtKind::Let { .. }) {
                    self.locals += 1;
                }
                self.ops.push(Op::Do(stmt.clone()));
            }
        }
    }

    /// Adds a branch whose target `land` sets later. Returns its index.
    fn jump_if_not(&mut self, condition: &Expr) -> usize {
        self.ops.push(Op::JumpIfNot(condition.clone(), 0));
        self.ops.len() - 1
    }

    /// Makes the jump at `from` go to the next op.
    fn land(&mut self, from: usize) {
        let here = self.ops.len();
        match &mut self.ops[from] {
            Op::JumpIfNot(_, to)
            | Op::Jump(to)
            | Op::Bind { otherwise: to, .. }
            | Op::EachNext { end: to, .. } => *to = here,
            other => unreachable!("{other:?} does not jump"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse;

    /// One word per op of the first rule's body.
    fn list(src: &str) -> Vec<String> {
        let script = parse(src).unwrap();
        let ops = lower(&script.rules[0].body);
        ops.iter()
            .map(|op| match op {
                Op::Do(stmt) => match &stmt.kind {
                    StmtKind::Let { .. } => "let".into(),
                    StmtKind::Assign { .. } => "assign".into(),
                    StmtKind::Emit { .. } => "emit".into(),
                    StmtKind::Add(_) => "add".into(),
                    StmtKind::Remove(_) => "remove".into(),
                    StmtKind::Despawn => "despawn".into(),
                    other => panic!("{other:?}"),
                },
                Op::JumpIfNot(_, to) => format!("unless -> {to}"),
                Op::Bind { otherwise, .. } => format!("bind -> {otherwise}"),
                Op::EachStart { .. } => "each".into(),
                Op::EachNext { end, .. } => format!("next -> {end}"),
                Op::Jump(to) => format!("goto {to}"),
                Op::KeepLocals(n) => format!("keep {n}"),
                Op::Wait(_) => "wait".into(),
                Op::WaitUntil(_) => "until".into(),
            })
            .collect()
    }

    #[test]
    fn lowers_branches_to_jumps() {
        assert_eq!(
            list(
                "rule r for A { let a = true if a { let b = 1 despawn } else { remove A } add A }"
            ),
            [
                "let",
                "unless -> 6",
                "let",
                "despawn",
                "keep 1",
                "goto 7",
                "remove",
                "add"
            ]
        );
        assert_eq!(
            list("rule r for A { if true { despawn } add A }"),
            ["unless -> 2", "despawn", "add"]
        );
    }

    #[test]
    fn lowers_loops_and_waits() {
        assert_eq!(
            list("fiber f for A { while true { let a = 1.0 wait a } wait until true }"),
            ["unless -> 5", "let", "wait", "keep 0", "goto 0", "until"]
        );
    }

    #[test]
    fn lowers_with_to_a_bind() {
        assert_eq!(
            list("rule r for A { with self as t for A { despawn } else { add A } remove A }"),
            ["bind -> 4", "despawn", "keep 0", "goto 5", "add", "remove"]
        );
    }

    #[test]
    fn lowers_each_to_a_loop() {
        assert_eq!(
            list("rule r for A { each e for A { let b = e } despawn }"),
            ["each", "next -> 5", "let", "keep 0", "goto 1", "despawn"]
        );
    }
}
