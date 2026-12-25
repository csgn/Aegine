use engine_core::{FieldType, Value};

use crate::ast::*;
use crate::diagnostic::{Diagnostic, Pos};
use crate::lexer::{lex, Token, TokenKind};

/// Limits recursion here and, through the tree depth, in every later pass.
pub(crate) const MAX_DEPTH: usize = 64;

/// Words that cannot name a component, event, rule or local.
const RESERVED: [&str; 43] = [
    "component",
    "event",
    "rule",
    "on",
    "for",
    "without",
    "let",
    "if",
    "else",
    "emit",
    "broadcast",
    "add",
    "remove",
    "despawn",
    "has",
    "dt",
    "int",
    "float",
    "and",
    "or",
    "not",
    "true",
    "false",
    "fiber",
    "behavior",
    "spawn",
    "wait",
    "until",
    "while",
    "none",
    "self",
    "with",
    "as",
    "each",
    "to",
    "end",
    "nearest",
    "by",
    "within",
    "sqrt",
    "random",
    "function",
    "return",
];

/// Binary operators, from the loosest level to the tightest.
const OPERATORS: [&[(&str, BinaryOp)]; 5] = [
    &[("or", BinaryOp::Or)],
    &[("and", BinaryOp::And)],
    &[
        ("==", BinaryOp::Eq),
        ("!=", BinaryOp::Ne),
        ("<", BinaryOp::Lt),
        ("<=", BinaryOp::Le),
        (">", BinaryOp::Gt),
        (">=", BinaryOp::Ge),
    ],
    &[("+", BinaryOp::Add), ("-", BinaryOp::Sub)],
    &[
        ("*", BinaryOp::Mul),
        ("/", BinaryOp::Div),
        ("%", BinaryOp::Rem),
    ],
];
/// `not` binds looser than this level and tighter than the one before.
const COMPARISON: usize = 2;

/// Parses a whole script, stopping at the first error.
pub(crate) fn parse(src: &str) -> Result<Script, Diagnostic> {
    Parser::new(src)?.script()
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    /// Current recursion depth of expressions and blocks.
    depth: usize,
}

/// An expression and the height of its tree.
type Measured = (Expr, usize);

impl Parser {
    fn new(src: &str) -> Result<Self, Diagnostic> {
        Ok(Parser {
            tokens: lex(src)?,
            at: 0,
            depth: 0,
        })
    }

    fn peek(&self) -> &TokenKind {
        &self.tokens[self.at].kind
    }

    fn pos(&self) -> Pos {
        self.tokens[self.at].pos
    }

    /// Steps over the current token, but never past `Eof`.
    fn advance(&mut self) {
        if self.at + 1 < self.tokens.len() {
            self.at += 1;
        }
    }

    /// Whether the current token is the symbol or word `text`.
    fn is(&self, text: &str) -> bool {
        match self.peek() {
            TokenKind::Symbol(s) => *s == text,
            TokenKind::Ident(s) => s == text,
            _ => false,
        }
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.is(text);
        if found {
            self.advance();
        }
        found
    }

    fn expect(&mut self, text: &str) -> Result<(), Diagnostic> {
        if self.eat(text) {
            Ok(())
        } else {
            Err(self.unexpected(&format!("'{text}'")))
        }
    }

    fn unexpected(&self, expected: &str) -> Diagnostic {
        let found = match self.peek() {
            TokenKind::Ident(s) => format!("'{s}'"),
            TokenKind::Symbol(s) => format!("'{s}'"),
            TokenKind::Int(v) => format!("'{v}'"),
            TokenKind::Float(v) => format!("'{v:?}'"),
            TokenKind::Str(_) => "a string".into(),
            TokenKind::Eof => "end of file".into(),
        };
        Diagnostic::new(self.pos(), format!("expected {expected}, found {found}"))
    }

    fn check_depth(&self, depth: usize) -> Result<(), Diagnostic> {
        if depth > MAX_DEPTH {
            return Err(Diagnostic::new(self.pos(), "nesting is too deep"));
        }
        Ok(())
    }

    /// Runs `parse` one level deeper.
    fn nested<T>(
        &mut self,
        parse: impl FnOnce(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<T, Diagnostic> {
        self.depth += 1;
        self.check_depth(self.depth)?;
        let result = parse(self);
        self.depth -= 1;
        result
    }

    /// A component, event, rule or local name.
    fn name(&mut self) -> Result<Name, Diagnostic> {
        match self.peek() {
            TokenKind::Ident(s) if RESERVED.contains(&s.as_str()) => Err(Diagnostic::new(
                self.pos(),
                format!("'{s}' is a reserved word"),
            )),
            _ => self.field_name(),
        }
    }

    /// Like `name`, but reserved words are allowed.
    fn field_name(&mut self) -> Result<Name, Diagnostic> {
        let TokenKind::Ident(text) = self.peek() else {
            return Err(self.unexpected("a name"));
        };
        let name = Name {
            text: text.clone(),
            pos: self.pos(),
        };
        self.advance();
        Ok(name)
    }

    fn expr(&mut self) -> Result<Expr, Diagnostic> {
        Ok(self.measured_expr()?.0)
    }

    fn measured_expr(&mut self) -> Result<Measured, Diagnostic> {
        self.nested(|p| p.binary(0))
    }

    /// Parses operators of `min_level` and tighter. One call covers all levels
    /// to keep recursion, and so stack use, low.
    fn binary(&mut self, min_level: usize) -> Result<Measured, Diagnostic> {
        let mut left = if min_level <= COMPARISON && self.is("not") {
            let pos = self.pos();
            self.advance();
            let operand = self.nested(|p| p.binary(COMPARISON))?;
            self.unary_node(UnaryOp::Not, operand, pos)?
        } else {
            self.unary()?
        };
        while let Some((level, op)) = self.operator().filter(|(level, _)| *level >= min_level) {
            let pos = self.pos();
            self.advance();
            let right = self.binary(level + 1)?;
            let height = left.1.max(right.1) + 1;
            self.check_depth(height)?;
            let kind = ExprKind::Binary(op, Box::new(left.0), Box::new(right.0));
            left = (Expr { kind, pos }, height);
            if level == COMPARISON && self.operator().is_some_and(|(l, _)| l == COMPARISON) {
                return Err(Diagnostic::new(
                    self.pos(),
                    "comparisons cannot be chained; use 'and'",
                ));
            }
        }
        Ok(left)
    }

    /// The binary operator at the current token, with its level.
    fn operator(&self) -> Option<(usize, BinaryOp)> {
        let levels = OPERATORS.iter().enumerate();
        let mut all = levels.flat_map(|(level, ops)| ops.iter().map(move |op| (level, op)));
        let (level, &(_, op)) = all.find(|(_, (text, _))| self.is(text))?;
        Some((level, op))
    }

    fn unary_node(&self, op: UnaryOp, operand: Measured, pos: Pos) -> Result<Measured, Diagnostic> {
        let height = operand.1 + 1;
        self.check_depth(height)?;
        let kind = ExprKind::Unary(op, Box::new(operand.0));
        Ok((Expr { kind, pos }, height))
    }

    fn unary(&mut self) -> Result<Measured, Diagnostic> {
        let pos = self.pos();
        if let Some(value) = self.literal() {
            let kind = ExprKind::Literal(value);
            return Ok((Expr { kind, pos }, 1));
        }
        if self.eat("-") {
            let operand = self.nested(Self::unary)?;
            return self.unary_node(UnaryOp::Neg, operand, pos);
        }
        self.primary()
    }

    /// Consumes a literal, with its sign, if there is one.
    fn literal(&mut self) -> Option<Value> {
        let negative = self.is("-");
        let value = match &self.tokens.get(self.at + usize::from(negative))?.kind {
            TokenKind::Int(v) => Value::Int(if negative { -v } else { *v }),
            TokenKind::Float(v) => Value::Float(if negative { -v } else { *v }),
            _ if negative => return None,
            TokenKind::Str(s) => Value::Str(s.clone()),
            TokenKind::Ident(s) if s == "true" => Value::Bool(true),
            TokenKind::Ident(s) if s == "false" => Value::Bool(false),
            TokenKind::Ident(s) if s == "none" => Value::Entity(None),
            _ => return None,
        };
        if negative {
            self.advance();
        }
        self.advance();
        Some(value)
    }

    fn primary(&mut self) -> Result<Measured, Diagnostic> {
        let pos = self.pos();
        if self.eat("(") {
            let inner = self.measured_expr()?;
            self.expect(")")?;
            return Ok(inner);
        }
        type Function = fn(Box<Expr>) -> ExprKind;
        let functions: [(&str, Function); 3] = [
            ("int", |e| ExprKind::Convert(FieldType::Int, e)),
            ("float", |e| ExprKind::Convert(FieldType::Float, e)),
            ("sqrt", |e| ExprKind::Unary(UnaryOp::Sqrt, e)),
        ];
        for (word, function) in functions {
            if self.eat(word) {
                self.expect("(")?;
                let (inner, height) = self.measured_expr()?;
                self.expect(")")?;
                let height = height + 1;
                self.check_depth(height)?;
                let kind = function(Box::new(inner));
                return Ok((Expr { kind, pos }, height));
            }
        }
        if self.eat("random") {
            self.expect("(")?;
            let (low, left) = self.measured_expr()?;
            self.expect(",")?;
            let (high, right) = self.measured_expr()?;
            self.expect(")")?;
            let height = left.max(right) + 1;
            self.check_depth(height)?;
            let kind = ExprKind::Random(Box::new(low), Box::new(high));
            return Ok((Expr { kind, pos }, height));
        }
        let kind = if self.eat("dt") {
            ExprKind::Dt
        } else if self.eat("self") {
            ExprKind::SelfEntity
        } else if self.eat("has") {
            ExprKind::Has(self.name()?)
        } else if self.eat("event") {
            self.expect(".")?;
            ExprKind::EventField(self.field_name()?)
        } else {
            match self.peek() {
                TokenKind::Ident(s) if !RESERVED.contains(&s.as_str()) => {}
                _ => return Err(self.unexpected("an expression")),
            }
            let component = self.name()?;
            if self.eat(".") {
                let field = self.field_name()?;
                if self.eat(".") {
                    ExprKind::BoundField {
                        name: component,
                        component: field,
                        field: self.field_name()?,
                    }
                } else {
                    ExprKind::Field { component, field }
                }
            } else if self.eat("(") {
                let mut args = Vec::new();
                let mut height = 1;
                while !self.eat(")") {
                    let (arg, h) = self.measured_expr()?;
                    args.push(arg);
                    height = height.max(h + 1);
                    if !self.eat(",") {
                        self.expect(")")?;
                        break;
                    }
                }
                self.check_depth(height)?;
                let kind = ExprKind::Call(component, args);
                return Ok((Expr { kind, pos }, height));
            } else {
                ExprKind::Local(component.text)
            }
        };
        Ok((Expr { kind, pos }, 1))
    }

    fn script(&mut self) -> Result<Script, Diagnostic> {
        let mut script = Script {
            functions: Vec::new(),
            required: Vec::new(),
            components: Vec::new(),
            events: Vec::new(),
            rules: Vec::new(),
        };
        while *self.peek() != TokenKind::Eof {
            if self.eat("component") {
                script.components.push(self.declaration()?);
            } else if self.eat("event") {
                script.events.push(self.declaration()?);
            } else if self.eat("function") {
                script.functions.push(self.function()?);
            } else if self.eat("behavior") {
                self.behavior(&mut script)?;
            } else if let Some(rule) = self.rule(None)? {
                script.rules.push(rule);
            } else {
                return Err(self.unexpected("a declaration"));
            }
        }
        Ok(script)
    }

    fn function(&mut self) -> Result<Function, Diagnostic> {
        let name = self.name()?;
        self.expect("(")?;
        let mut params = Vec::new();
        while !self.eat(")") {
            let param = self.name()?;
            self.expect(":")?;
            params.push((param, self.type_name()?));
            if !self.eat(",") {
                self.expect(")")?;
                break;
            }
        }
        let body = self.steps()?;
        Ok(Function { name, params, body })
    }

    fn type_name(&mut self) -> Result<FieldType, Diagnostic> {
        let name = self.field_name()?;
        match name.text.as_str() {
            "Int" => Ok(FieldType::Int),
            "Float" => Ok(FieldType::Float),
            "Bool" => Ok(FieldType::Bool),
            "Str" => Ok(FieldType::Str),
            "Entity" => Ok(FieldType::Entity),
            other => {
                let message =
                    format!("unknown type '{other}'; use Int, Float, Bool, Str or Entity");
                Err(Diagnostic::new(name.pos, message))
            }
        }
    }

    /// The block of a function or of an `if` in it. Every way through it returns.
    fn steps(&mut self) -> Result<Vec<Step>, Diagnostic> {
        self.expect("{")?;
        self.nested(|p| {
            let mut steps = Vec::new();
            loop {
                if p.eat("let") {
                    let name = p.name()?;
                    p.expect("=")?;
                    steps.push(Step::Let(name, p.expr()?));
                } else if p.eat("if") {
                    let condition = p.expr()?;
                    steps.push(Step::If(condition, p.steps()?));
                    if p.eat("else") && !p.is("if") {
                        steps.extend(p.steps()?);
                        break;
                    }
                } else if p.eat("return") {
                    steps.push(Step::Return(p.expr()?));
                    break;
                } else {
                    return Err(p.unexpected("'let', 'if' or 'return'"));
                }
            }
            p.expect("}")?;
            Ok(steps)
        })
    }

    fn declaration(&mut self) -> Result<Declaration, Diagnostic> {
        let name = self.name()?;
        let fields = self.fields(|p| p.literal().ok_or_else(|| p.unexpected("a literal")))?;
        Ok(Declaration { name, fields })
    }

    /// `{ name = value, ... }` with an optional trailing comma.
    fn fields<T>(
        &mut self,
        mut value: impl FnMut(&mut Self) -> Result<T, Diagnostic>,
    ) -> Result<Vec<(Name, T)>, Diagnostic> {
        self.expect("{")?;
        let mut fields = Vec::new();
        while !self.eat("}") {
            let name = self.field_name()?;
            self.expect("=")?;
            fields.push((name, value(self)?));
            if !self.eat(",") {
                self.expect("}")?;
                break;
            }
        }
        Ok(fields)
    }

    /// A behavior is a component plus rules for the entities that have it.
    fn behavior(&mut self, script: &mut Script) -> Result<(), Diagnostic> {
        let component = self.declaration()?;
        let mut with = vec![component.name.clone()];
        if self.eat("for") {
            with.extend(self.names()?);
        }
        script.required.extend_from_slice(&with[1..]);
        script.components.push(component);
        self.expect("{")?;
        while let Some(rule) = self.rule(Some(&with))? {
            script.rules.push(rule);
        }
        self.expect("}")
    }

    /// A `rule`, `on` or `fiber`, if one starts here. Inside a behavior,
    /// `behavior` is what its rules require: first the behavior itself.
    fn rule(&mut self, behavior: Option<&[Name]>) -> Result<Option<Rule>, Diagnostic> {
        let (pos, start) = (self.pos(), self.at);
        let (mut name, trigger) = if self.eat("rule") {
            (self.name()?, Trigger::Frame)
        } else if self.eat("fiber") {
            (self.name()?, Trigger::Fiber)
        } else if self.eat("on") {
            let (event, trigger) = if self.eat("end") {
                ("end".to_owned(), Trigger::End)
            } else {
                let event = self.name()?;
                (event.text.clone(), Trigger::Event(event))
            };
            let text = format!("on {event}");
            (Name { text, pos }, trigger)
        } else {
            return Ok(None);
        };
        let mut with = Vec::new();
        if let Some(required) = behavior {
            name.text = format!("{}.{}", required[0].text, name.text);
            with.extend_from_slice(required);
        }
        if behavior.is_none() || self.is("for") {
            self.expect("for")?;
            with.extend(self.names()?);
        }
        let without = self.without()?;
        let body = self.block()?;
        let tokens = self.tokens[start..self.at].iter();
        Ok(Some(Rule {
            tokens: tokens.map(|t| t.kind.clone()).collect(),
            name,
            trigger,
            with,
            without,
            body,
        }))
    }

    fn without(&mut self) -> Result<Vec<Name>, Diagnostic> {
        if self.eat("without") {
            self.names()
        } else {
            Ok(Vec::new())
        }
    }

    fn names(&mut self) -> Result<Vec<Name>, Diagnostic> {
        let mut names = vec![self.name()?];
        while self.eat(",") {
            names.push(self.name()?);
        }
        Ok(names)
    }

    fn block(&mut self) -> Result<Vec<Stmt>, Diagnostic> {
        self.expect("{")?;
        self.nested(|p| {
            let mut body = Vec::new();
            while matches!(p.peek(), TokenKind::Ident(_)) && !p.at_item() {
                body.push(p.stmt()?);
            }
            p.expect("}")?;
            Ok(body)
        })
    }

    /// Whether a top-level item starts here. Inside a block that means its `}`
    /// is missing.
    fn at_item(&self) -> bool {
        let next = self.tokens.get(self.at + 1).map(|t| &t.kind);
        ["component", "rule", "on", "fiber", "behavior", "function"]
            .iter()
            .any(|word| self.is(word))
            || self.is("event") && next != Some(&TokenKind::Symbol("."))
    }

    fn stmt(&mut self) -> Result<Stmt, Diagnostic> {
        let pos = self.pos();
        let kind = if self.eat("let") {
            let name = self.name()?;
            self.expect("=")?;
            let value = self.expr()?;
            StmtKind::Let { name, value }
        } else if self.eat("if") {
            let condition = self.expr()?;
            let then = self.block()?;
            let otherwise = if !self.eat("else") {
                Vec::new()
            } else if self.is("if") {
                vec![self.nested(Self::stmt)?]
            } else {
                self.block()?
            };
            StmtKind::If {
                condition,
                then,
                otherwise,
            }
        } else if self.is("emit") || self.is("broadcast") {
            let broadcast = self.is("broadcast");
            self.advance();
            let event = self.name()?;
            let fields = self.optional_fields()?;
            let to = if !broadcast && self.eat("to") {
                Some(self.expr()?)
            } else {
                None
            };
            StmtKind::Emit {
                event,
                fields,
                broadcast,
                to,
            }
        } else if self.eat("add") {
            StmtKind::Add(self.init()?)
        } else if self.eat("spawn") {
            self.expect("{")?;
            let mut components = vec![self.init()?];
            while self.eat(",") && !self.is("}") {
                components.push(self.init()?);
            }
            self.expect("}")?;
            StmtKind::Spawn(components)
        } else if self.eat("remove") {
            StmtKind::Remove(self.name()?)
        } else if self.eat("despawn") {
            StmtKind::Despawn
        } else if self.eat("wait") {
            if self.eat("until") {
                StmtKind::WaitUntil(self.expr()?)
            } else {
                StmtKind::Wait(self.expr()?)
            }
        } else if self.eat("while") {
            let condition = self.expr()?;
            let body = self.block()?;
            StmtKind::While { condition, body }
        } else if self.eat("with") {
            self.with()?
        } else if self.eat("each") {
            self.each()?
        } else if self.eat("nearest") {
            self.nearest()?
        } else if self.is("event") {
            return Err(Diagnostic::new(pos, "event fields are read-only"));
        } else if self.is("return") {
            let message = "'return' is only available in functions";
            return Err(Diagnostic::new(pos, message));
        } else {
            self.assignment()?
        };
        Ok(Stmt { kind, pos })
    }

    fn with(&mut self) -> Result<StmtKind, Diagnostic> {
        let target = self.expr()?;
        self.expect("as")?;
        let name = self.name()?;
        self.expect("for")?;
        Ok(StmtKind::With {
            target,
            name,
            with: self.names()?,
            without: self.without()?,
            then: self.block()?,
            otherwise: self.optional_else()?,
        })
    }

    fn each(&mut self) -> Result<StmtKind, Diagnostic> {
        let name = self.name()?;
        self.expect("for")?;
        let (with, without) = (self.names()?, self.without()?);
        let near = if self.is("by") {
            let fields = self.coordinates()?;
            self.expect("within")?;
            let radius = Some(self.expr()?);
            Some(Near { fields, radius })
        } else {
            None
        };
        Ok(StmtKind::Each {
            name,
            with,
            without,
            near,
            body: self.block()?,
        })
    }

    fn nearest(&mut self) -> Result<StmtKind, Diagnostic> {
        let name = self.name()?;
        self.expect("for")?;
        let (with, without) = (self.names()?, self.without()?);
        let fields = self.coordinates()?;
        let radius = if self.eat("within") {
            Some(self.expr()?)
        } else {
            None
        };
        Ok(StmtKind::Nearest {
            name,
            with,
            without,
            near: Near { fields, radius },
            then: self.block()?,
            otherwise: self.optional_else()?,
        })
    }

    /// `by Component.field, ...`
    fn coordinates(&mut self) -> Result<Vec<(Name, Name)>, Diagnostic> {
        self.expect("by")?;
        let mut fields = Vec::new();
        loop {
            let component = self.name()?;
            self.expect(".")?;
            fields.push((component, self.field_name()?));
            if !self.eat(",") {
                return Ok(fields);
            }
        }
    }

    fn optional_else(&mut self) -> Result<Vec<Stmt>, Diagnostic> {
        if self.eat("else") {
            self.block()
        } else {
            Ok(Vec::new())
        }
    }

    fn init(&mut self) -> Result<Init, Diagnostic> {
        Ok(Init {
            component: self.name()?,
            fields: self.optional_fields()?,
        })
    }

    fn optional_fields(&mut self) -> Result<Vec<(Name, Expr)>, Diagnostic> {
        if self.is("{") {
            self.fields(Self::expr)
        } else {
            Ok(Vec::new())
        }
    }

    fn assignment(&mut self) -> Result<StmtKind, Diagnostic> {
        let mut on = None;
        let next = self.tokens.get(self.at + 1).map(|t| &t.kind);
        if next == Some(&TokenKind::Symbol("(")) {
            let message = "a function only gives a value; use it in an expression";
            return Err(Diagnostic::new(self.pos(), message));
        }
        let mut component = self.name()?;
        self.expect(".")?;
        let mut field = self.field_name()?;
        if self.eat(".") {
            on = Some(component);
            component = field;
            field = self.field_name()?;
        }
        let op = if self.eat("+=") {
            Some(BinaryOp::Add)
        } else if self.eat("-=") {
            Some(BinaryOp::Sub)
        } else if self.eat("*=") {
            Some(BinaryOp::Mul)
        } else if self.eat("/=") {
            Some(BinaryOp::Div)
        } else {
            self.expect("=")?;
            None
        };
        let value = self.expr()?;
        Ok(StmtKind::Assign {
            on,
            component,
            field,
            op,
            value,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_expr(src: &str) -> Result<Expr, Diagnostic> {
        let mut p = Parser::new(src)?;
        let e = p.expr()?;
        match p.peek() {
            TokenKind::Eof => Ok(e),
            _ => Err(p.unexpected("end of file")),
        }
    }

    /// Writes `e` with every operation in parentheses.
    fn show(e: &Expr) -> String {
        match &e.kind {
            ExprKind::Literal(Value::Int(v)) => v.to_string(),
            ExprKind::Literal(v) => format!("{v:?}"),
            ExprKind::Dt => "dt".into(),
            ExprKind::SelfEntity => "self".into(),
            ExprKind::Local(name) => name.clone(),
            ExprKind::Field { component, field } => format!("{}.{}", component.text, field.text),
            ExprKind::BoundField {
                name,
                component,
                field,
            } => format!("{}.{}.{}", name.text, component.text, field.text),
            ExprKind::EventField(field) => format!("event.{}", field.text),
            ExprKind::Has(name) => format!("(has {})", name.text),
            ExprKind::Call(name, args) => {
                let args: Vec<String> = args.iter().map(show).collect();
                format!("{}({})", name.text, args.join(", "))
            }
            ExprKind::Random(low, high) => format!("random({}, {})", show(low), show(high)),
            ExprKind::Convert(FieldType::Int, e) => format!("int({})", show(e)),
            ExprKind::Convert(_, e) => format!("float({})", show(e)),
            ExprKind::Unary(UnaryOp::Neg, e) => format!("(neg {})", show(e)),
            ExprKind::Unary(UnaryOp::Not, e) => format!("(not {})", show(e)),
            ExprKind::Unary(UnaryOp::Sqrt, e) => format!("sqrt({})", show(e)),
            ExprKind::Binary(op, l, r) => {
                let op = OPERATORS.iter().flat_map(|l| l.iter()).find(|o| o.1 == *op);
                format!("({} {} {})", show(l), op.unwrap().0, show(r))
            }
        }
    }

    #[test]
    fn the_description_mentions_every_word() {
        let is_other = |c: char| !c.is_alphanumeric();
        let words: Vec<&str> = crate::LANGUAGE.split(is_other).collect();
        for word in RESERVED {
            assert!(words.contains(&word), "{word}");
        }
    }

    #[test]
    fn precedence_and_associativity() {
        for (src, want) in [
            ("1 + 2 * 3", "(1 + (2 * 3))"),
            ("a - b - c", "((a - b) - c)"),
            ("(a + b) * c", "((a + b) * c)"),
            ("not a == b and c or d", "(((not (a == b)) and c) or d)"),
            ("-a * -2", "((neg a) * -2)"),
            ("-sqrt(a + b) * 2", "((neg sqrt((a + b))) * 2)"),
            ("-f(1, a + b) * g()", "((neg f(1, (a + b))) * g())"),
            ("-random(1, a + b) * 2", "((neg random(1, (a + b))) * 2)"),
            ("a-1", "(a - 1)"),
            (
                "has Dead or event.amount > int(P.x)",
                "((has Dead) or (event.amount > int(P.x)))",
            ),
            ("P.event", "P.event"),
            ("a.P.x + self", "(a.P.x + self)"),
        ] {
            assert_eq!(show(&parse_expr(src).unwrap()), want, "{src}");
        }
    }

    #[test]
    fn bad_expressions_are_errors() {
        for src in [
            "",
            "1 +",
            "(1",
            "a < b < c",
            "rule",
            "event",
            "int 1",
            "has 1",
        ] {
            assert!(parse_expr(src).is_err(), "{src}");
        }
    }

    #[test]
    fn deep_expressions_are_rejected() {
        for src in [
            format!("{}1{}", "(".repeat(100_000), ")".repeat(100_000)),
            format!("{}a", "-".repeat(100_000)),
            format!("1{}", " + 1".repeat(100_000)),
        ] {
            let e = parse_expr(&src).unwrap_err();
            assert_eq!(e.message, "nesting is too deep");
        }
        assert!(parse_expr(&format!("1{}", " + 1".repeat(50))).is_ok());
    }

    const SAMPLE: &str = include_str!("../tests/sample.script");

    #[test]
    fn parses_the_language_sample() {
        let s = parse(SAMPLE).unwrap();
        assert_eq!(s.components.len(), 4);
        assert_eq!(s.events.len(), 2);
        assert_eq!(s.components[2].fields[0].1, Value::Int(100));
        let names: Vec<_> = s.rules.iter().map(|r| r.name.text.as_str()).collect();
        assert_eq!(names, ["movement", "on hit"]);
        assert_eq!(s.rules[0].with.len(), 2);
        assert_eq!(s.rules[0].without[0].text, "Dead");
        assert_eq!(s.rules[1].body.len(), 3);
    }

    #[test]
    fn else_if_nests_in_otherwise() {
        let s = parse("rule r for A { if a { } else if b { despawn } else { remove A } }").unwrap();
        let StmtKind::If { otherwise, .. } = &s.rules[0].body[0].kind else {
            panic!()
        };
        let StmtKind::If {
            then, otherwise, ..
        } = &otherwise[0].kind
        else {
            panic!()
        };
        assert_eq!(then[0].kind, StmtKind::Despawn);
        assert!(matches!(&otherwise[0].kind, StmtKind::Remove(n) if n.text == "A"));
    }

    #[test]
    fn syntax_errors_report_position_and_expectation() {
        for (src, want) in [
            ("rule r { }", "1:8: expected 'for', found '{'"),
            ("component if {}", "1:11: 'if' is a reserved word"),
            ("component A { x = 1 + 2 }", "1:21: expected '}', found '+'"),
            (
                "on e for A { event.x = 1 }",
                "1:14: event fields are read-only",
            ),
            (
                "rule r for A { A.x = 1\nrule s for A { }",
                "2:1: expected '}', found 'rule'",
            ),
            (
                "rule r for A { A.x = 1\nevent e { }",
                "2:1: expected '}', found 'event'",
            ),
            (
                "rule r for A { spawn { } }",
                "1:24: expected a name, found '}'",
            ),
            (
                "behavior B { } { despawn }",
                "1:18: expected '}', found 'despawn'",
            ),
            (
                "rule r for A { broadcast e to self }",
                "1:28: 'to' is a reserved word",
            ),
            ("rule r for A {", "1:15: expected '}', found end of file"),
        ] {
            assert_eq!(parse(src).unwrap_err().to_string(), want, "{src}");
        }
    }

    #[test]
    fn deep_blocks_are_rejected() {
        let nested = format!(
            "rule r for A {{ {} {}",
            "if a {".repeat(100_000),
            "}".repeat(100_001)
        );
        let chain = format!(
            "rule r for A {{ if a {{}} {} }}",
            "else if a {}".repeat(100_000)
        );
        for src in [nested, chain] {
            assert_eq!(parse(&src).unwrap_err().message, "nesting is too deep");
        }
    }

    #[test]
    fn behaviors_expand_to_a_component_and_rules() {
        let s = parse(
            "behavior B { n = 1 } for X { rule a for Y without Z { } on hit { } fiber c { } }
         behavior Empty { } { }",
        )
        .unwrap();
        let names: Vec<_> = s.components.iter().map(|c| c.name.text.as_str()).collect();
        assert_eq!(names, ["B", "Empty"]);
        let texts = |names: &[Name]| {
            names
                .iter()
                .map(|n| n.text.clone())
                .collect::<Vec<_>>()
                .join(",")
        };
        let rules: Vec<_> = s
            .rules
            .iter()
            .map(|r| (r.name.text.as_str(), texts(&r.with), texts(&r.without)))
            .collect();
        assert_eq!(
            rules,
            [
                ("B.a", "B,X,Y".into(), "Z".into()),
                ("B.on hit", "B,X".into(), "".into()),
                ("B.c", "B,X".into(), "".into()),
            ]
        );
    }

    #[test]
    fn searches_by_distance_need_their_parts() {
        for (body, want) in [
            (
                "each e for A by A.x { }",
                "1:36: expected 'within', found '{'",
            ),
            ("nearest e for A { }", "1:32: expected 'by', found '{'"),
            (
                "each e for A within 1.0 { }",
                "1:29: expected '{', found 'within'",
            ),
            ("nearest e for A by A { }", "1:37: expected '.', found '{'"),
        ] {
            let e = parse(&format!("rule r for A {{ {body} }}")).unwrap_err();
            assert_eq!(e.to_string(), want);
        }
        for word in ["nearest", "by", "within"] {
            assert!(parse(&format!("component {word} {{}}")).is_err());
        }
    }
}
