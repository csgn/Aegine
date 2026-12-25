use engine_core::{FieldType, Value};

use crate::ast::*;
use crate::diagnostic::{Diagnostic, Pos};
use crate::lexer::{lex, Token, TokenKind};

/// Limits recursion here and, through the tree depth, in every later pass.
const MAX_DEPTH: usize = 64;

/// Words that cannot name a component, event, rule or local.
const RESERVED: [&str; 23] = [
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

    fn binary(&mut self, level: usize) -> Result<Measured, Diagnostic> {
        let Some(operators) = OPERATORS.get(level) else {
            return self.unary();
        };
        if level == COMPARISON && self.is("not") {
            let pos = self.pos();
            self.advance();
            let operand = self.nested(|p| p.binary(COMPARISON))?;
            return self.unary_node(UnaryOp::Not, operand, pos);
        }
        let mut left = self.binary(level + 1)?;
        while let Some(&(_, op)) = operators.iter().find(|(text, _)| self.is(text)) {
            let pos = self.pos();
            self.advance();
            let right = self.binary(level + 1)?;
            let height = left.1.max(right.1) + 1;
            self.check_depth(height)?;
            let kind = ExprKind::Binary(op, Box::new(left.0), Box::new(right.0));
            left = (Expr { kind, pos }, height);
            if level == COMPARISON && operators.iter().any(|(text, _)| self.is(text)) {
                return Err(Diagnostic::new(
                    self.pos(),
                    "comparisons cannot be chained; use 'and'",
                ));
            }
        }
        Ok(left)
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
        for (word, ty) in [("int", FieldType::Int), ("float", FieldType::Float)] {
            if self.eat(word) {
                self.expect("(")?;
                let (inner, height) = self.measured_expr()?;
                self.expect(")")?;
                let height = height + 1;
                self.check_depth(height)?;
                let kind = ExprKind::Convert(ty, Box::new(inner));
                return Ok((Expr { kind, pos }, height));
            }
        }
        let kind = if self.eat("dt") {
            ExprKind::Dt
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
                ExprKind::Field { component, field }
            } else {
                ExprKind::Local(component.text)
            }
        };
        Ok((Expr { kind, pos }, 1))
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
            ExprKind::Local(name) => name.clone(),
            ExprKind::Field { component, field } => format!("{}.{}", component.text, field.text),
            ExprKind::EventField(field) => format!("event.{}", field.text),
            ExprKind::Has(name) => format!("(has {})", name.text),
            ExprKind::Convert(FieldType::Int, e) => format!("int({})", show(e)),
            ExprKind::Convert(_, e) => format!("float({})", show(e)),
            ExprKind::Unary(UnaryOp::Neg, e) => format!("(neg {})", show(e)),
            ExprKind::Unary(UnaryOp::Not, e) => format!("(not {})", show(e)),
            ExprKind::Binary(op, l, r) => {
                let op = OPERATORS.iter().flat_map(|l| l.iter()).find(|o| o.1 == *op);
                format!("({} {} {})", show(l), op.unwrap().0, show(r))
            }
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
            ("a-1", "(a - 1)"),
            (
                "has Dead or event.amount > int(P.x)",
                "((has Dead) or (event.amount > int(P.x)))",
            ),
            ("P.event", "P.event"),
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
}
