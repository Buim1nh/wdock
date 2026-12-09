//! Launcher calculator: arithmetic, functions and unit conversions typed into
//! the search field ("2^10", "sqrt(2)*3", "15% of 80", "120 + 10%",
//! "5 km to mi", "72 f in c", "255 to hex", "1.5 gb to mb").
//!
//! Plain numbers and app-like text ("7zip", "2048") are not answered, so the
//! calculator only shows up when the query is clearly a calculation.

use std::f64::consts::{E, PI, TAU};

#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    /// Shown in the launcher, e.g. "1,234.5" or "8.04672 km".
    pub display: String,
    /// Copied on Enter, without grouping separators.
    pub copy: String,
}

/// Evaluates `query`, or `None` when it is not a calculation.
pub fn evaluate(query: &str) -> Option<Answer> {
    let query = query.trim().trim_start_matches('=').trim();
    if query.is_empty() || !query.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if let Some(answer) = convert(query) {
        return Some(answer);
    }
    let tokens = tokenize(query)?;
    if !is_calculation(&tokens) {
        return None;
    }
    let mut parser = Parser { tokens: &tokens, pos: 0 };
    let value = parser.expression()?.value;
    if parser.pos != tokens.len() || !value.is_finite() {
        return None;
    }
    Some(Answer { display: format_number(value, true), copy: format_number(value, false) })
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f64),
    /// A literal written in hex or binary, which is worth answering alone.
    Based(f64),
    Ident(String),
    Op(char),
    Open,
    Close,
}

fn tokenize(text: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' => i += 1,
            '0' if matches!(chars.get(i + 1), Some('x' | 'X' | 'b' | 'B')) => {
                let radix = if matches!(chars[i + 1], 'x' | 'X') { 16 } else { 2 };
                let start = i + 2;
                let mut end = start;
                while end < chars.len() && (chars[end].is_digit(radix) || chars[end] == '_') {
                    end += 1;
                }
                let digits: String = chars[start..end].iter().filter(|&&c| c != '_').collect();
                tokens.push(Token::Based(u64::from_str_radix(&digits, radix).ok()? as f64));
                i = end;
            }
            c if c.is_ascii_digit() || c == '.' || c == ',' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.' || chars[i] == ',' || chars[i] == '_') {
                    i += 1;
                }
                // Scientific notation: 1e3, 2.5E-4.
                if i + 1 < chars.len() && matches!(chars[i], 'e' | 'E') {
                    let sign = usize::from(matches!(chars[i + 1], '+' | '-'));
                    if chars.get(i + 1 + sign).is_some_and(|c| c.is_ascii_digit()) {
                        i += 1 + sign;
                        while i < chars.len() && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                tokens.push(Token::Num(parse_number(&chars[start..i].iter().collect::<String>())?));
            }
            c if c.is_alphabetic() || c == 'π' => {
                let start = i;
                while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == 'π') {
                    i += 1;
                }
                tokens.push(Token::Ident(chars[start..i].iter().collect::<String>().to_lowercase()));
            }
            '*' if chars.get(i + 1) == Some(&'*') => {
                tokens.push(Token::Op('^'));
                i += 2;
            }
            '+' | '-' | '*' | '/' | '^' | '%' | '!' | '×' | '÷' | '−' => {
                tokens.push(Token::Op(match c {
                    '×' => '*',
                    '÷' => '/',
                    '−' => '-',
                    c => c,
                }));
                i += 1;
            }
            '(' => {
                tokens.push(Token::Open);
                i += 1;
            }
            ')' => {
                tokens.push(Token::Close);
                i += 1;
            }
            _ => return None,
        }
    }
    Some(tokens)
}

/// Accepts "1,234.5", "1.234,5", "3,14" and "1_000". A lone comma followed by
/// exactly three digits is a thousands separator, otherwise a decimal one.
fn parse_number(raw: &str) -> Option<f64> {
    let raw = raw.replace('_', "");
    let (dots, commas) = (raw.matches('.').count(), raw.matches(',').count());
    let normalized = match (dots, commas) {
        (_, 0) if dots <= 1 => raw,
        (0, c) if c > 1 => raw.replace(',', ""),
        (0, 1) => {
            let after = raw.split(',').nth(1)?;
            if after.len() == 3 { raw.replace(',', "") } else { raw.replace(',', ".") }
        }
        (1, _) if raw.rfind('.') > raw.rfind(',') => raw.replace(',', ""),
        (_, 1) if raw.rfind(',') > raw.rfind('.') => raw.replace('.', "").replace(',', "."),
        (_, 0) => raw.replace('.', ""),
        _ => return None,
    };
    if normalized.starts_with('.') && normalized.len() == 1 {
        return None;
    }
    normalized.parse().ok()
}

/// An operator, function or base literal; a bare number is not a calculation.
fn is_calculation(tokens: &[Token]) -> bool {
    let operators = tokens.iter().any(|t| match t {
        Token::Op('-') => !matches!(tokens.first(), Some(Token::Op('-'))) || tokens.len() > 2,
        Token::Op(_) | Token::Open | Token::Based(_) => true,
        _ => false,
    });
    let idents_known = tokens.iter().all(|t| match t {
        Token::Ident(name) => constant(name).is_some() || FUNCTIONS.iter().any(|(f, _)| f == name) || matches!(name.as_str(), "of" | "mod" | "x"),
        _ => true,
    });
    let names = tokens.iter().any(|t| matches!(t, Token::Ident(_)));
    idents_known && (operators || names)
}

fn constant(name: &str) -> Option<f64> {
    match name {
        "pi" | "π" => Some(PI),
        "e" => Some(E),
        "tau" => Some(TAU),
        _ => None,
    }
}

type Function = fn(f64) -> f64;

const FUNCTIONS: &[(&str, Function)] = &[
    ("sqrt", f64::sqrt),
    ("cbrt", f64::cbrt),
    ("abs", f64::abs),
    ("sin", f64::sin),
    ("cos", f64::cos),
    ("tan", f64::tan),
    ("asin", f64::asin),
    ("acos", f64::acos),
    ("atan", f64::atan),
    ("ln", f64::ln),
    ("log", f64::log10),
    ("log2", f64::log2),
    ("exp", f64::exp),
    ("round", f64::round),
    ("floor", f64::floor),
    ("ceil", f64::ceil),
];

#[derive(Clone, Copy)]
struct Value {
    value: f64,
    /// Ends in "%" at this level, so "a + b%" adds b percent of a.
    percent: bool,
}

impl Value {
    fn plain(value: f64) -> Self {
        Self { value, percent: false }
    }
}

struct Parser<'a> {
    tokens: &'a [Token],
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn eat(&mut self, token: &Token) -> bool {
        let found = self.peek() == Some(token);
        self.pos += usize::from(found);
        found
    }

    fn expression(&mut self) -> Option<Value> {
        let mut left = self.term()?;
        loop {
            let op = match self.peek() {
                Some(Token::Op(op @ ('+' | '-'))) => *op,
                _ => return Some(left),
            };
            self.pos += 1;
            let right = self.term()?;
            let amount = if right.percent { left.value * right.value } else { right.value };
            left = Value::plain(if op == '+' { left.value + amount } else { left.value - amount });
        }
    }

    fn term(&mut self) -> Option<Value> {
        let mut left = self.unary()?;
        loop {
            let op = match self.peek() {
                Some(Token::Op(op @ ('*' | '/'))) => *op,
                Some(Token::Ident(name)) if name == "mod" => 'm',
                Some(Token::Ident(name)) if name == "x" || name == "of" => '*',
                // Implicit multiplication: 2pi, 3(4+1), (1+1)(2+2).
                Some(Token::Open | Token::Num(_) | Token::Based(_)) => 'i',
                Some(Token::Ident(name)) if constant(name).is_some() || FUNCTIONS.iter().any(|(f, _)| f == name) => 'i',
                _ => return Some(left),
            };
            if op != 'i' {
                self.pos += 1;
            }
            let right = self.unary()?;
            left = Value {
                value: match op {
                    '/' => left.value / right.value,
                    'm' => left.value.rem_euclid(right.value),
                    _ => left.value * right.value,
                },
                // "15% of 80" is a plain product; "120 + 10% * 2" keeps the percent.
                percent: left.percent && right.percent,
            };
        }
    }

    fn unary(&mut self) -> Option<Value> {
        if self.eat(&Token::Op('-')) {
            let inner = self.unary()?;
            return Some(Value { value: -inner.value, percent: inner.percent });
        }
        if self.eat(&Token::Op('+')) {
            return self.unary();
        }
        self.power()
    }

    fn power(&mut self) -> Option<Value> {
        let base = self.postfix()?;
        if self.eat(&Token::Op('^')) {
            let exponent = self.unary()?;
            return Some(Value::plain(base.value.powf(exponent.value)));
        }
        Some(base)
    }

    fn postfix(&mut self) -> Option<Value> {
        let mut value = self.atom()?;
        loop {
            if self.eat(&Token::Op('%')) {
                value = Value { value: value.value / 100.0, percent: true };
            } else if self.eat(&Token::Op('!')) {
                value = Value::plain(factorial(value.value)?);
            } else {
                return Some(value);
            }
        }
    }

    fn atom(&mut self) -> Option<Value> {
        let token = self.peek()?.clone();
        self.pos += 1;
        match token {
            Token::Num(n) | Token::Based(n) => Some(Value::plain(n)),
            Token::Open => {
                let inner = self.expression()?;
                // A missing ")" at the end is forgiven while typing.
                if !self.eat(&Token::Close) && self.pos < self.tokens.len() {
                    return None;
                }
                Some(Value::plain(inner.value))
            }
            Token::Ident(name) => {
                if let Some(value) = constant(&name) {
                    return Some(Value::plain(value));
                }
                let (_, function) = FUNCTIONS.iter().find(|(f, _)| *f == name)?;
                let argument = self.postfix_or_unary()?;
                Some(Value::plain(function(argument.value)))
            }
            _ => None,
        }
    }

    /// A function argument: "sqrt(2)", "sqrt 2", "sin -1".
    fn postfix_or_unary(&mut self) -> Option<Value> {
        if matches!(self.peek(), Some(Token::Op('-' | '+'))) { self.unary() } else { self.power() }
    }
}

fn factorial(n: f64) -> Option<f64> {
    if n < 0.0 || n.fract() != 0.0 || n > 170.0 {
        return None;
    }
    Some((1..=n as u64).fold(1.0, |acc, k| acc * k as f64))
}

// ---- unit conversion ----

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Length,
    Mass,
    Time,
    Data,
    Volume,
    Speed,
    Area,
    Temperature,
}

/// (names, kind, factor to the kind's base unit). The first name is shown.
const UNITS: &[(&[&str], Kind, f64)] = &[
    (&["mm", "millimeter", "millimeters", "millimetre", "millimetres"], Kind::Length, 0.001),
    (&["cm", "centimeter", "centimeters", "centimetre", "centimetres"], Kind::Length, 0.01),
    (&["m", "meter", "meters", "metre", "metres"], Kind::Length, 1.0),
    (&["km", "kilometer", "kilometers", "kilometre", "kilometres"], Kind::Length, 1000.0),
    (&["in", "inch", "inches", "\""], Kind::Length, 0.0254),
    (&["ft", "foot", "feet", "'"], Kind::Length, 0.3048),
    (&["yd", "yard", "yards"], Kind::Length, 0.9144),
    (&["mi", "mile", "miles"], Kind::Length, 1609.344),
    (&["nmi", "nauticalmile"], Kind::Length, 1852.0),
    (&["mg", "milligram", "milligrams"], Kind::Mass, 0.001),
    (&["g", "gram", "grams"], Kind::Mass, 1.0),
    (&["kg", "kilogram", "kilograms", "kilo", "kilos"], Kind::Mass, 1000.0),
    (&["t", "tonne", "tonnes", "ton", "tons"], Kind::Mass, 1_000_000.0),
    (&["oz", "ounce", "ounces"], Kind::Mass, 28.349523125),
    (&["lb", "lbs", "pound", "pounds"], Kind::Mass, 453.59237),
    (&["ms", "millisecond", "milliseconds"], Kind::Time, 0.001),
    (&["s", "sec", "second", "seconds"], Kind::Time, 1.0),
    (&["min", "minute", "minutes"], Kind::Time, 60.0),
    (&["h", "hr", "hour", "hours"], Kind::Time, 3600.0),
    (&["day", "days", "d"], Kind::Time, 86400.0),
    (&["week", "weeks", "wk"], Kind::Time, 604800.0),
    (&["year", "years", "yr"], Kind::Time, 31_557_600.0),
    (&["b", "byte", "bytes"], Kind::Data, 1.0),
    (&["kb", "kilobyte", "kilobytes"], Kind::Data, 1e3),
    (&["mb", "megabyte", "megabytes"], Kind::Data, 1e6),
    (&["gb", "gigabyte", "gigabytes"], Kind::Data, 1e9),
    (&["tb", "terabyte", "terabytes"], Kind::Data, 1e12),
    (&["kib", "kibibyte"], Kind::Data, 1024.0),
    (&["mib", "mebibyte"], Kind::Data, 1_048_576.0),
    (&["gib", "gibibyte"], Kind::Data, 1_073_741_824.0),
    (&["tib", "tebibyte"], Kind::Data, 1_099_511_627_776.0),
    (&["bit", "bits"], Kind::Data, 0.125),
    (&["ml", "milliliter", "milliliters", "millilitre"], Kind::Volume, 0.001),
    (&["l", "liter", "liters", "litre", "litres"], Kind::Volume, 1.0),
    (&["gal", "gallon", "gallons"], Kind::Volume, 3.785411784),
    (&["floz", "fluidounce"], Kind::Volume, 0.0295735295625),
    (&["cup", "cups"], Kind::Volume, 0.2365882365),
    (&["km/h", "kmh", "kph"], Kind::Speed, 1.0 / 3.6),
    (&["m/s", "mps"], Kind::Speed, 1.0),
    (&["mph"], Kind::Speed, 0.44704),
    (&["kn", "knot", "knots"], Kind::Speed, 0.514444),
    (&["m2", "m²", "sqm"], Kind::Area, 1.0),
    (&["km2", "km²"], Kind::Area, 1e6),
    (&["ft2", "ft²", "sqft"], Kind::Area, 0.09290304),
    (&["ha", "hectare", "hectares"], Kind::Area, 10_000.0),
    (&["acre", "acres"], Kind::Area, 4046.8564224),
    (&["c", "°c", "celsius"], Kind::Temperature, 0.0),
    (&["f", "°f", "fahrenheit"], Kind::Temperature, 1.0),
    (&["k", "kelvin"], Kind::Temperature, 2.0),
];

fn unit(name: &str) -> Option<(&'static str, Kind, f64)> {
    let name = name.trim().to_lowercase();
    UNITS.iter().find(|(names, _, _)| names.contains(&name.as_str())).map(|(names, kind, factor)| (names[0], *kind, *factor))
}

fn to_celsius(value: f64, unit: f64) -> f64 {
    match unit as u8 {
        1 => (value - 32.0) * 5.0 / 9.0,
        2 => value - 273.15,
        _ => value,
    }
}

fn from_celsius(value: f64, unit: f64) -> f64 {
    match unit as u8 {
        1 => value * 9.0 / 5.0 + 32.0,
        2 => value + 273.15,
        _ => value,
    }
}

/// "<amount> <unit> to|in|as|-> <unit>", or "<number> to hex|bin|oct|dec".
fn convert(query: &str) -> Option<Answer> {
    let lower = query.to_lowercase();
    let (left, right) = [" to ", " in ", " as ", "->", "=>"].iter().find_map(|sep| lower.rsplit_once(sep))?;
    let (left, right) = (left.trim(), right.trim());

    if let Some(radix) = match right {
        "hex" | "hexadecimal" => Some(16),
        "bin" | "binary" => Some(2),
        "oct" | "octal" => Some(8),
        "dec" | "decimal" => Some(10),
        _ => None,
    } {
        let tokens = tokenize(left)?;
        let mut parser = Parser { tokens: &tokens, pos: 0 };
        let value = parser.expression()?.value;
        if parser.pos != tokens.len() || value.fract() != 0.0 || value.abs() > u64::MAX as f64 {
            return None;
        }
        let n = value as i128;
        let (sign, magnitude) = if n < 0 { ("-", n.unsigned_abs()) } else { ("", n as u128) };
        let text = match radix {
            16 => format!("{sign}0x{magnitude:X}"),
            2 => format!("{sign}0b{magnitude:b}"),
            8 => format!("{sign}0o{magnitude:o}"),
            _ => format!("{sign}{magnitude}"),
        };
        return Some(Answer { display: text.clone(), copy: text });
    }

    let (to_name, to_kind, to_factor) = unit(right)?;
    // The unit is the trailing alphabetic part: "5km", "5 km", "2.5 m/s".
    let split = left
        .char_indices()
        .rev()
        .take_while(|(_, c)| !(c.is_ascii_digit() || *c == ')' || *c == ' '))
        .last()
        .map(|(i, _)| i)?;
    let (amount, from) = left.split_at(split);
    let (_, from_kind, from_factor) = unit(from)?;
    if from_kind != to_kind {
        return None;
    }
    let amount = if amount.trim().is_empty() {
        return None;
    } else {
        let tokens = tokenize(amount.trim())?;
        let mut parser = Parser { tokens: &tokens, pos: 0 };
        let value = parser.expression()?.value;
        (parser.pos == tokens.len()).then_some(value)?
    };
    let value = if to_kind == Kind::Temperature {
        from_celsius(to_celsius(amount, from_factor), to_factor)
    } else {
        amount * from_factor / to_factor
    };
    if !value.is_finite() {
        return None;
    }
    let shown_unit = match to_name {
        "c" => "°C",
        "f" => "°F",
        "k" => "K",
        name => name,
    };
    Some(Answer { display: format!("{} {shown_unit}", format_number(value, true)), copy: format_number(value, false) })
}

// ---- formatting ----

/// Up to 12 significant digits, trailing zeros trimmed; scientific notation
/// for very large or small magnitudes.
pub fn format_number(value: f64, grouped: bool) -> String {
    if value == 0.0 {
        return "0".into();
    }
    let magnitude = value.abs();
    if !(1e-9..1e15).contains(&magnitude) {
        let text = format!("{value:.6e}");
        let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
        let mantissa = mantissa.trim_end_matches('0').trim_end_matches('.');
        return format!("{mantissa}e{exponent}");
    }
    let decimals = (11 - magnitude.log10().floor() as i32).clamp(0, 12) as usize;
    let text = format!("{value:.decimals$}");
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').to_owned() } else { text };
    if !grouped {
        return text;
    }
    let (sign, rest) = text.strip_prefix('-').map_or(("", text.as_str()), |r| ("-", r));
    let (int, frac) = rest.split_once('.').map_or((rest, None), |(i, f)| (i, Some(f)));
    let mut out = String::with_capacity(text.len() + int.len() / 3);
    for (i, c) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    match frac {
        Some(f) => format!("{sign}{out}.{f}"),
        None => format!("{sign}{out}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval(q: &str) -> Option<String> {
        evaluate(q).map(|a| a.copy)
    }

    #[test]
    fn arithmetic_and_precedence() {
        assert_eq!(eval("1+2*3").as_deref(), Some("7"));
        assert_eq!(eval("(1+2)*3").as_deref(), Some("9"));
        assert_eq!(eval("2^10").as_deref(), Some("1024"));
        assert_eq!(eval("2**3**2").as_deref(), Some("512"), "power is right associative");
        assert_eq!(eval("-2^2").as_deref(), Some("-4"));
        assert_eq!(eval("10/4").as_deref(), Some("2.5"));
        assert_eq!(eval("7 mod 3").as_deref(), Some("1"));
        assert_eq!(eval("5!").as_deref(), Some("120"));
        assert_eq!(eval("2pi").map(|s| s[..6].to_owned()).as_deref(), Some("6.2831"));
        assert_eq!(eval("3(4+1)").as_deref(), Some("15"));
        assert_eq!(eval("sqrt(16)+1").as_deref(), Some("5"));
        assert_eq!(eval("sqrt 2 * sqrt 2").as_deref(), Some("2"));
        assert_eq!(eval("0.1+0.2").as_deref(), Some("0.3"));
        assert_eq!(eval("3 × 4 ÷ 2").as_deref(), Some("6"));
        assert_eq!(eval("=2+2").as_deref(), Some("4"));
        assert_eq!(eval("(2+3").as_deref(), Some("5"), "unclosed paren while typing");
    }

    #[test]
    fn percentages() {
        assert_eq!(eval("15% of 80").as_deref(), Some("12"));
        assert_eq!(eval("120 + 10%").as_deref(), Some("132"));
        assert_eq!(eval("200 - 25%").as_deref(), Some("150"));
        assert_eq!(eval("50%").as_deref(), Some("0.5"));
    }

    #[test]
    fn numbers_in_several_notations() {
        assert_eq!(eval("1,234.5 * 2").as_deref(), Some("2469"));
        assert_eq!(eval("3,5 * 2").as_deref(), Some("7"), "decimal comma");
        assert_eq!(eval("1.234,5 + 0").as_deref(), Some("1234.5"));
        assert_eq!(eval("0xff").as_deref(), Some("255"));
        assert_eq!(eval("0b1010 + 1").as_deref(), Some("11"));
        assert_eq!(eval("1e3 + 1").as_deref(), Some("1001"));
    }

    #[test]
    fn not_a_calculation() {
        for query in ["", "42", "-3", "chrome", "7zip", "2048", "e", "pi", "word 2", "office 365", "1+", "x264", "c++"] {
            assert_eq!(eval(query), None, "{query:?}");
        }
    }

    #[test]
    fn unit_conversions() {
        assert_eq!(eval("5 km to mi").map(|s| s[..5].to_owned()).as_deref(), Some("3.106"));
        assert_eq!(eval("1 mi in km").as_deref(), Some("1.609344"));
        assert_eq!(eval("100 c to f").as_deref(), Some("212"));
        assert_eq!(eval("32°f in °c").as_deref(), Some("0"));
        assert_eq!(eval("0 k to c").as_deref(), Some("-273.15"));
        assert_eq!(eval("1.5 gb to mb").as_deref(), Some("1500"));
        assert_eq!(eval("1 gib to mib").as_deref(), Some("1024"));
        assert_eq!(eval("2h to min").as_deref(), Some("120"));
        assert_eq!(eval("100 km/h to mph").map(|s| s[..5].to_owned()).as_deref(), Some("62.13"));
        assert_eq!(eval("2*3 kg to g").as_deref(), Some("6000"));
        assert!(evaluate("72 f to c").unwrap().display.ends_with("°C"));
        assert_eq!(eval("5 kg to km"), None, "different kinds");
    }

    #[test]
    fn base_conversions() {
        assert_eq!(eval("255 to hex").as_deref(), Some("0xFF"));
        assert_eq!(eval("10 in bin").as_deref(), Some("0b1010"));
        assert_eq!(eval("0xff to dec").as_deref(), Some("255"));
        assert_eq!(eval("8 to oct").as_deref(), Some("0o10"));
        assert_eq!(eval("1.5 to hex"), None);
    }

    #[test]
    fn formatting() {
        assert_eq!(format_number(1234567.891, true), "1,234,567.891");
        assert_eq!(format_number(-1234.0, true), "-1,234");
        assert_eq!(format_number(1.0 / 3.0, false), "0.333333333333");
        assert_eq!(format_number(1e20, false), "1e20");
        assert_eq!(format_number(2.5e-12, false), "2.5e-12");
        assert_eq!(evaluate("1000*1000").unwrap().display, "1,000,000");
    }
}
