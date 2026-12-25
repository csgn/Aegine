use engine_core::{FieldType, Value};

use crate::diagnostic::Pos;
use crate::lexer::TokenKind;

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Name {
    pub(crate) text: String,
    pub(crate) pos: Pos,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Expr {
    pub(crate) kind: ExprKind,
    pub(crate) pos: Pos,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) enum ExprKind {
    Literal(Value),
    Dt,
    Local(String),
    /// The entity the body runs for.
    SelfEntity,
    Field {
        component: Name,
        field: Name,
    },
    /// A field of the entity that a `with` or `each` calls `name`.
    BoundField {
        name: Name,
        component: Name,
        field: Name,
    },
    EventField(Name),
    Has(Name),
    /// The target type is `Int` or `Float`.
    Convert(FieldType, Box<Expr>),
    /// A random number between two others.
    Random(Box<Expr>, Box<Expr>),
    /// The value of a function.
    Call(Name, Vec<Expr>),
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum UnaryOp {
    Neg,
    Not,
    Sqrt,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum BinaryOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Stmt {
    pub(crate) kind: StmtKind,
    pub(crate) pos: Pos,
}
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum StmtKind {
    Let {
        name: Name,
        value: Expr,
    },
    Assign {
        /// The name of a bound entity; `None` is the one the body runs for.
        on: Option<Name>,
        component: Name,
        field: Name,
        op: Option<BinaryOp>,
        value: Expr,
    },
    If {
        condition: Expr,
        then: Vec<Stmt>,
        otherwise: Vec<Stmt>,
    },
    Emit {
        event: Name,
        fields: Vec<(Name, Expr)>,
        broadcast: bool,
        /// The entity that receives it instead of the one the body runs for.
        to: Option<Expr>,
    },
    Add(Init),
    Spawn(Vec<Init>),
    Remove(Name),
    Despawn,
    Wait(Expr),
    WaitUntil(Expr),
    While {
        condition: Expr,
        body: Vec<Stmt>,
    },
    /// Runs `then` with `name` bound to the target if that matches the filter.
    With {
        target: Expr,
        name: Name,
        with: Vec<Name>,
        without: Vec<Name>,
        then: Vec<Stmt>,
        otherwise: Vec<Stmt>,
    },
    /// Runs `then` with `name` bound to the nearest match.
    Nearest {
        name: Name,
        with: Vec<Name>,
        without: Vec<Name>,
        near: Near,
        then: Vec<Stmt>,
        otherwise: Vec<Stmt>,
    },
    /// Runs `body` with `name` bound to each match in turn.
    Each {
        name: Name,
        with: Vec<Name>,
        without: Vec<Name>,
        /// Limits the matches to those within the radius.
        near: Option<Near>,
        body: Vec<Stmt>,
    },
}

/// How to measure the distance from the entity the body runs for to another.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Near {
    /// The coordinates: components and their fields, which both entities have.
    pub(crate) fields: Vec<(Name, Name)>,
    pub(crate) radius: Option<Expr>,
}

/// A component to add and the fields that differ from its defaults.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Init {
    pub(crate) component: Name,
    pub(crate) fields: Vec<(Name, Expr)>,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Declaration {
    pub(crate) name: Name,
    pub(crate) fields: Vec<(Name, Value)>,
}
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Trigger {
    Frame,
    Event(Name),
    /// The body starts when an entity begins to match and may wait.
    Fiber,
    /// Runs when an entity no longer matches.
    End,
}
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Rule {
    /// Also the system name; for a handler it is `on <event>`.
    pub(crate) name: Name,
    pub(crate) trigger: Trigger,
    pub(crate) with: Vec<Name>,
    pub(crate) without: Vec<Name>,
    pub(crate) body: Vec<Stmt>,
    /// The source without blanks and comments, to tell if a rule was edited.
    pub(crate) tokens: Vec<TokenKind>,
}
/// A calculation with a name.
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Function {
    pub(crate) name: Name,
    pub(crate) params: Vec<(Name, FieldType)>,
    pub(crate) body: Vec<Step>,
}
/// A part of a function. The last one of each block is `Return`.
#[derive(Clone, PartialEq, Debug)]
pub(crate) enum Step {
    Let(Name, Expr),
    /// What comes after it is also its `else` block, because the block always
    /// returns.
    If(Expr, Vec<Step>),
    Return(Expr),
}
#[derive(Clone, PartialEq, Debug)]
pub(crate) struct Script {
    pub(crate) functions: Vec<Function>,
    /// Components in the `for` lists of behaviors, which may have no rules.
    pub(crate) required: Vec<Name>,
    pub(crate) components: Vec<Declaration>,
    pub(crate) events: Vec<Declaration>,
    pub(crate) rules: Vec<Rule>,
}
