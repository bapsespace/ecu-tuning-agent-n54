//! TunerPro's `MATH equation="..."` formulas: raw value to displayed value. XDFs are untrusted input, so
//! length and nesting are capped and anything unclear is refused.

use std::collections::HashMap;

use crate::rational::Rat;

const MAX_LEN: usize = 2000;
const MAX_DEPTH: usize = 64;

type R<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(String),
    Name(String),
    Op(&'static str),
}

const OPS: [&str; 24] = [
    "||", "&&", "==", "!=", "<=", ">=", "<<", ">>", "-", "+", "*", "/", "%", "<", ">", "&", "|", "^", "!", "(", ")",
    ",", ";", "",
];

#[derive(Debug, Clone)]
enum Node {
    Num(f64, Option<Rat>),
    Bool(f64),
    Var(String),
    Neg(Box<Node>),
    Not(Box<Node>),
    Bin(&'static str, Box<Node>, Box<Node>),
    Call(String, Vec<Node>),
}

#[derive(Debug, Clone)]
pub(crate) struct Equation {
    text: String,
    node: Node,
    names: Vec<String>,
}

fn tokens(text: &str) -> R<Vec<Tok>> {
    let mut out = Vec::new();
    let mut rest = text.trim_start();
    while let Some(c) = rest.chars().next() {
        let b = rest.as_bytes();
        let run = |from: usize, f: fn(u8) -> bool| from + b[from..].iter().take_while(|&&x| f(x)).count();
        let digit: fn(u8) -> bool = |x| x.is_ascii_digit();
        let len = if b.len() > 2 && b[0] == b'0' && (b[1] | 0x20) == b'x' && b[2].is_ascii_hexdigit() {
            let n = run(2, |x| x.is_ascii_hexdigit());
            out.push(Tok::Num(rest[..n].into()));
            n
        } else if c.is_ascii_digit() || (c == '.' && b.get(1).is_some_and(u8::is_ascii_digit)) {
            let mut n = run(0, digit);
            if b.get(n) == Some(&b'.') {
                n = run(n + 1, digit);
            }
            out.push(Tok::Num(rest[..n].into()));
            n
        } else if c.is_ascii_alphabetic() || c == '_' {
            let n = run(0, |x| x.is_ascii_alphanumeric() || x == b'_');
            out.push(Tok::Name(rest[..n].into()));
            n
        } else {
            let op = OPS
                .iter()
                .find(|o| !o.is_empty() && rest.starts_with(**o))
                .ok_or_else(|| format!("unexpected character {c:?} in {text:?}"))?;
            out.push(Tok::Op(op));
            op.len()
        };
        rest = rest[len..].trim_start();
    }
    Ok(out)
}

/// Binary operator levels, loosest first.
const LEVELS: [&[&str]; 10] = [
    &["||"],
    &["&&"],
    &["|"],
    &["^"],
    &["&"],
    &["==", "!="],
    &["<", ">", "<=", ">="],
    &["<<", ">>"],
    &["+", "-"],
    &["*", "/", "%"],
];

struct Parser<'a> {
    text: &'a str,
    toks: Vec<Tok>,
    pos: usize,
    depth: usize,
    names: Vec<String>,
}

impl Parser<'_> {
    fn peek_op(&self) -> Option<&'static str> {
        match self.toks.get(self.pos) {
            Some(Tok::Op(o)) => Some(o),
            _ => None,
        }
    }

    fn take(&mut self) -> R<Tok> {
        let t = self
            .toks
            .get(self.pos)
            .cloned()
            .ok_or_else(|| format!("formula ends too early: {:?}", self.text))?;
        self.pos += 1;
        Ok(t)
    }

    fn expect(&mut self, op: &str) -> R<()> {
        match self.take()? {
            Tok::Op(o) if o == op => Ok(()),
            _ => Err(format!("expected {op:?} in {:?}", self.text)),
        }
    }

    fn deeper(&mut self) -> R<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("formula is nested too deeply".into());
        }
        Ok(())
    }

    fn level(&mut self, at: usize) -> R<Node> {
        let Some(ops) = LEVELS.get(at) else {
            return self.unary();
        };
        let mut left = self.level(at + 1)?;
        while let Some(op) = self.peek_op().filter(|o| ops.contains(o)) {
            self.pos += 1;
            left = Node::Bin(op, Box::new(left), Box::new(self.level(at + 1)?));
        }
        Ok(left)
    }

    fn unary(&mut self) -> R<Node> {
        if let Some(op @ ("-" | "+" | "!")) = self.peek_op() {
            self.pos += 1;
            self.deeper()?;
            let inner = Box::new(self.unary()?);
            self.depth -= 1;
            return Ok(match op {
                "-" => Node::Neg(inner),
                "!" => Node::Not(inner),
                _ => *inner,
            });
        }
        match self.take()? {
            Tok::Num(s) => {
                let (f, r) = match s.get(..2) {
                    Some("0x" | "0X") => {
                        let n = i64::from_str_radix(&s[2..], 16).map_err(|_| format!("number too big: {s}"))?;
                        (n as f64, Some(Rat::int(n)))
                    }
                    _ => (
                        s.parse::<f64>().map_err(|_| format!("bad number {s:?}"))?,
                        Rat::parse_decimal(&s),
                    ),
                };
                Ok(Node::Num(f, r))
            }
            Tok::Name(name) if self.peek_op() == Some("(") => self.call(name),
            Tok::Name(name) => Ok(match name.to_ascii_uppercase().as_str() {
                "TRUE" => Node::Bool(1.0),
                "FALSE" => Node::Bool(0.0),
                _ => {
                    self.names.push(name.clone());
                    Node::Var(name)
                }
            }),
            Tok::Op("(") => {
                self.deeper()?;
                let inner = self.level(0)?;
                self.depth -= 1;
                self.expect(")")?;
                Ok(inner)
            }
            Tok::Op(o) => Err(format!("unexpected {o:?} in {:?}", self.text)),
        }
    }

    fn call(&mut self, name: String) -> R<Node> {
        let fname = name.to_ascii_uppercase();
        self.expect("(")?;
        self.deeper()?;
        let mut args = Vec::new();
        if self.peek_op() != Some(")") {
            args.push(self.level(0)?);
            while matches!(self.peek_op(), Some(";" | ",")) {
                self.pos += 1;
                args.push(self.level(0)?);
            }
        }
        self.depth -= 1;
        self.expect(")")?;
        let arity = match fname.as_str() {
            "IF" => 3,
            "ABS" | "FLOOR" | "CEIL" => 1,
            "MIN" | "MAX" | "POW" => 2,
            _ => return Err(format!("function {name} is not supported yet (in {:?})", self.text)),
        };
        if args.len() != arity {
            return Err(format!("{fname} needs {arity} argument(s) in {:?}", self.text));
        }
        Ok(Node::Call(fname, args))
    }
}

fn whole(v: f64) -> R<i128> {
    if v.is_finite() && v.abs() < 1e36 {
        Ok(v as i128)
    } else {
        Err("value too large for a bit operation".into())
    }
}

fn flag(b: bool) -> f64 {
    if b {
        1.0
    } else {
        0.0
    }
}

fn eval(node: &Node, env: &HashMap<String, f64>) -> R<f64> {
    Ok(match node {
        Node::Num(f, _) | Node::Bool(f) => *f,
        Node::Var(name) => *env.get(name).ok_or_else(|| format!("unknown variable {name:?}"))?,
        Node::Neg(a) => -eval(a, env)?,
        Node::Not(a) => flag(eval(a, env)? == 0.0),
        Node::Bin("||", a, b) => flag(eval(a, env)? != 0.0 || eval(b, env)? != 0.0),
        Node::Bin("&&", a, b) => flag(eval(a, env)? != 0.0 && eval(b, env)? != 0.0),
        Node::Bin(op, a, b) => {
            let (a, b) = (eval(a, env)?, eval(b, env)?);
            match *op {
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                "/" | "%" if b == 0.0 => return Err("division by zero".into()),
                "/" => a / b,
                "%" => a % b,
                "==" => flag(a == b),
                "!=" => flag(a != b),
                "<" => flag(a < b),
                ">" => flag(a > b),
                "<=" => flag(a <= b),
                ">=" => flag(a >= b),
                "&" => (whole(a)? & whole(b)?) as f64,
                "|" => (whole(a)? | whole(b)?) as f64,
                "^" => (whole(a)? ^ whole(b)?) as f64,
                _ => {
                    let (x, n) = (whole(a)?, whole(b)?);
                    let n = u32::try_from(n)
                        .ok()
                        .filter(|n| *n < 64)
                        .ok_or("shift count out of range")?;
                    if *op == ">>" {
                        (x >> n) as f64
                    } else {
                        x.checked_mul(1i128 << n).ok_or("shift overflows")? as f64
                    }
                }
            }
        }
        Node::Call(name, args) => {
            let arg = |i: usize| {
                args.get(i)
                    .ok_or_else(|| "missing argument".to_string())
                    .and_then(|a| eval(a, env))
            };
            match name.as_str() {
                // only the chosen branch is evaluated: 1/0 in the other one is fine
                "IF" => arg(if arg(0)? != 0.0 { 1 } else { 2 })?,
                "ABS" => arg(0)?.abs(),
                "FLOOR" => arg(0)?.floor(),
                "CEIL" => arg(0)?.ceil(),
                "MIN" => {
                    let (a, b) = (arg(0)?, arg(1)?);
                    if b < a {
                        b
                    } else {
                        a
                    }
                }
                "MAX" => {
                    let (a, b) = (arg(0)?, arg(1)?);
                    if b > a {
                        b
                    } else {
                        a
                    }
                }
                _ => {
                    let v = arg(0)?.powf(arg(1)?);
                    if !v.is_finite() {
                        return Err("POW out of range".into());
                    }
                    v
                }
            }
        }
    })
}

/// Exact evaluation: only + - * / and unary minus, and only the one variable.
fn exact(node: &Node, var: &str, x: Rat) -> Option<Rat> {
    match node {
        Node::Num(_, r) => *r,
        Node::Var(n) if n == var => Some(x),
        Node::Neg(a) => exact(a, var, x)?.neg(),
        Node::Bin(op, a, b) => {
            let (a, b) = (exact(a, var, x)?, exact(b, var, x)?);
            match *op {
                "+" => a.add(b),
                "-" => a.sub(b),
                "*" => a.mul(b),
                "/" => a.div(b),
                _ => None,
            }
        }
        _ => None,
    }
}

impl Equation {
    pub(crate) fn parse(text: &str) -> R<Equation> {
        if text.len() > MAX_LEN {
            return Err("formula is too long".into());
        }
        let mut p = Parser {
            text,
            toks: tokens(text)?,
            pos: 0,
            depth: 0,
            names: Vec::new(),
        };
        let node = p.level(0)?;
        if p.pos != p.toks.len() {
            return Err(format!("unexpected text at the end of {text:?}"));
        }
        Ok(Equation {
            text: text.into(),
            node,
            names: p.names,
        })
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn eval(&self, env: &HashMap<String, f64>) -> R<f64> {
        eval(&self.node, env)
    }

    /// `(a, b)` with formula = a*X + b for every X, exactly; `None` if it is not of that form.
    pub(crate) fn affine(&self, var: &str) -> Option<(Rat, Rat)> {
        if self.names.iter().any(|n| n != var) {
            return None;
        }
        let at = |x: i64| exact(&self.node, var, Rat::int(x));
        let b = at(0)?;
        let a = at(1)?.sub(b)?;
        for x in [2, -3, 1000] {
            if at(x)? != a.mul(Rat::int(x))?.add(b)? {
                return None;
            }
        }
        Some((a, b))
    }
}
