//! Family formulas (T-27): `Largura / 2`, `if(Profundidade > 600; 4; 2)`,
//! `and(a; b)`. Parsed once into a tree, so a family evaluates its
//! parameters in dependency order and reports circular references.
//! Comparisons and logic give 1 or 0; `if` evaluates only the branch taken.

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Number(f64),
    Name(String),
    Neg(Box<Expr>),
    Binary(char, Box<Expr>, Box<Expr>),
    /// Comparison: `<`, `>`, `l` (<=), `g` (>=), `=`, `!` (<>).
    Compare(char, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Number(f64),
    Name(String),
    Op(char),
    Open,
    Close,
    Separator,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit()
            || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit))
        {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
            let raw: String = chars[start..i].iter().collect();
            out.push(Token::Number(
                raw.parse()
                    .map_err(|_| format!("Número inválido: {raw}."))?,
            ));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            out.push(Token::Name(chars[start..i].iter().collect()));
        } else if c == '[' {
            let end = chars[i + 1..]
                .iter()
                .position(|ch| *ch == ']')
                .ok_or("Falta fechar o colchete ].")?;
            out.push(Token::Name(
                chars[i + 1..i + 1 + end]
                    .iter()
                    .collect::<String>()
                    .trim()
                    .to_owned(),
            ));
            i += end + 2;
        } else {
            let next = chars.get(i + 1).copied();
            let (token, width) = match (c, next) {
                ('<', Some('=')) => (Token::Op('l'), 2),
                ('>', Some('=')) => (Token::Op('g'), 2),
                ('<', Some('>')) | ('!', Some('=')) => (Token::Op('!'), 2),
                ('=', Some('=')) => (Token::Op('='), 2),
                ('+' | '-' | '*' | '/' | '^' | '<' | '>' | '=', _) => (Token::Op(c), 1),
                ('(', _) => (Token::Open, 1),
                (')', _) => (Token::Close, 1),
                (';' | ',', _) => (Token::Separator, 1),
                _ => return Err(format!("Símbolo inesperado na fórmula: {c}")),
            };
            out.push(token);
            i += width;
        }
    }
    Ok(out)
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at)
    }

    fn next(&mut self) -> Option<Token> {
        let token = self.tokens.get(self.at).cloned();
        self.at += 1;
        token
    }

    fn comparison(&mut self) -> Result<Expr, String> {
        let left = self.sum()?;
        if let Some(Token::Op(op @ ('<' | '>' | 'l' | 'g' | '=' | '!'))) = self.peek().cloned() {
            self.next();
            let right = self.sum()?;
            return Ok(Expr::Compare(op, Box::new(left), Box::new(right)));
        }
        Ok(left)
    }

    fn sum(&mut self) -> Result<Expr, String> {
        let mut value = self.product()?;
        while let Some(Token::Op(op @ ('+' | '-'))) = self.peek().cloned() {
            self.next();
            value = Expr::Binary(op, Box::new(value), Box::new(self.product()?));
        }
        Ok(value)
    }

    fn product(&mut self) -> Result<Expr, String> {
        let mut value = self.unary()?;
        while let Some(Token::Op(op @ ('*' | '/'))) = self.peek().cloned() {
            self.next();
            value = Expr::Binary(op, Box::new(value), Box::new(self.unary()?));
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<Expr, String> {
        match self.peek() {
            Some(Token::Op('-')) => {
                self.next();
                Ok(Expr::Neg(Box::new(self.unary()?)))
            }
            Some(Token::Op('+')) => {
                self.next();
                self.unary()
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> Result<Expr, String> {
        let base = self.primary()?;
        if let Some(Token::Op('^')) = self.peek() {
            self.next();
            return Ok(Expr::Binary('^', Box::new(base), Box::new(self.unary()?)));
        }
        Ok(base)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Some(Token::Number(v)) => Ok(Expr::Number(v)),
            Some(Token::Open) => {
                let value = self.comparison()?;
                match self.next() {
                    Some(Token::Close) => Ok(value),
                    _ => Err("Falta fechar o parêntese.".to_owned()),
                }
            }
            Some(Token::Name(name)) => {
                if let Some(Token::Open) = self.peek() {
                    self.next();
                    let mut args = Vec::new();
                    if matches!(self.peek(), Some(Token::Close)) {
                        self.next();
                    } else {
                        loop {
                            args.push(self.comparison()?);
                            match self.next() {
                                Some(Token::Separator) => continue,
                                Some(Token::Close) => break,
                                _ => return Err(format!("Argumentos de {name} mal escritos.")),
                            }
                        }
                    }
                    Ok(Expr::Call(name.to_lowercase(), args))
                } else {
                    Ok(Expr::Name(name))
                }
            }
            Some(token) => Err(format!("Fórmula inesperada em {token:?}.")),
            None => Err("A fórmula terminou antes da hora.".to_owned()),
        }
    }
}

/// Parses `text`.
pub fn parse(text: &str) -> Result<Expr, String> {
    let tokens = tokenize(text)?;
    if tokens.is_empty() {
        return Err("Fórmula vazia.".to_owned());
    }
    let mut parser = Parser { tokens, at: 0 };
    let expr = parser.comparison()?;
    if parser.at < parser.tokens.len() {
        return Err("Sobrou algo no fim da fórmula.".to_owned());
    }
    Ok(expr)
}

impl Expr {
    /// Every name the expression reads.
    pub fn names(&self, out: &mut Vec<String>) {
        match self {
            Expr::Number(_) => {}
            Expr::Name(n) => out.push(n.clone()),
            Expr::Neg(e) => e.names(out),
            Expr::Binary(_, a, b) | Expr::Compare(_, a, b) => {
                a.names(out);
                b.names(out);
            }
            Expr::Call(_, args) => args.iter().for_each(|a| a.names(out)),
        }
    }

    /// Evaluates with `resolve` giving each name's value.
    pub fn eval(&self, resolve: &dyn Fn(&str) -> Result<f64, String>) -> Result<f64, String> {
        let truth = |v: bool| if v { 1.0 } else { 0.0 };
        let value = match self {
            Expr::Number(v) => *v,
            Expr::Name(n) => resolve(n)?,
            Expr::Neg(e) => -e.eval(resolve)?,
            Expr::Binary(op, a, b) => {
                let (x, y) = (a.eval(resolve)?, b.eval(resolve)?);
                match op {
                    '+' => x + y,
                    '-' => x - y,
                    '*' => x * y,
                    '/' => {
                        if y == 0.0 {
                            return Err("Divisão por zero.".to_owned());
                        }
                        x / y
                    }
                    _ => x.powf(y),
                }
            }
            Expr::Compare(op, a, b) => {
                let (x, y) = (a.eval(resolve)?, b.eval(resolve)?);
                truth(match op {
                    '<' => x < y,
                    '>' => x > y,
                    'l' => x <= y,
                    'g' => x >= y,
                    '=' => (x - y).abs() < 1e-9,
                    _ => (x - y).abs() >= 1e-9,
                })
            }
            Expr::Call(name, args) => {
                let arg = |i: usize| -> Result<f64, String> {
                    args.get(i)
                        .ok_or(format!("{name} pede mais argumentos."))?
                        .eval(resolve)
                };
                match name.as_str() {
                    "if" | "se" => {
                        if args.len() != 3 {
                            return Err(
                                "if pede 3 argumentos: if(condição; então; senão).".to_owned()
                            );
                        }
                        if arg(0)? != 0.0 { arg(1)? } else { arg(2)? }
                    }
                    "and" | "e" => truth(arg(0)? != 0.0 && arg(1)? != 0.0),
                    "or" | "ou" => truth(arg(0)? != 0.0 || arg(1)? != 0.0),
                    "not" | "nao" | "não" => truth(arg(0)? == 0.0),
                    "abs" => arg(0)?.abs(),
                    "sqrt" | "raiz" => {
                        let v = arg(0)?;
                        if v < 0.0 {
                            return Err("Raiz de número negativo.".to_owned());
                        }
                        v.sqrt()
                    }
                    "round" | "arred" => arg(0)?.round(),
                    "roundup" | "teto" | "ceil" => arg(0)?.ceil(),
                    "rounddown" | "piso" | "floor" => arg(0)?.floor(),
                    "sin" | "sen" => arg(0)?.to_radians().sin(),
                    "cos" => arg(0)?.to_radians().cos(),
                    "tan" => arg(0)?.to_radians().tan(),
                    "pi" => std::f64::consts::PI,
                    "min" | "max" => {
                        let values =
                            args.iter()
                                .map(|a| a.eval(resolve))
                                .collect::<Result<Vec<f64>, String>>()?;
                        let fold = if name == "min" { f64::min } else { f64::max };
                        values
                            .into_iter()
                            .reduce(fold)
                            .ok_or(format!("{name} pede argumentos."))?
                    }
                    _ => return Err(format!("Função desconhecida: {name}.")),
                }
            }
        };
        if value.is_finite() {
            Ok(value)
        } else {
            Err("O resultado não é um número.".to_owned())
        }
    }
}

/// Parses and evaluates `text` at once.
pub fn evaluate(text: &str, resolve: &dyn Fn(&str) -> Result<f64, String>) -> Result<f64, String> {
    parse(text)?.eval(resolve)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(name: &str) -> Result<f64, String> {
        match name {
            "Largura" => Ok(1200.0),
            "Profundidade" => Ok(700.0),
            "Altura da folha" => Ok(2100.0),
            _ => Err(format!("{name}?")),
        }
    }

    #[test]
    fn arithmetic_conditions_and_names() {
        assert_eq!(evaluate("Largura / 2", &values).unwrap(), 600.0);
        assert_eq!(
            evaluate("if(Profundidade > 600; 4; 2)", &values).unwrap(),
            4.0
        );
        assert_eq!(
            evaluate("if(Profundidade > 600, 4, 2)", &values).unwrap(),
            4.0
        );
        assert_eq!(
            evaluate("[Altura da folha] - 100", &values).unwrap(),
            2000.0
        );
        assert_eq!(
            evaluate("and(Largura >= 1200; not(Largura <> 1200))", &values).unwrap(),
            1.0
        );
        assert_eq!(
            evaluate("max(1; 2 ^ 3; -4) + min(3; 1)", &values).unwrap(),
            9.0
        );
        // The branch not taken is never evaluated.
        assert_eq!(evaluate("if(1; 5; 1 / 0)", &values).unwrap(), 5.0);
        assert!(evaluate("Largura +", &values).is_err());
        let mut names = Vec::new();
        parse("Largura * 2 + if(Profundidade > 1; Altura; 0)")
            .unwrap()
            .names(&mut names);
        assert_eq!(names, vec!["Largura", "Profundidade", "Altura"]);
    }
}
