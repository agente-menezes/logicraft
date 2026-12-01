//! Parses Digital test-data rows, counted loops and integer expressions.
use super::{VectorFailure, VectorOutcome};
use crate::circuit::number;
use std::collections::HashSet;

// Match Digital's limit on a single loop. Keep parsing and evaluation
// recursion shallow even when a malformed file contains long expressions.
const MAX_ITERATIONS: i64 = 1 << 24;
const MAX_NESTING: usize = 64;
const MAX_EXPRESSION_TOKENS: usize = 256;

#[derive(Debug)]
pub(super) struct VectorTable<'a> {
    pub(super) columns: Vec<&'a str>,
    statements: Vec<Statement<'a>>,
}

#[derive(Debug)]
enum Statement<'a> {
    Row(Vec<Cell<'a>>),
    Loop {
        variable: &'a str,
        iterations: i64,
        body: Vec<Statement<'a>>,
    },
}

#[derive(Debug)]
enum Cell<'a> {
    Value(Expression<'a>),
    Bits(u8, Expression<'a>),
    Special(Value),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Value {
    Number(u64),
    Clock,
    Any,
    HighImpedance,
}

#[derive(Debug)]
enum Expression<'a> {
    Integer(i64),
    Variable(&'a str),
    Unary(&'a str, Box<Self>),
    Binary(&'a str, Box<Self>, Box<Self>),
}

impl Expression<'_> {
    fn eval(&self, variables: &[(&str, i64)]) -> Result<i64, String> {
        Ok(match self {
            Self::Integer(n) => *n,
            Self::Variable(name) => variables
                .iter()
                .rev()
                .find_map(|(variable, value)| (variable == name).then_some(*value))
                .ok_or_else(|| format!("unknown variable '{name}'"))?,
            Self::Unary(operator, value) => {
                let value = value.eval(variables)?;
                match *operator {
                    "-" => value.wrapping_neg(),
                    "~" => !value,
                    "!" => i64::from(value == 0),
                    _ => unreachable!(),
                }
            }
            Self::Binary(operator, a, b) => {
                let a = a.eval(variables)?;
                let b = b.eval(variables)?;
                match *operator {
                    "+" => a.wrapping_add(b),
                    "-" => a.wrapping_sub(b),
                    "*" => a.wrapping_mul(b),
                    "/" if b != 0 => a.wrapping_div(b),
                    "%" if b != 0 => a.wrapping_rem(b),
                    "/" | "%" => return Err("division by zero".into()),
                    "<<" => a.wrapping_shl(b as u32),
                    ">>" => a.wrapping_shr(b as u32),
                    "<" => i64::from(a < b),
                    "<=" => i64::from(a <= b),
                    ">" => i64::from(a > b),
                    ">=" => i64::from(a >= b),
                    "=" | "==" => i64::from(a == b),
                    "!=" => i64::from(a != b),
                    "&" => a & b,
                    "^" => a ^ b,
                    "|" => a | b,
                    _ => unreachable!(),
                }
            }
        })
    }
}

fn precedence(operator: &str) -> u8 {
    match operator {
        "|" => 1,
        "^" => 2,
        "&" => 3,
        "=" | "==" | "!=" => 4,
        "<" | "<=" | ">" | ">=" => 5,
        "<<" | ">>" => 6,
        "+" | "-" => 7,
        "*" | "/" | "%" => 8,
        _ => 0,
    }
}

#[derive(Clone, Copy)]
struct Token<'a> {
    text: &'a str,
    line: usize,
}

// O(B) time and space for B source bytes. Lines keep their original numbers.
fn tokenize<'a>(lines: impl Iterator<Item = (usize, &'a str)>) -> Vec<Token<'a>> {
    let mut tokens = Vec::new();
    for (line, mut text) in lines {
        loop {
            text = text.trim_start();
            let Some(first) = text.chars().next() else {
                break;
            };
            let is_word = |character: char| character.is_ascii_alphanumeric() || character == '_';
            let end = if is_word(first) {
                text.find(|character| !is_word(character))
                    .unwrap_or(text.len())
            } else {
                match text.as_bytes() {
                    [b'<', b'<' | b'=', ..] | [b'>', b'>' | b'=', ..] | [b'!' | b'=', b'=', ..] => {
                        2
                    }
                    _ => first.len_utf8(),
                }
            };
            let (token, rest) = text.split_at(end);
            tokens.push(Token { text: token, line });
            text = rest;
        }
        tokens.push(Token { text: "\n", line });
    }
    tokens
}

struct Parser<'a, 'columns> {
    tokens: Vec<Token<'a>>,
    next: usize,
    parsed_rows: usize,
    columns: &'columns [&'a str],
}

impl<'a> Parser<'a, '_> {
    fn peek(&self) -> &'a str {
        self.tokens.get(self.next).map_or("", |token| token.text)
    }

    fn take(&mut self) -> &'a str {
        let token = self.peek();
        self.next += usize::from(!token.is_empty());
        token
    }

    fn error(&self, message: impl std::fmt::Display) -> String {
        let token = self.tokens.get(self.next).or_else(|| self.tokens.last());
        format!("line {}: {message}", token.map_or(1, |token| token.line))
    }

    fn expect(&mut self, expected: &str) -> Result<(), String> {
        if self.peek() != expected {
            return Err(self.error(format_args!("expected '{expected}'")));
        }
        self.take();
        Ok(())
    }

    fn expression(&mut self) -> Result<Expression<'a>, String> {
        let end = self.next.saturating_add(MAX_EXPRESSION_TOKENS);
        self.expression_at(1, end)
    }

    fn expression_at(&mut self, minimum: u8, end: usize) -> Result<Expression<'a>, String> {
        if self.next >= end {
            return Err(self.error("test expression is too long"));
        }
        let token = self.take();
        let mut left = match token {
            "(" => {
                let expression = self.expression_at(1, end)?;
                self.expect(")")?;
                expression
            }
            "-" | "~" | "!" => {
                let expression = self.expression_at(9, end)?;
                Expression::Unary(token, Box::new(expression))
            }
            token => match number(token) {
                Some(value) => Expression::Integer(value as i64),
                None if identifier(token) => Expression::Variable(token),
                None => return Err(self.error(format_args!("invalid expression value '{token}'"))),
            },
        };
        loop {
            let operator = self.peek();
            let binding = precedence(operator);
            if binding < minimum {
                return Ok(left);
            }
            self.take();
            let right = self.expression_at(binding + 1, end)?;
            left = Expression::Binary(operator, Box::new(left), Box::new(right));
        }
    }

    fn constant(&mut self) -> Result<i64, String> {
        self.expression()?
            .eval(&[])
            .map_err(|error| self.error(error))
    }

    fn rows(&mut self, depth: usize) -> Result<Vec<Statement<'a>>, String> {
        if depth > MAX_NESTING {
            return Err(self.error("test loops are nested too deeply"));
        }
        let mut statements = Vec::new();
        loop {
            match self.peek() {
                "\n" => {
                    self.take();
                }
                "" if depth == 0 => return Ok(statements),
                "" => return Err(self.error("expected 'end loop'")),
                "end" if depth > 0 => {
                    self.take();
                    self.expect("loop")?;
                    return Ok(statements);
                }
                "end" => return Err(self.error("'end loop' without a matching 'loop'")),
                "loop" | "repeat" => {
                    let loop_block = self.take() == "loop";
                    self.expect("(")?;
                    let variable = if loop_block {
                        let name = self.take();
                        if !identifier(name) {
                            return Err(self.error("expected a loop variable"));
                        }
                        self.expect(",")?;
                        name
                    } else {
                        "n"
                    };
                    let iterations = self.constant()?;
                    if iterations > MAX_ITERATIONS {
                        return Err(self.error(format_args!("loop count exceeds {MAX_ITERATIONS}")));
                    }
                    self.expect(")")?;
                    let body = if loop_block {
                        self.rows(depth + 1)?
                    } else {
                        vec![self.row()?]
                    };
                    statements.push(Statement::Loop {
                        variable,
                        iterations,
                        body,
                    });
                }
                _ => statements.push(self.row()?),
            }
        }
    }

    fn row(&mut self) -> Result<Statement<'a>, String> {
        self.parsed_rows += 1;
        let step = self.parsed_rows;
        let mut cells = Vec::new();
        let mut width = 0;
        while !matches!(self.peek(), "" | "\n") {
            match self.take() {
                "bits" => {
                    self.expect("(")?;
                    let count = self.constant()?;
                    if !(1..=64).contains(&count) {
                        return Err(self.error("bits() width must be between 1 and 64"));
                    }
                    self.expect(",")?;
                    cells.push(Cell::Bits(count as u8, self.expression()?));
                    self.expect(")")?;
                    width += count as usize;
                }
                "(" => {
                    cells.push(Cell::Value(self.expression()?));
                    self.expect(")")?;
                    width += 1;
                }
                token @ ("C" | "c" | "X" | "x" | "Z" | "z") => {
                    let value = match token {
                        "C" | "c" => Value::Clock,
                        "X" | "x" => Value::Any,
                        _ => Value::HighImpedance,
                    };
                    cells.push(Cell::Special(value));
                    width += 1;
                }
                token => {
                    let value = if token == "-" {
                        number(self.take()).map(u64::wrapping_neg)
                    } else {
                        number(token)
                    };
                    let Some(value) = value else {
                        let pin = self.columns.get(width).copied().unwrap_or("extra column");
                        return Err(format!(
                            "step {step}: '{token}' is not a number for pin '{pin}'"
                        ));
                    };
                    cells.push(Cell::Value(Expression::Integer(value as i64)));
                    width += 1;
                }
            }
        }
        if width != self.columns.len() {
            return Err(format!(
                "step {step}: expected {} values, found {width}",
                self.columns.len()
            ));
        }
        self.take();
        Ok(Statement::Row(cells))
    }
}

fn identifier(word: &str) -> bool {
    let mut bytes = word.bytes();
    bytes
        .next()
        .is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
        && bytes.all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

// For B source bytes, parsing costs expected O(B) time and O(B) space.
// Loop bodies are stored once and expanded only when rows are run.
pub(super) fn parse_table(text: &str) -> Result<VectorTable<'_>, String> {
    let mut lines = text.lines().enumerate().filter_map(|(index, line)| {
        let content = line.split_once('#').map_or(line, |(before, _)| before);
        (!content.trim().is_empty()).then_some((index + 1, content))
    });
    let Some((_, header)) = lines.next() else {
        return Err("the test data is empty".into());
    };
    let columns: Vec<_> = header.split_whitespace().collect();
    let mut seen = HashSet::with_capacity(columns.len());
    for column in &columns {
        if !seen.insert(*column) {
            return Err(format!("column '{column}' appears twice"));
        }
    }
    let statements = Parser {
        tokens: tokenize(lines),
        next: 0,
        parsed_rows: 0,
        columns: &columns,
    }
    .rows(0)?;
    if statements.is_empty() {
        return Err("the test data has no rows".into());
    }
    Ok(VectorTable {
        columns,
        statements,
    })
}

type RowResult = Result<Option<VectorFailure>, String>;

struct Run<'a, F> {
    variables: Vec<(&'a str, i64)>,
    row: Vec<Value>,
    step: usize,
    visit: F,
}

impl<'a, F: FnMut(usize, &[Value]) -> RowResult> Run<'a, F> {
    // For V visited statements, K emitted cells and E evaluated expression nodes,
    // costs O(V + K + E * D) time and O(D + W) scratch, excluding visitor costs.
    // D is the maximum loop and expression nesting and W is the row width.
    fn execute(&mut self, statements: &[Statement<'a>]) -> RowResult {
        for statement in statements {
            match statement {
                Statement::Loop {
                    variable,
                    iterations,
                    body,
                } => {
                    if body.is_empty() {
                        continue;
                    }
                    let binding = self.variables.len();
                    self.variables.push((variable, 0));
                    for i in 0..*iterations {
                        self.variables[binding].1 = i;
                        if let Some(failure) = self.execute(body)? {
                            return Ok(Some(failure));
                        }
                    }
                    self.variables.pop();
                }
                Statement::Row(cells) => {
                    self.step = self.step.checked_add(1).ok_or("too many test rows")?;
                    self.row.clear();
                    for cell in cells {
                        let (expression, bit_count) = match cell {
                            Cell::Value(expression) => (expression, None),
                            Cell::Bits(count, expression) => (expression, Some(*count)),
                            Cell::Special(value) => {
                                self.row.push(*value);
                                continue;
                            }
                        };
                        let value = expression
                            .eval(&self.variables)
                            .map_err(|error| format!("step {}: {error}", self.step))?
                            as u64;
                        if let Some(count) = bit_count {
                            self.row.extend(
                                (0..count)
                                    .rev()
                                    .map(|bit| Value::Number((value >> bit) & 1)),
                            );
                        } else {
                            self.row.push(Value::Number(value));
                        }
                    }
                    if let Some(failure) = (self.visit)(self.step, &self.row)? {
                        return Ok(Some(failure));
                    }
                }
            }
        }
        Ok(None)
    }
}

impl VectorTable<'_> {
    pub(super) fn run(
        &self,
        visit: impl FnMut(usize, &[Value]) -> RowResult,
    ) -> Result<VectorOutcome, String> {
        let mut run = Run {
            variables: Vec::new(),
            row: Vec::with_capacity(self.columns.len()),
            step: 0,
            visit,
        };
        match run.execute(&self.statements)? {
            Some(failure) => Ok(VectorOutcome::Failed(failure)),
            None if run.step == 0 => Err("the test data has no rows".into()),
            None => Ok(VectorOutcome::Passed { steps: run.step }),
        }
    }
}
