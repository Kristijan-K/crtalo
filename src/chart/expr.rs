//! A small, safe evaluator for `plot` functions. It reads numbers, `x`, `pi`, `e`, brackets, a
//! fixed list of functions and the operators `+`, `-`, `*`, `/` and `^`. There are no variables,
//! assignments or loops, so an expression always finishes, and a bad one is refused with its
//! position in the text.
use std::f64::consts::{E, PI};

/// Characters one expression may hold.
const MAX_LENGTH: usize = 400;
/// How deeply brackets, unary signs and powers may nest.
const MAX_DEPTH: usize = 64;

/// A parsed expression in the variable `x`.
#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Num(f64),
    X,
    Neg(Box<Expr>),
    Bin(Op, Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Func {
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Exp,
    Ln,
    Log,
    Sqrt,
    Abs,
    Floor,
    Ceil,
    Min,
    Max,
}

/// Each function's name, the function and how many arguments it takes.
const FUNCS: &[(&str, Func, usize)] = &[
    ("sin", Func::Sin, 1),
    ("cos", Func::Cos, 1),
    ("tan", Func::Tan, 1),
    ("asin", Func::Asin, 1),
    ("acos", Func::Acos, 1),
    ("atan", Func::Atan, 1),
    ("exp", Func::Exp, 1),
    ("ln", Func::Ln, 1),
    ("log", Func::Log, 1),
    ("sqrt", Func::Sqrt, 1),
    ("abs", Func::Abs, 1),
    ("floor", Func::Floor, 1),
    ("ceil", Func::Ceil, 1),
    ("min", Func::Min, 2),
    ("max", Func::Max, 2),
];

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Num(f64),
    Name(String),
    Symbol(char),
}

/// Reads an expression. Errors name the problem and the character position where it starts.
pub fn parse(text: &str) -> Result<Expr, String> {
    if text.chars().count() > MAX_LENGTH {
        return Err(format!(
            "the expression is longer than {MAX_LENGTH} characters"
        ));
    }
    let tokens = tokenize(text)?;
    let mut parser = Parser {
        tokens,
        at: 0,
        depth: 0,
    };
    let expr = parser.sum()?;
    if let Some((_, position)) = parser.tokens.get(parser.at) {
        return Err(format!("unexpected text at character {position}"));
    }
    Ok(expr)
}

/// The value of a constant expression such as `-6.28` or `pi/2`. Using `x` is an error.
pub fn constant(text: &str) -> Result<f64, String> {
    let expr = parse(text)?;
    if uses_x(&expr) {
        return Err(format!("{text} must be a number, not a function of x"));
    }
    expr.value(0.0)
        .ok_or_else(|| format!("{text} is not a number"))
}

fn uses_x(expr: &Expr) -> bool {
    match expr {
        Expr::Num(_) => false,
        Expr::X => true,
        Expr::Neg(inner) => uses_x(inner),
        Expr::Bin(_, a, b) => uses_x(a) || uses_x(b),
        Expr::Call(_, args) => args.iter().any(uses_x),
    }
}

impl Expr {
    /// The value at `x`, or None where it is undefined (a square root of a negative, 1/0, \ln 0).
    pub fn value(&self, x: f64) -> Option<f64> {
        let v = self.eval(x);
        v.is_finite().then_some(v)
    }

    fn eval(&self, x: f64) -> f64 {
        match self {
            Expr::Num(n) => *n,
            Expr::X => x,
            Expr::Neg(inner) => -inner.eval(x),
            Expr::Bin(op, a, b) => {
                let (a, b) = (a.eval(x), b.eval(x));
                match op {
                    Op::Add => a + b,
                    Op::Sub => a - b,
                    Op::Mul => a * b,
                    Op::Div => a / b,
                    Op::Pow => a.powf(b),
                }
            }
            Expr::Call(func, args) => {
                let first = args.first().map_or(f64::NAN, |a| a.eval(x));
                let second = args.get(1).map_or(f64::NAN, |a| a.eval(x));
                match func {
                    Func::Sin => first.sin(),
                    Func::Cos => first.cos(),
                    Func::Tan => first.tan(),
                    Func::Asin => first.asin(),
                    Func::Acos => first.acos(),
                    Func::Atan => first.atan(),
                    Func::Exp => first.exp(),
                    Func::Ln => first.ln(),
                    Func::Log => first.log10(),
                    Func::Sqrt => first.sqrt(),
                    Func::Abs => first.abs(),
                    Func::Floor => first.floor(),
                    Func::Ceil => first.ceil(),
                    Func::Min => first.min(second),
                    Func::Max => first.max(second),
                }
            }
        }
    }
}

fn tokenize(text: &str) -> Result<Vec<(Token, usize)>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' {
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let number = word
                .parse::<f64>()
                .map_err(|_| format!("{word} is not a number (character {start})"))?;
            out.push((Token::Num(number), start));
        } else if c.is_alphabetic() || c == '_' {
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push((Token::Name(chars[start..i].iter().collect()), start));
        } else if "+-*/^(),".contains(c) {
            out.push((Token::Symbol(c), start));
            i += 1;
        } else {
            return Err(format!("unexpected character '{c}' at character {start}"));
        }
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<(Token, usize)>,
    at: usize,
    depth: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|(t, _)| t)
    }

    fn position(&self) -> usize {
        self.tokens.get(self.at).map_or(usize::MAX, |(_, p)| *p)
    }

    fn take(&mut self, symbol: char) -> bool {
        if self.peek() == Some(&Token::Symbol(symbol)) {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, symbol: char) -> Result<(), String> {
        if self.take(symbol) {
            Ok(())
        } else {
            Err(format!(
                "expected '{symbol}' at character {}",
                self.position()
            ))
        }
    }

    fn nest(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            Err("the expression is nested too deeply".into())
        } else {
            Ok(())
        }
    }

    fn sum(&mut self) -> Result<Expr, String> {
        let mut left = self.product()?;
        loop {
            let op = if self.take('+') {
                Op::Add
            } else if self.take('-') {
                Op::Sub
            } else {
                return Ok(left);
            };
            let right = self.product()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
    }

    /// Products and quotients. A number or name directly after a term is a product too, so 2x
    /// and 2(x+1) both mean what they say.
    fn product(&mut self) -> Result<Expr, String> {
        let mut left = self.unary()?;
        loop {
            let op = if self.take('*') {
                Op::Mul
            } else if self.take('/') {
                Op::Div
            } else if matches!(self.peek(), Some(Token::Num(_) | Token::Name(_)))
                || self.peek() == Some(&Token::Symbol('('))
            {
                Op::Mul
            } else {
                return Ok(left);
            };
            let right = self.unary()?;
            left = Expr::Bin(op, Box::new(left), Box::new(right));
        }
    }

    fn unary(&mut self) -> Result<Expr, String> {
        if self.take('-') {
            self.nest()?;
            let inner = self.unary();
            self.depth -= 1;
            return Ok(Expr::Neg(Box::new(inner?)));
        }
        if self.take('+') {
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Result<Expr, String> {
        let base = self.primary()?;
        if self.take('^') {
            let exponent = self.unary()?;
            return Ok(Expr::Bin(Op::Pow, Box::new(base), Box::new(exponent)));
        }
        Ok(base)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        let position = self.position();
        let Some(token) = self.peek().cloned() else {
            return Err("the expression ends too soon".into());
        };
        self.at += 1;
        match token {
            Token::Num(n) => Ok(Expr::Num(n)),
            Token::Symbol('(') => {
                self.nest()?;
                let inner = self.sum();
                self.depth -= 1;
                let inner = inner?;
                self.expect(')')?;
                Ok(inner)
            }
            Token::Name(name) => self.name(&name, position),
            Token::Symbol(c) => Err(format!("unexpected '{c}' at character {position}")),
        }
    }

    fn name(&mut self, name: &str, position: usize) -> Result<Expr, String> {
        if self.peek() == Some(&Token::Symbol('(')) {
            let Some(&(_, func, arity)) = FUNCS.iter().find(|(n, _, _)| *n == name) else {
                return Err(format!("unknown function {name} at character {position}"));
            };
            self.at += 1;
            let mut args = vec![self.sum()?];
            while self.take(',') {
                args.push(self.sum()?);
            }
            self.expect(')')?;
            if args.len() != arity {
                return Err(format!(
                    "{name} takes {arity} argument(s), not {}",
                    args.len()
                ));
            }
            return Ok(Expr::Call(func, args));
        }
        match name {
            "x" => Ok(Expr::X),
            "pi" => Ok(Expr::Num(PI)),
            "e" => Ok(Expr::Num(E)),
            other => Err(format!(
                "unknown name {other} at character {position} (use x, pi or e)"
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, x: f64) -> Option<f64> {
        parse(text).unwrap().value(x)
    }

    #[test]
    fn precedence_and_powers_follow_maths() {
        assert_eq!(at("1 + 2 * 3", 0.0), Some(7.0));
        assert_eq!(at("2^3^2", 0.0), Some(512.0));
        assert_eq!(at("-2^2", 0.0), Some(-4.0));
        assert_eq!(at("(1 + 2) * 3", 0.0), Some(9.0));
        assert_eq!(at("10 - 4 - 3", 0.0), Some(3.0));
    }

    #[test]
    fn variables_constants_and_implicit_products() {
        assert_eq!(at("0.25*x^2 - 1", 2.0), Some(0.0));
        assert_eq!(at("2x + 1", 3.0), Some(7.0));
        assert!((at("sin(x)", PI / 2.0).unwrap() - 1.0).abs() < 1e-12);
        assert!((constant("pi/2").unwrap() - PI / 2.0).abs() < 1e-12);
        assert_eq!(constant("-6.25"), Ok(-6.25));
        assert_eq!(at("max(x, 1)", 0.5), Some(1.0));
    }

    #[test]
    fn undefined_points_are_none_not_errors() {
        assert_eq!(at("sqrt(x)", -1.0), None);
        assert_eq!(at("1/x", 0.0), None);
        assert_eq!(at("ln(x)", 0.0), None);
    }

    #[test]
    fn bad_expressions_say_where() {
        assert!(parse("1 +").unwrap_err().contains("ends too soon"));
        assert!(
            parse("foo(x)")
                .unwrap_err()
                .contains("unknown function foo")
        );
        assert!(parse("y + 1").unwrap_err().contains("unknown name y"));
        assert!(parse("sin(x, 1)").unwrap_err().contains("takes 1 argument"));
        assert!(parse("1 $ 2").unwrap_err().contains("character 2"));
        assert!(parse("(1").unwrap_err().contains("expected ')'"));
        assert!(constant("x").is_err());
    }

    #[test]
    fn deep_nesting_and_long_text_are_refused_quickly() {
        let deep = format!("{}1{}", "(".repeat(150), ")".repeat(150));
        assert!(parse(&deep).unwrap_err().contains("nested too deeply"));
        let long = "x+".repeat(300);
        assert!(parse(&long).unwrap_err().contains("longer than"));
        assert!(parse(&"-".repeat(100)).is_err());
    }
}
