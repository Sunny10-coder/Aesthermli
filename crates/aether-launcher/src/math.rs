//! Arithmetic and unit conversion for the launcher's inline answers.
//!
//! A hand-written recursive-descent parser: no `eval`, no dependencies, no code
//! execution. Percent expressions, constants, common functions and SI/imperial
//! conversions, including temperatures.

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn new(text: &str) -> Parser {
        Parser {
            chars: text.chars().collect(),
            pos: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.peek();
        if ch.is_some() {
            self.pos += 1;
        }
        ch
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(c) if c.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn expr(&mut self) -> Option<f64> {
        let mut value = self.term()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('+') => {
                    self.bump();
                    value += self.term()?;
                }
                Some('-') => {
                    self.bump();
                    value -= self.term()?;
                }
                _ => return Some(value),
            }
        }
    }

    fn term(&mut self) -> Option<f64> {
        let mut value = self.factor()?;
        loop {
            self.skip_ws();
            match self.peek() {
                Some('*') => {
                    self.bump();
                    value *= self.factor()?;
                }
                Some('/') => {
                    self.bump();
                    let rhs = self.factor()?;
                    if rhs == 0.0 {
                        return None;
                    }
                    value /= rhs;
                }
                Some('%') => {
                    // Percent modulo is ambiguous with the postfix percent above;
                    // AETHER treats % as percent only.
                    return None;
                }
                Some(c) if c.is_alphabetic() => {
                    // "of" as multiplication: "15% of 240", "10% of 50 + 2".
                    let save = self.pos;
                    let start = self.pos;
                    while matches!(self.peek(), Some(c) if c.is_alphanumeric()) {
                        self.pos += 1;
                    }
                    let word: String = self.chars[start..self.pos]
                        .iter()
                        .collect::<String>()
                        .to_lowercase();
                    if word == "of" {
                        value *= self.factor()?;
                    } else {
                        self.pos = save;
                        return Some(value);
                    }
                }
                _ => return Some(value),
            }
        }
    }

    fn factor(&mut self) -> Option<f64> {
        let base = self.unary()?;
        self.skip_ws();
        if self.peek() == Some('^') {
            self.bump();
            let exponent = self.factor()?;
            return Some(base.powf(exponent));
        }
        Some(base)
    }

    fn unary(&mut self) -> Option<f64> {
        self.skip_ws();
        match self.peek() {
            Some('-') => {
                self.bump();
                Some(-self.unary()?)
            }
            Some('+') => {
                self.bump();
                self.unary()
            }
            _ => self.primary(),
        }
    }

    fn primary(&mut self) -> Option<f64> {
        self.skip_ws();
        match self.peek()? {
            '(' => {
                self.bump();
                let value = self.expr()?;
                self.skip_ws();
                if self.bump()? != ')' {
                    return None;
                }
                Some(value)
            }
            c if c.is_ascii_digit() || c == '.' => {
                let start = self.pos;
                while matches!(self.peek(), Some(c) if c.is_ascii_digit() || c == '.') {
                    self.pos += 1;
                }
                let text: String = self.chars[start..self.pos].iter().collect();
                let mut value = text.parse::<f64>().ok()?;
                if self.peek() == Some('%') {
                    self.bump();
                    value /= 100.0;
                }
                Some(value)
            }
            c if c.is_alphabetic() => {
                let start = self.pos;
                while matches!(self.peek(), Some(c) if c.is_alphanumeric() || c == '_') {
                    self.pos += 1;
                }
                let name: String = self.chars[start..self.pos]
                    .iter()
                    .collect::<String>()
                    .to_lowercase();
                self.skip_ws();
                if self.peek() == Some('(') {
                    self.bump();
                    let first = self.expr()?;
                    self.skip_ws();
                    let value = if self.peek() == Some(',') {
                        self.bump();
                        let second = self.expr()?;
                        self.skip_ws();
                        match name.as_str() {
                            "min" => first.min(second),
                            "max" => first.max(second),
                            _ => return None,
                        }
                    } else {
                        match name.as_str() {
                            "sqrt" if first >= 0.0 => first.sqrt(),
                            "abs" => first.abs(),
                            "round" => first.round(),
                            "floor" => first.floor(),
                            "ceil" => first.ceil(),
                            "sin" => first.to_radians().sin(),
                            "cos" => first.to_radians().cos(),
                            "tan" => first.to_radians().tan(),
                            "ln" if first > 0.0 => first.ln(),
                            "log" if first > 0.0 => first.log10(),
                            _ => return None,
                        }
                    };
                    self.skip_ws();
                    if self.bump()? != ')' {
                        return None;
                    }
                    Some(value)
                } else {
                    match name.as_str() {
                        "pi" => Some(std::f64::consts::PI),
                        "tau" => Some(std::f64::consts::TAU),
                        "e" => Some(std::f64::consts::E),
                        _ => None,
                    }
                }
            }
            _ => None,
        }
    }
}

/// Evaluates an expression, returning `None` for anything that is not valid
/// arithmetic or does not produce a finite result.
pub fn evaluate(input: &str) -> Option<f64> {
    let text = input.trim().trim_start_matches('=').trim();
    if text.is_empty() {
        return None;
    }
    let mut parser = Parser::new(text);
    let value = parser.expr()?;
    parser.skip_ws();
    if parser.pos != parser.chars.len() {
        return None;
    }
    if value.is_finite() {
        Some(value)
    } else {
        None
    }
}

/// Human formatting: no trailing zeros, scientific notation only at extremes.
pub fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_string();
    }
    if value == 0.0 {
        return "0".to_string();
    }
    let abs = value.abs();
    if abs >= 1e12 || abs < 1e-6 {
        return format!("{value:.6e}");
    }
    let text = format!("{value:.10}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.').to_string();
    if trimmed.is_empty() || trimmed == "-" {
        "0".to_string()
    } else {
        trimmed
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Dimension {
    Length,
    Mass,
    Data,
    Time,
}

/// Factor to the base unit of its dimension.
fn unit(unit: &str) -> Option<(Dimension, f64)> {
    let u = unit.trim().trim_end_matches('s').to_lowercase();
    let entry = match u.as_str() {
        "mm" | "millimeter" | "millimetre" => (Dimension::Length, 0.001),
        "cm" | "centimeter" | "centimetre" => (Dimension::Length, 0.01),
        "m" | "meter" | "metre" => (Dimension::Length, 1.0),
        "km" | "kilometer" | "kilometre" => (Dimension::Length, 1000.0),
        "in" | "inch" => (Dimension::Length, 0.0254),
        "ft" | "foot" | "feet" => (Dimension::Length, 0.3048),
        "yd" | "yard" => (Dimension::Length, 0.9144),
        "mi" | "mile" => (Dimension::Length, 1609.344),
        "mg" => (Dimension::Mass, 0.001),
        "g" | "gram" => (Dimension::Mass, 1.0),
        "kg" | "kilogram" => (Dimension::Mass, 1000.0),
        "oz" | "ounce" => (Dimension::Mass, 28.349_523_125),
        "lb" | "pound" => (Dimension::Mass, 453.592_37),
        "t" | "tonne" => (Dimension::Mass, 1_000_000.0),
        "b" | "byte" => (Dimension::Data, 1.0),
        "kb" | "kilobyte" => (Dimension::Data, 1024.0),
        "mb" | "megabyte" => (Dimension::Data, 1024.0 * 1024.0),
        "gb" | "gigabyte" => (Dimension::Data, 1024.0 * 1024.0 * 1024.0),
        "tb" | "terabyte" => (Dimension::Data, 1024.0 * 1024.0 * 1024.0 * 1024.0),
        "ms" | "millisecond" => (Dimension::Time, 0.001),
        "s" | "sec" | "second" => (Dimension::Time, 1.0),
        "min" | "minute" => (Dimension::Time, 60.0),
        "h" | "hr" | "hour" => (Dimension::Time, 3600.0),
        "d" | "day" => (Dimension::Time, 86_400.0),
        "wk" | "week" => (Dimension::Time, 604_800.0),
        _ => return None,
    };
    Some(entry)
}

fn temp_to_celsius(value: f64, unit: &str) -> Option<f64> {
    match unit.trim().to_lowercase().trim_end_matches('s') {
        "c" | "celsius" | "centigrade" => Some(value),
        "f" | "fahrenheit" => Some((value - 32.0) * 5.0 / 9.0),
        "k" | "kelvin" => Some(value - 273.15),
        _ => None,
    }
}

fn celsius_to_temp(value: f64, unit: &str) -> Option<f64> {
    match unit.trim().to_lowercase().trim_end_matches('s') {
        "c" | "celsius" | "centigrade" => Some(value),
        "f" | "fahrenheit" => Some(value * 9.0 / 5.0 + 32.0),
        "k" | "kelvin" => Some(value + 273.15),
        _ => None,
    }
}

/// Converts `"10 km to mi"`, `"72 f to c"`, `"2 gb in mb"`. Returns the display
/// string with the target unit.
pub fn convert_units(input: &str) -> Option<String> {
    let text = input.trim();
    let lower = text.to_lowercase();
    let (left, right) = if let Some((l, _)) = lower.split_once(" to ") {
        (&text[..l.len()], &text[l.len() + 4..])
    } else if let Some((l, _)) = lower.split_once(" in ") {
        (&text[..l.len()], &text[l.len() + 4..])
    } else {
        return None;
    };
    let mut parts = left.split_whitespace();
    let value: f64 = parts.next()?.parse().ok()?;
    let source = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let target = right.trim();
    if target.is_empty() || target.split_whitespace().count() != 1 {
        return None;
    }

    if let Some(celsius) = temp_to_celsius(value, source) {
        if let Some(out) = celsius_to_temp(celsius, target) {
            return Some(format!("{} {}", format_number(out), target.to_lowercase()));
        }
    }

    let (dim_a, factor_a) = unit(source)?;
    let (dim_b, factor_b) = unit(target)?;
    if dim_a != dim_b {
        return None;
    }
    let result = value * factor_a / factor_b;
    Some(format!(
        "{} {}",
        format_number(result),
        target.trim().to_lowercase()
    ))
}

/// True when the text contains an operator or function, so the router can decide
/// whether an expression is worth evaluating.
pub fn looks_like_math(text: &str) -> bool {
    let t = text.trim().trim_start_matches('=');
    let has_digit = t.chars().any(|c| c.is_ascii_digit());
    let has_operator = t.chars().any(|c| matches!(c, '+' | '*' | '/' | '^' | '%'))
        || t.contains(" - ")
        || t.starts_with('-');
    let has_function = [
        "sqrt", "abs", "round", "floor", "ceil", "sin", "cos", "tan", "ln(", "log", "pi",
    ]
    .iter()
    .any(|f| t.to_lowercase().contains(f));
    has_digit && (has_operator || has_function)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_arithmetic_with_precedence() {
        assert_eq!(evaluate("2+2"), Some(4.0));
        assert_eq!(evaluate("2 + 3 * 4"), Some(14.0));
        assert_eq!(evaluate("(2 + 3) * 4"), Some(20.0));
        assert_eq!(evaluate("2^10"), Some(1024.0));
        assert_eq!(evaluate("-3 * -2"), Some(6.0));
        assert_eq!(evaluate("=1/2"), Some(0.5));
        assert!((evaluate("sqrt(2)").unwrap() - std::f64::consts::SQRT_2).abs() < 1e-6);
        assert_eq!(evaluate("max(4, 9)"), Some(9.0));
    }

    #[test]
    fn handles_percentages() {
        assert_eq!(evaluate("15% of 240"), Some(36.0));
        assert_eq!(evaluate("200 * 15%"), Some(30.0));
        assert_eq!(evaluate("240 - 10% of 240"), Some(216.0));
    }

    #[test]
    fn rejects_garbage_instead_of_guessing() {
        assert_eq!(evaluate("2 +"), None);
        assert_eq!(evaluate("hello"), None);
        assert_eq!(evaluate("1/0"), None);
        assert_eq!(evaluate("(1+2"), None);
        assert_eq!(evaluate("sqrt(-4)"), None);
        assert_eq!(evaluate(""), None);
    }

    #[test]
    fn formats_numbers_cleanly() {
        assert_eq!(format_number(4.0), "4");
        assert_eq!(format_number(0.300_000_000_000_000_04), "0.3");
        assert_eq!(format_number(-2.5), "-2.5");
    }

    #[test]
    fn converts_length_and_data() {
        assert_eq!(
            convert_units("10 km to mi").as_deref(),
            Some("6.2137119224 mi")
        );
        assert_eq!(convert_units("2 gb in mb").as_deref(), Some("2048 mb"));
        assert_eq!(convert_units("100 cm to m").as_deref(), Some("1 m"));
        assert_eq!(
            convert_units("1 mile to km").as_deref(),
            Some("1.609344 km")
        );
    }

    #[test]
    fn converts_temperatures() {
        assert_eq!(convert_units("100 c to f").as_deref(), Some("212 f"));
        assert_eq!(convert_units("32 f to c").as_deref(), Some("0 c"));
        assert_eq!(convert_units("0 c to k").as_deref(), Some("273.15 k"));
    }

    #[test]
    fn refuses_mismatched_or_malformed_conversions() {
        assert_eq!(convert_units("10 km to kg"), None);
        assert_eq!(convert_units("10 km"), None);
        assert_eq!(convert_units("abc km to mi"), None);
        assert_eq!(convert_units("10 km to"), None);
    }

    #[test]
    fn math_detection_is_conservative() {
        assert!(looks_like_math("2+2"));
        assert!(looks_like_math("sqrt(144)"));
        assert!(looks_like_math("10*3"));
        assert!(!looks_like_math("notes"));
        assert!(!looks_like_math("project 2024"));
    }
}
