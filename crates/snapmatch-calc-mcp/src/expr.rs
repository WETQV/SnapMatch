//! Разбор и вычисление выражений: рекурсивный спуск, без eval и без внешних библиотек.

const MAX_LEN: usize = 1000;
const MAX_DEPTH: usize = 64;

struct Parser<'a> {
    s: &'a [u8],
    pos: usize,
    depth: usize,
}

pub fn eval(input: &str) -> Result<f64, String> {
    let input = input.trim();
    if input.is_empty() {
        return Err("пустое выражение".into());
    }
    if input.len() > MAX_LEN {
        return Err(format!("выражение длиннее {MAX_LEN} символов"));
    }
    let mut p = Parser {
        s: input.as_bytes(),
        pos: 0,
        depth: 0,
    };
    let v = p.sum()?;
    p.ws();
    if p.pos < p.s.len() {
        return Err(format!(
            "лишнее в позиции {}: «{}»",
            p.pos + 1,
            &input[p.pos..]
        ));
    }
    if v.is_finite() {
        Ok(v)
    } else {
        Err("результат не число (деление на ноль или переполнение)".into())
    }
}

/// Целые без «.0», дробные без хвоста шума.
pub fn format(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        return format!("{v:.0}");
    }
    let s = format!("{v:.12}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.pos).is_some_and(u8::is_ascii_whitespace) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.get(self.pos) == Some(&c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn sum(&mut self) -> Result<f64, String> {
        let mut v = self.product()?;
        loop {
            if self.eat(b'+') {
                v += self.product()?;
            } else if self.eat(b'-') {
                v -= self.product()?;
            } else {
                return Ok(v);
            }
        }
    }

    fn product(&mut self) -> Result<f64, String> {
        let mut v = self.unary()?;
        loop {
            if self.eat(b'*') {
                v *= self.unary()?;
            } else if self.eat(b'/') {
                let d = self.unary()?;
                if d == 0.0 {
                    return Err("деление на ноль".into());
                }
                v /= d;
            } else if self.eat(b'%') {
                let d = self.unary()?;
                if d == 0.0 {
                    return Err("остаток от деления на ноль".into());
                }
                v %= d;
            } else {
                return Ok(v);
            }
        }
    }

    fn unary(&mut self) -> Result<f64, String> {
        if self.eat(b'-') {
            return Ok(-self.unary()?);
        }
        if self.eat(b'+') {
            return self.unary();
        }
        self.power()
    }

    /// `^` правоассоциативна: 2^3^2 = 2^9.
    fn power(&mut self) -> Result<f64, String> {
        let base = self.atom()?;
        if self.eat(b'^') {
            let exp = self.unary()?;
            return Ok(base.powf(exp));
        }
        Ok(base)
    }

    fn atom(&mut self) -> Result<f64, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("слишком глубокая вложенность".into());
        }
        let v = self.atom_inner();
        self.depth -= 1;
        v
    }

    fn atom_inner(&mut self) -> Result<f64, String> {
        self.ws();
        if self.eat(b'(') {
            let v = self.sum()?;
            if !self.eat(b')') {
                return Err("не хватает «)»".into());
            }
            return Ok(v);
        }
        let start = self.pos;
        match self.s.get(self.pos) {
            Some(c) if c.is_ascii_digit() || *c == b'.' => {
                while self
                    .s
                    .get(self.pos)
                    .is_some_and(|c| c.is_ascii_digit() || *c == b'.')
                {
                    self.pos += 1;
                }
                if matches!(self.s.get(self.pos), Some(b'e' | b'E'))
                    && self
                        .s
                        .get(self.pos + 1)
                        .is_some_and(|c| c.is_ascii_digit() || *c == b'-' || *c == b'+')
                {
                    self.pos += 2;
                    while self.s.get(self.pos).is_some_and(u8::is_ascii_digit) {
                        self.pos += 1;
                    }
                }
                let text = String::from_utf8_lossy(&self.s[start..self.pos]);
                text.parse::<f64>()
                    .map_err(|_| format!("не число: «{text}»"))
            }
            Some(c) if c.is_ascii_alphabetic() => {
                while self
                    .s
                    .get(self.pos)
                    .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_')
                {
                    self.pos += 1;
                }
                let name = String::from_utf8_lossy(&self.s[start..self.pos]).to_ascii_lowercase();
                self.named(&name)
            }
            Some(_) => Err(format!("непонятный символ в позиции {}", self.pos + 1)),
            None => Err("выражение оборвалось".into()),
        }
    }

    fn named(&mut self, name: &str) -> Result<f64, String> {
        match name {
            "pi" => return Ok(std::f64::consts::PI),
            "e" => return Ok(std::f64::consts::E),
            _ => {}
        }
        if !self.eat(b'(') {
            return Err(format!("неизвестное имя «{name}»"));
        }
        let mut args = vec![self.sum()?];
        while self.eat(b',') {
            args.push(self.sum()?);
        }
        if !self.eat(b')') {
            return Err("не хватает «)»".into());
        }
        let one = |f: fn(f64) -> f64| match args.as_slice() {
            [x] => Ok(f(*x)),
            _ => Err(format!("{name}() принимает одно число")),
        };
        match name {
            "sqrt" => one(f64::sqrt),
            "abs" => one(f64::abs),
            "round" => one(f64::round),
            "floor" => one(f64::floor),
            "ceil" => one(f64::ceil),
            "sin" => one(f64::sin),
            "cos" => one(f64::cos),
            "tan" => one(f64::tan),
            "ln" => one(f64::ln),
            "log10" | "log" => one(f64::log10),
            "exp" => one(f64::exp),
            "min" => Ok(args.iter().copied().fold(f64::INFINITY, f64::min)),
            "max" => Ok(args.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
            _ => Err(format!("неизвестная функция «{name}»")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates() {
        let cases = [
            ("1 + 2 * 3", "7"),
            ("(1 + 2) * 3", "9"),
            ("2 ^ 3 ^ 2", "512"),
            ("-2 ^ 2", "-4"),
            ("10 % 4", "2"),
            ("sqrt(16) + abs(-3)", "7"),
            ("max(1, 7, 3)", "7"),
            ("0.1 + 0.2", "0.3"),
            ("1e3 / 8", "125"),
            ("round(pi * 100) / 100", "3.14"),
        ];
        for (input, want) in cases {
            assert_eq!(format(eval(input).unwrap()), want, "{input}");
        }
    }

    #[test]
    fn rejects() {
        for bad in [
            "",
            "1 +",
            "2 ** 3",
            "(1",
            "foo(1)",
            "x",
            "1 / 0",
            "sqrt(1, 2)",
            "1 2",
        ] {
            assert!(eval(bad).is_err(), "{bad}");
        }
        assert!(eval(&"(".repeat(200)).is_err());
    }
}
