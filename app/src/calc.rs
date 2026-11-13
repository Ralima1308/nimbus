// The search bar's calculator (board "Nimbus · Suche": "12 * 19 + 4" gives
// "= 232", Enter copies it): + − × ÷ and brackets, decimals with a comma or
// a point, as typed on a German keyboard. Only what is plainly a sum: digits
// and at least one operator, nothing else.

/// The value of `text`, if it is a sum.
pub fn eval(text: &str) -> Option<f64> {
    let s: Vec<char> = text.chars().filter(|c| !c.is_whitespace()).collect();
    let allowed = |c: &char| c.is_ascii_digit() || "+-*/×÷:(),.".contains(*c);
    let operator = s.iter().enumerate().any(|(i, c)| "+*/×÷:".contains(*c) || (*c == '-' && i > 0));
    if s.is_empty() || !s.iter().all(allowed) || !operator || !s.iter().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut p = Parser { s, at: 0 };
    let v = p.sum()?;
    (p.at == p.s.len() && v.is_finite()).then_some(v)
}

/// German digits: a comma, no more than ten places, no trailing zeros.
pub fn format(v: f64) -> String {
    let text = format!("{:.10}", v);
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let text = if text == "-0" { "0" } else { text };
    text.replace('.', ",")
}

struct Parser {
    s: Vec<char>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.s.get(self.at).copied()
    }

    fn sum(&mut self) -> Option<f64> {
        let mut v = self.product()?;
        while let Some(c) = self.peek() {
            match c {
                '+' => { self.at += 1; v += self.product()?; }
                '-' => { self.at += 1; v -= self.product()?; }
                _ => break,
            }
        }
        Some(v)
    }

    fn product(&mut self) -> Option<f64> {
        let mut v = self.factor()?;
        while let Some(c) = self.peek() {
            match c {
                '*' | '×' => { self.at += 1; v *= self.factor()?; }
                '/' | '÷' | ':' => { self.at += 1; v /= self.factor()?; }
                _ => break,
            }
        }
        Some(v)
    }

    fn factor(&mut self) -> Option<f64> {
        match self.peek()? {
            '-' => {
                self.at += 1;
                Some(-self.factor()?)
            }
            '(' => {
                self.at += 1;
                let v = self.sum()?;
                (self.peek()? == ')').then(|| self.at += 1)?;
                Some(v)
            }
            _ => {
                let start = self.at;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == ',' || c == '.') {
                    self.at += 1;
                }
                let number: String = self.s[start..self.at].iter().map(|c| if *c == ',' { '.' } else { *c }).collect();
                number.parse().ok()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sums_as_typed() {
        assert_eq!(eval("12 * 19 + 4"), Some(232.0));
        assert_eq!(eval("(2+3)×4"), Some(20.0));
        assert_eq!(eval("7 ÷ 2"), Some(3.5));
        assert_eq!(eval("1,5 + 0.25"), Some(1.75));
        assert_eq!(eval("-3 - -2"), Some(-1.0));
    }

    #[test]
    fn not_a_sum() {
        for text in ["rech", "12", "-12", "1+", "(1+2", "1/0", "12 Äpfel + 3", ""] {
            assert_eq!(eval(text), None, "{text}");
        }
    }

    #[test]
    fn german_digits() {
        assert_eq!(format(232.0), "232");
        assert_eq!(format(3.5), "3,5");
        assert_eq!(format(1.0 / 3.0), "0,3333333333");
        assert_eq!(format(-0.0), "0");
    }
}
