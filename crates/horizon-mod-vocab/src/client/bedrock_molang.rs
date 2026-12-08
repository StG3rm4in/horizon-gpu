//! The Molang subset animation files may use: numbers, `+ - * /`, unary minus, parentheses,
//! `query.anim_time` or `q.anim_time` (seconds), `math.sin` and `math.cos` of degrees,
//! `math.abs`, `math.clamp(v, min, max)` and `math.lerp(a, b, t)`, names in any case. Anything
//! else, `;`, comparisons and other queries included, is not read.

/// The longest expression read, in bytes, which bounds how deep its tree is.
const MAX_LENGTH: usize = 1024;
/// How deep parentheses, calls and unary minuses nest.
const MAX_DEPTH: usize = 32;

/// An expression of the subset.
#[derive(Clone, Debug)]
pub(super) enum Expr {
    Number(f64),
    /// `query.anim_time`: the animation's time in seconds.
    Time,
    Negate(Box<Expr>),
    Binary(Operator, Box<Expr>, Box<Expr>),
    /// A function and its arguments, as many as it takes.
    Call(Function, Vec<Expr>),
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Operator {
    Add,
    Subtract,
    Multiply,
    Divide,
}

#[derive(Clone, Copy, Debug)]
pub(super) enum Function {
    Sin,
    Cos,
    Abs,
    Clamp,
    Lerp,
}

impl Expr {
    /// Whether it reads `query.anim_time`.
    pub(super) fn uses_time(&self) -> bool {
        match self {
            Self::Number(_) => false,
            Self::Time => true,
            Self::Negate(inner) => inner.uses_time(),
            Self::Binary(_, left, right) => left.uses_time() || right.uses_time(),
            Self::Call(_, arguments) => arguments.iter().any(Self::uses_time),
        }
    }

    /// Its value `time` seconds into the animation; infinite or NaN where the arithmetic is, as
    /// for a division by zero.
    pub(super) fn eval(&self, time: f64) -> f64 {
        match self {
            Self::Number(number) => *number,
            Self::Time => time,
            Self::Negate(inner) => -inner.eval(time),
            Self::Binary(operator, left, right) => {
                let (left, right) = (left.eval(time), right.eval(time));
                match operator {
                    Operator::Add => left + right,
                    Operator::Subtract => left - right,
                    Operator::Multiply => left * right,
                    Operator::Divide => left / right,
                }
            }
            Self::Call(function, arguments) => {
                let values: Vec<f64> = arguments.iter().map(|a| a.eval(time)).collect();
                match (function, values.as_slice()) {
                    (Function::Sin, [degrees]) => degrees.to_radians().sin(),
                    (Function::Cos, [degrees]) => degrees.to_radians().cos(),
                    (Function::Abs, [value]) => value.abs(),
                    // Not `f64::clamp`, which panics when min is above max.
                    (Function::Clamp, [value, min, max]) => value.max(*min).min(*max),
                    (Function::Lerp, [from, to, t]) => from + (to - from) * t,
                    // The parser gives each function its own number of arguments.
                    _ => f64::NAN,
                }
            }
        }
    }
}

/// `text` as an expression of the subset, or `None`.
pub(super) fn parse(text: &str) -> Option<Expr> {
    if text.len() > MAX_LENGTH {
        return None;
    }
    let mut parser = Parser {
        text: text.as_bytes(),
        at: 0,
        depth: 0,
    };
    let expr = parser.sum()?;
    parser.peek().is_none().then_some(expr)
}

/// A byte of a name such as `math.sin` or `query.anim_time`.
fn is_name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'.'
}

/// A recursive-descent parser over the expression's bytes: every token is ASCII.
struct Parser<'a> {
    text: &'a [u8],
    at: usize,
    depth: usize,
}

impl Parser<'_> {
    /// The next byte after any whitespace, not taken.
    fn peek(&mut self) -> Option<u8> {
        while self.text.get(self.at).is_some_and(u8::is_ascii_whitespace) {
            self.at += 1;
        }
        self.text.get(self.at).copied()
    }

    /// Takes `byte` if it comes next.
    fn eat(&mut self, byte: u8) -> bool {
        let found = self.peek() == Some(byte);
        if found {
            self.at += 1;
        }
        found
    }

    /// Bytes from the next one while `accept` holds, as text.
    fn take_while(&mut self, accept: impl Fn(u8) -> bool) -> Option<&str> {
        let start = self.at;
        while self.text.get(self.at).is_some_and(|byte| accept(*byte)) {
            self.at += 1;
        }
        std::str::from_utf8(self.text.get(start..self.at)?).ok()
    }

    /// Terms joined by `+` and `-`, from the left.
    fn sum(&mut self) -> Option<Expr> {
        let mut left = self.product()?;
        loop {
            let operator = match self.peek() {
                Some(b'+') => Operator::Add,
                Some(b'-') => Operator::Subtract,
                _ => return Some(left),
            };
            self.at += 1;
            let right = self.product()?;
            left = Expr::Binary(operator, Box::new(left), Box::new(right));
        }
    }

    /// Factors joined by `*` and `/`, from the left.
    fn product(&mut self) -> Option<Expr> {
        let mut left = self.unary()?;
        loop {
            let operator = match self.peek() {
                Some(b'*') => Operator::Multiply,
                Some(b'/') => Operator::Divide,
                _ => return Some(left),
            };
            self.at += 1;
            let right = self.unary()?;
            left = Expr::Binary(operator, Box::new(left), Box::new(right));
        }
    }

    /// A factor, after any unary minuses; every nesting passes here, so it bounds the depth.
    fn unary(&mut self) -> Option<Expr> {
        if self.depth >= MAX_DEPTH {
            return None;
        }
        self.depth += 1;
        let expr = if self.eat(b'-') {
            self.unary().map(|inner| Expr::Negate(Box::new(inner)))
        } else {
            self.primary()
        };
        self.depth -= 1;
        expr
    }

    /// A number, a parenthesised sum, `query.anim_time` or a call.
    fn primary(&mut self) -> Option<Expr> {
        match self.peek()? {
            b'(' => {
                self.at += 1;
                let inner = self.sum()?;
                self.eat(b')').then_some(inner)
            }
            b'0'..=b'9' | b'.' => {
                let number = self.take_while(|byte| byte.is_ascii_digit() || byte == b'.')?;
                number.parse().ok().map(Expr::Number)
            }
            b'a'..=b'z' | b'A'..=b'Z' | b'_' => {
                let name = self.take_while(is_name_byte)?.to_ascii_lowercase();
                let (function, arity) = match name.as_str() {
                    "query.anim_time" | "q.anim_time" => return Some(Expr::Time),
                    "math.sin" => (Function::Sin, 1),
                    "math.cos" => (Function::Cos, 1),
                    "math.abs" => (Function::Abs, 1),
                    "math.clamp" => (Function::Clamp, 3),
                    "math.lerp" => (Function::Lerp, 3),
                    _ => return None,
                };
                self.call(function, arity)
            }
            _ => None,
        }
    }

    /// A call's parenthesised arguments, exactly `arity` of them.
    fn call(&mut self, function: Function, arity: usize) -> Option<Expr> {
        if !self.eat(b'(') {
            return None;
        }
        let mut arguments = Vec::with_capacity(arity);
        loop {
            arguments.push(self.sum()?);
            if self.eat(b')') {
                break;
            }
            if !self.eat(b',') {
                return None;
            }
        }
        (arguments.len() == arity).then_some(Expr::Call(function, arguments))
    }
}
