//! Expressions of set-variable actions and conditionals: a small language over the
//! document's variables, numbers, text and booleans.
//!
//! ```text
//! or    := and ("or" and)*                       also ||
//! and   := not ("and" not)*                      also &&
//! not   := "not" not | cmp                       also !
//! cmp   := sum (("==" | "!=" | "<" | "<=" | ">" | ">=") sum)?
//! sum   := term (("+" | "-") term)*              + on text joins (numbers and booleans are written out)
//! term  := unary (("*" | "/") unary)*
//! unary := "-" unary | atom
//! atom  := number | "text" | 'text' | true | false | "(" or ")" | name ("[" Mode "]")?
//! name  := letters, digits and _ (not starting with a digit), or any name in braces: {spacing/sm}
//! ```
//!
//! A variable reads the value of the mode in use where the interaction runs; `name[Mode]`
//! reads the named mode of its collection instead. A name found in several collections must
//! be written `{Collection/name}`. Names are resolved and types checked before anything is
//! evaluated, so `check` finds every error that does not depend on values (only division by
//! zero does).

use rf_model::{
    CollectionId, Color, Document, ModeId, VarKind, VarValue, VariableCollection, VariableId,
};

/// The value of an expression.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Number(f64),
    Text(String),
    Bool(bool),
    Color(Color),
}

impl Value {
    pub fn kind(&self) -> VarKind {
        match self {
            Value::Number(_) => VarKind::Number,
            Value::Text(_) => VarKind::String,
            Value::Bool(_) => VarKind::Boolean,
            Value::Color(_) => VarKind::Color,
        }
    }

    /// As a variable value.
    pub fn to_var(&self) -> VarValue {
        match self {
            Value::Number(n) => VarValue::Number(*n),
            Value::Text(s) => VarValue::String(s.clone()),
            Value::Bool(b) => VarValue::Boolean(*b),
            Value::Color(c) => VarValue::Color(*c),
        }
    }

    fn from_var(v: &VarValue) -> Value {
        match v {
            VarValue::Number(n) => Value::Number(*n),
            VarValue::String(s) => Value::Text(s.clone()),
            VarValue::Boolean(b) => Value::Bool(*b),
            VarValue::Color(c) => Value::Color(*c),
        }
    }

    /// As text when joined with `+`.
    fn text(&self) -> String {
        match self {
            Value::Number(n) => number_text(*n),
            Value::Text(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Color(c) => format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, c.a),
        }
    }
}

/// `3` for 3.0, `2.5` for 2.5.
fn number_text(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

fn kind_name(k: VarKind) -> &'static str {
    match k {
        VarKind::Number => "a number",
        VarKind::String => "text",
        VarKind::Boolean => "true/false",
        VarKind::Color => "a colour",
    }
}

/// Parses `expr` and checks its names, modes and types against `doc`'s variables.
pub fn check(expr: &str, doc: &Document) -> Result<(), String> {
    kind_of(expr, doc).map(|_| ())
}

/// The kind of value `expr` gives (after the same checks as [`check`]): a set-variable
/// action needs its variable's kind, a condition `Boolean`.
pub fn kind_of(expr: &str, doc: &Document) -> Result<VarKind, String> {
    let ast = parse(expr, doc)?;
    type_of(&ast, doc)
}

/// Evaluates `expr` against `doc`'s variables; `mode_of` gives the mode in use for a
/// collection where the expression runs (`None`: its first mode).
pub fn evaluate(
    expr: &str,
    doc: &Document,
    mode_of: &dyn Fn(&VariableCollection) -> Option<ModeId>,
) -> Result<Value, String> {
    let ast = parse(expr, doc)?;
    type_of(&ast, doc)?;
    eval(&ast, doc, mode_of)
}

// ---- syntax ----

#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

impl Op {
    fn symbol(self) -> &'static str {
        match self {
            Op::Add => "+",
            Op::Sub => "-",
            Op::Mul => "*",
            Op::Div => "/",
            Op::Eq => "==",
            Op::Ne => "!=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
            Op::And => "and",
            Op::Or => "or",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum Ast {
    Lit(Value),
    Var {
        var: VariableId,
        collection: CollectionId,
        mode: Option<ModeId>,
    },
    Neg(Box<Ast>),
    Not(Box<Ast>),
    Bin(Op, Box<Ast>, Box<Ast>),
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    /// A name, the mode written after it in brackets, and whether it was in braces (then
    /// always a variable, never a keyword).
    Name(String, Option<String>, bool),
    Op(&'static str),
    Open,
    Close,
}

/// Tokens with their character positions (1-based, for messages).
fn lex(s: &str) -> Result<Vec<(Tok, usize)>, String> {
    let chars: Vec<char> = s.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let at = i + 1;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)) {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            let n = text
                .parse::<f64>()
                .map_err(|_| format!("`{text}` at character {at} is not a number"))?;
            out.push((Tok::Num(n), at));
            continue;
        }
        if c == '"' || c == '\'' {
            let mut text = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    None => {
                        return Err(format!(
                            "the text starting at character {at} has no closing {c}"
                        ))
                    }
                    Some('\\') if chars.get(i + 1).is_some() => {
                        text.push(chars[i + 1]);
                        i += 2;
                    }
                    Some(&d) if d == c => {
                        i += 1;
                        break;
                    }
                    Some(&d) => {
                        text.push(d);
                        i += 1;
                    }
                }
            }
            out.push((Tok::Str(text), at));
            continue;
        }
        let braced = c == '{';
        let name = if braced {
            let end = chars[i..].iter().position(|d| *d == '}').ok_or(format!(
                "the name starting at character {at} has no closing }}"
            ))?;
            let name: String = chars[i + 1..i + end].iter().collect();
            i += end + 1;
            Some(name.trim().to_string())
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            Some(chars[start..i].iter().collect())
        } else {
            None
        };
        if let Some(name) = name {
            if name.is_empty() {
                return Err(format!("empty name at character {at}"));
            }
            let mut mode = None;
            if chars.get(i) == Some(&'[') {
                let end = chars[i..]
                    .iter()
                    .position(|d| *d == ']')
                    .ok_or(format!("the mode after `{name}` has no closing ]"))?;
                let m: String = chars[i + 1..i + end].iter().collect();
                if m.trim().is_empty() {
                    return Err(format!("empty mode after `{name}`"));
                }
                mode = Some(m.trim().to_string());
                i += end + 1;
            }
            out.push((Tok::Name(name, mode, braced), at));
            continue;
        }
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        let op = match two.as_str() {
            "==" => Some("=="),
            "!=" => Some("!="),
            "<=" => Some("<="),
            ">=" => Some(">="),
            "&&" => Some("and"),
            "||" => Some("or"),
            _ => None,
        };
        if let Some(op) = op {
            out.push((Tok::Op(op), at));
            i += 2;
            continue;
        }
        let tok = match c {
            '+' => Tok::Op("+"),
            '-' => Tok::Op("-"),
            '*' => Tok::Op("*"),
            '/' => Tok::Op("/"),
            '<' => Tok::Op("<"),
            '>' => Tok::Op(">"),
            '!' => Tok::Op("not"),
            '(' => Tok::Open,
            ')' => Tok::Close,
            '=' => return Err(format!("`=` at character {at}: compare with `==`")),
            _ => return Err(format!("unexpected `{c}` at character {at}")),
        };
        out.push((tok, at));
        i += 1;
    }
    Ok(out)
}

struct Parser<'a> {
    toks: Vec<(Tok, usize)>,
    pos: usize,
    doc: &'a Document,
    len: usize,
}

/// Parses `expr`, resolving variable names and modes in `doc`.
fn parse(expr: &str, doc: &Document) -> Result<Ast, String> {
    if expr.trim().is_empty() {
        return Err("the expression is empty".into());
    }
    let toks = lex(expr)?;
    let mut p = Parser {
        toks,
        pos: 0,
        doc,
        len: expr.chars().count(),
    };
    let ast = p.or()?;
    if let Some((t, at)) = p.toks.get(p.pos) {
        return Err(format!("unexpected {} at character {at}", describe(t)));
    }
    Ok(ast)
}

fn describe(t: &Tok) -> String {
    match t {
        Tok::Num(n) => format!("number {}", number_text(*n)),
        Tok::Str(s) => format!("text \"{s}\""),
        Tok::Name(n, ..) => format!("`{n}`"),
        Tok::Op(o) => format!("`{o}`"),
        Tok::Open => "`(`".into(),
        Tok::Close => "`)`".into(),
    }
}

impl Parser<'_> {
    fn peek_word(&self, word: &str) -> bool {
        match self.toks.get(self.pos) {
            Some((Tok::Op(o), _)) => *o == word,
            Some((Tok::Name(n, None, false), _)) => n == word,
            _ => false,
        }
    }

    fn binary(
        &mut self,
        ops: &[(&str, Op)],
        next: fn(&mut Self) -> Result<Ast, String>,
    ) -> Result<Ast, String> {
        let mut left = next(self)?;
        'outer: loop {
            for (word, op) in ops {
                if self.peek_word(word) {
                    self.pos += 1;
                    let right = next(self)?;
                    left = Ast::Bin(*op, Box::new(left), Box::new(right));
                    continue 'outer;
                }
            }
            return Ok(left);
        }
    }

    fn or(&mut self) -> Result<Ast, String> {
        self.binary(&[("or", Op::Or)], Self::and)
    }

    fn and(&mut self) -> Result<Ast, String> {
        self.binary(&[("and", Op::And)], Self::not)
    }

    fn not(&mut self) -> Result<Ast, String> {
        if self.peek_word("not") {
            self.pos += 1;
            return Ok(Ast::Not(Box::new(self.not()?)));
        }
        self.cmp()
    }

    fn cmp(&mut self) -> Result<Ast, String> {
        let left = self.sum()?;
        let ops = [
            ("==", Op::Eq),
            ("!=", Op::Ne),
            ("<=", Op::Le),
            (">=", Op::Ge),
            ("<", Op::Lt),
            (">", Op::Gt),
        ];
        for (word, op) in ops {
            if self.peek_word(word) {
                self.pos += 1;
                let right = self.sum()?;
                return Ok(Ast::Bin(op, Box::new(left), Box::new(right)));
            }
        }
        Ok(left)
    }

    fn sum(&mut self) -> Result<Ast, String> {
        self.binary(&[("+", Op::Add), ("-", Op::Sub)], Self::term)
    }

    fn term(&mut self) -> Result<Ast, String> {
        self.binary(&[("*", Op::Mul), ("/", Op::Div)], Self::unary)
    }

    fn unary(&mut self) -> Result<Ast, String> {
        if self.peek_word("-") {
            self.pos += 1;
            return Ok(Ast::Neg(Box::new(self.unary()?)));
        }
        self.atom()
    }

    fn atom(&mut self) -> Result<Ast, String> {
        let Some((tok, at)) = self.toks.get(self.pos).cloned() else {
            return Err(format!(
                "the expression ends early (after character {}): a value is missing",
                self.len
            ));
        };
        self.pos += 1;
        match tok {
            Tok::Num(n) => Ok(Ast::Lit(Value::Number(n))),
            Tok::Str(s) => Ok(Ast::Lit(Value::Text(s))),
            Tok::Open => {
                let inner = self.or()?;
                match self.toks.get(self.pos) {
                    Some((Tok::Close, _)) => {
                        self.pos += 1;
                        Ok(inner)
                    }
                    _ => Err(format!("the `(` at character {at} has no closing `)`")),
                }
            }
            Tok::Name(n, None, false) if n == "true" => Ok(Ast::Lit(Value::Bool(true))),
            Tok::Name(n, None, false) if n == "false" => Ok(Ast::Lit(Value::Bool(false))),
            Tok::Name(n, None, false) if matches!(n.as_str(), "and" | "or" | "not") => {
                Err(format!("`{n}` at character {at} needs a value before it"))
            }
            Tok::Name(name, mode, _) => self.variable(&name, mode.as_deref(), at),
            t => Err(format!(
                "expected a value at character {at}, found {}",
                describe(&t)
            )),
        }
    }

    fn variable(&self, name: &str, mode: Option<&str>, at: usize) -> Result<Ast, String> {
        let data = self.doc.data();
        let mut found: Vec<(&VariableCollection, VariableId)> = data
            .variables
            .iter()
            .flat_map(|c| {
                c.variables
                    .iter()
                    .filter(|v| v.name == name)
                    .map(move |v| (c, v.id))
            })
            .collect();
        if found.is_empty() {
            // `Collection/name`.
            if let Some((c, v)) = name.split_once('/') {
                found = data
                    .variables
                    .iter()
                    .filter(|col| col.name == c.trim())
                    .flat_map(|col| {
                        col.variables
                            .iter()
                            .filter(|x| x.name == v.trim())
                            .map(move |x| (col, x.id))
                    })
                    .collect();
            }
        }
        let (c, var) = match found.as_slice() {
            [] => return Err(format!("no variable named `{name}` (character {at})")),
            [one] => *one,
            many => {
                let names: Vec<&str> = many.iter().map(|(c, _)| c.name.as_str()).collect();
                return Err(format!(
                    "`{name}` is in several collections ({}): write {{Collection/{name}}}",
                    names.join(", ")
                ));
            }
        };
        let mode = match mode {
            None => None,
            Some(m) => match c.modes.iter().find(|x| x.name == m) {
                Some(x) => Some(x.id),
                None => {
                    let names: Vec<&str> = c.modes.iter().map(|x| x.name.as_str()).collect();
                    return Err(format!(
                        "collection `{}` has no mode `{m}` (it has {})",
                        c.name,
                        names.join(", ")
                    ));
                }
            },
        };
        Ok(Ast::Var {
            var,
            collection: c.id,
            mode,
        })
    }
}

// ---- types and values ----

fn var_kind(doc: &Document, var: VariableId) -> Result<VarKind, String> {
    doc.data()
        .variable(var)
        .map(|(_, v)| v.kind)
        .ok_or_else(|| "a variable was deleted".to_string())
}

fn type_of(ast: &Ast, doc: &Document) -> Result<VarKind, String> {
    use VarKind::*;
    Ok(match ast {
        Ast::Lit(v) => v.kind(),
        Ast::Var { var, .. } => var_kind(doc, *var)?,
        Ast::Neg(a) => match type_of(a, doc)? {
            Number => Number,
            k => return Err(format!("`-` needs a number, not {}", kind_name(k))),
        },
        Ast::Not(a) => match type_of(a, doc)? {
            Boolean => Boolean,
            k => return Err(format!("`not` needs true/false, not {}", kind_name(k))),
        },
        Ast::Bin(op, a, b) => {
            let (l, r) = (type_of(a, doc)?, type_of(b, doc)?);
            let bad = || {
                Err(format!(
                    "`{}` cannot combine {} and {}",
                    op.symbol(),
                    kind_name(l),
                    kind_name(r)
                ))
            };
            match op {
                Op::Add => match (l, r) {
                    (Number, Number) => Number,
                    (String, Number | String | Boolean) | (Number | Boolean, String) => String,
                    _ => return bad(),
                },
                Op::Sub | Op::Mul | Op::Div => match (l, r) {
                    (Number, Number) => Number,
                    _ => return bad(),
                },
                Op::Lt | Op::Le | Op::Gt | Op::Ge => match (l, r) {
                    (Number, Number) => Boolean,
                    _ => return bad(),
                },
                Op::Eq | Op::Ne if l == r => Boolean,
                Op::Eq | Op::Ne => return bad(),
                Op::And | Op::Or => match (l, r) {
                    (Boolean, Boolean) => Boolean,
                    _ => return bad(),
                },
            }
        }
    })
}

/// Evaluates a type-checked tree.
fn eval(
    ast: &Ast,
    doc: &Document,
    mode_of: &dyn Fn(&VariableCollection) -> Option<ModeId>,
) -> Result<Value, String> {
    let num = |a: &Ast| match eval(a, doc, mode_of)? {
        Value::Number(n) => Ok(n),
        v => Err(format!("expected a number, got {}", kind_name(v.kind()))),
    };
    let boolean = |a: &Ast| match eval(a, doc, mode_of)? {
        Value::Bool(b) => Ok(b),
        v => Err(format!("expected true/false, got {}", kind_name(v.kind()))),
    };
    Ok(match ast {
        Ast::Lit(v) => v.clone(),
        Ast::Var {
            var,
            collection,
            mode,
        } => {
            let c = doc
                .data()
                .collection(*collection)
                .ok_or("a variable collection was deleted")?;
            let v = c.variable(*var).ok_or("a variable was deleted")?;
            let m = mode
                .or_else(|| mode_of(c))
                .filter(|m| c.has_mode(*m))
                .or_else(|| c.modes.first().map(|m| m.id));
            let value = m
                .and_then(|m| v.values.get(&m))
                .ok_or_else(|| format!("`{}` has no value", v.name))?;
            Value::from_var(value)
        }
        Ast::Neg(a) => Value::Number(-num(a)?),
        Ast::Not(a) => Value::Bool(!boolean(a)?),
        Ast::Bin(Op::And, a, b) => Value::Bool(boolean(a)? && boolean(b)?),
        Ast::Bin(Op::Or, a, b) => Value::Bool(boolean(a)? || boolean(b)?),
        Ast::Bin(op, a, b) => {
            let (l, r) = (eval(a, doc, mode_of)?, eval(b, doc, mode_of)?);
            match (op, &l, &r) {
                (Op::Add, Value::Number(x), Value::Number(y)) => Value::Number(x + y),
                (Op::Add, _, _) => Value::Text(l.text() + &r.text()),
                (Op::Sub, Value::Number(x), Value::Number(y)) => Value::Number(x - y),
                (Op::Mul, Value::Number(x), Value::Number(y)) => Value::Number(x * y),
                (Op::Div, Value::Number(_), Value::Number(y)) if *y == 0.0 => {
                    return Err("division by zero".into())
                }
                (Op::Div, Value::Number(x), Value::Number(y)) => Value::Number(x / y),
                (Op::Lt, Value::Number(x), Value::Number(y)) => Value::Bool(x < y),
                (Op::Le, Value::Number(x), Value::Number(y)) => Value::Bool(x <= y),
                (Op::Gt, Value::Number(x), Value::Number(y)) => Value::Bool(x > y),
                (Op::Ge, Value::Number(x), Value::Number(y)) => Value::Bool(x >= y),
                (Op::Eq, _, _) => Value::Bool(same(&l, &r)),
                (Op::Ne, _, _) => Value::Bool(!same(&l, &r)),
                _ => {
                    return Err(format!(
                        "`{}` cannot combine {} and {}",
                        op.symbol(),
                        kind_name(l.kind()),
                        kind_name(r.kind())
                    ))
                }
            }
        }
    })
}

fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x - y).abs() <= 1e-9 * x.abs().max(y.abs()).max(1.0)
        }
        _ => a == b,
    }
}

#[cfg(test)]
#[path = "expr_tests.rs"]
mod tests;
