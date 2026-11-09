//! Tiny flat-JSON support: one object of string / number / bool / null values (no nesting).
//! Used for the state file and the node's `status` reply.

#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Str(String),
    /// Raw numeric token (validated, printed back verbatim).
    Num(String),
    Bool(bool),
    Null,
}

impl Val {
    /// Compact JSON form.
    pub fn to_json(&self) -> String {
        match self {
            Val::Str(s) => quote(s),
            Val::Num(n) => n.clone(),
            Val::Bool(b) => b.to_string(),
            Val::Null => "null".to_string(),
        }
    }

    /// Human form: strings unquoted.
    pub fn human(&self) -> String {
        match self {
            Val::Str(s) => s.clone(),
            Val::Num(n) => n.clone(),
            Val::Bool(b) => b.to_string(),
            Val::Null => "null".to_string(),
        }
    }
}

pub type Obj = Vec<(String, Val)>;

pub fn get<'a>(obj: &'a Obj, key: &str) -> Option<&'a Val> {
    obj.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// JSON string literal with quotes.
pub fn quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Serialise as a single-line flat object.
pub fn write(obj: &Obj) -> String {
    let parts: Vec<String> = obj
        .iter()
        .map(|(k, v)| format!("{}:{}", quote(k), v.to_json()))
        .collect();
    format!("{{{}}}", parts.join(","))
}

struct P {
    c: Vec<char>,
    i: usize,
}

impl P {
    fn ws(&mut self) {
        while self.i < self.c.len() && self.c[self.i].is_whitespace() {
            self.i += 1;
        }
    }
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }
    fn expect(&mut self, ch: char) -> Result<(), String> {
        self.ws();
        if self.peek() == Some(ch) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("expected '{ch}' at offset {}", self.i))
        }
    }
    fn string(&mut self) -> Result<String, String> {
        self.expect('"')?;
        let mut o = String::new();
        loop {
            let Some(ch) = self.peek() else {
                return Err("unterminated string".into());
            };
            self.i += 1;
            match ch {
                '"' => return Ok(o),
                '\\' => {
                    let Some(e) = self.peek() else {
                        return Err("unterminated escape".into());
                    };
                    self.i += 1;
                    match e {
                        '"' => o.push('"'),
                        '\\' => o.push('\\'),
                        '/' => o.push('/'),
                        'n' => o.push('\n'),
                        'r' => o.push('\r'),
                        't' => o.push('\t'),
                        'b' => o.push('\u{8}'),
                        'f' => o.push('\u{c}'),
                        'u' => {
                            let hex: String = self.c.iter().skip(self.i).take(4).collect();
                            if hex.chars().count() != 4 {
                                return Err("short \\u escape".into());
                            }
                            let cp = u32::from_str_radix(&hex, 16)
                                .map_err(|_| format!("bad \\u escape '{hex}'"))?;
                            self.i += 4;
                            o.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                        }
                        other => return Err(format!("bad escape '\\{other}'")),
                    }
                }
                c => o.push(c),
            }
        }
    }
    fn value(&mut self) -> Result<Val, String> {
        self.ws();
        match self.peek() {
            Some('"') => Ok(Val::Str(self.string()?)),
            Some('{') | Some('[') => Err("nested values are not supported".into()),
            Some(_) => {
                let rest: String = self.c[self.i..].iter().take(5).collect();
                for (lit, v) in [
                    ("true", Val::Bool(true)),
                    ("false", Val::Bool(false)),
                    ("null", Val::Null),
                ] {
                    if rest.starts_with(lit) {
                        self.i += lit.len();
                        return Ok(v);
                    }
                }
                let start = self.i;
                while self.i < self.c.len() && "+-0123456789.eE".contains(self.c[self.i]) {
                    self.i += 1;
                }
                let tok: String = self.c[start..self.i].iter().collect();
                if tok.parse::<f64>().is_ok() {
                    Ok(Val::Num(tok))
                } else {
                    Err(format!("bad value at offset {start}"))
                }
            }
            None => Err("unexpected end of input".into()),
        }
    }
}

/// Parse a flat object. Duplicate keys are kept in order.
pub fn parse(s: &str) -> Result<Obj, String> {
    let mut p = P {
        c: s.chars().collect(),
        i: 0,
    };
    p.expect('{')?;
    let mut obj = Obj::new();
    p.ws();
    if p.peek() == Some('}') {
        p.i += 1;
    } else {
        loop {
            p.ws();
            let k = p.string()?;
            p.expect(':')?;
            let v = p.value()?;
            obj.push((k, v));
            p.ws();
            match p.peek() {
                Some(',') => p.i += 1,
                Some('}') => {
                    p.i += 1;
                    break;
                }
                _ => return Err(format!("expected ',' or '}}' at offset {}", p.i)),
            }
        }
    }
    p.ws();
    if p.i != p.c.len() {
        return Err("trailing characters after object".into());
    }
    Ok(obj)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_value_kinds() {
        let o = parse(r#" {"a":"x","b":-1.5e2,"c":true,"d":false,"e":null,"f":3} "#).unwrap();
        assert_eq!(get(&o, "a"), Some(&Val::Str("x".into())));
        assert_eq!(get(&o, "b"), Some(&Val::Num("-1.5e2".into())));
        assert_eq!(get(&o, "c"), Some(&Val::Bool(true)));
        assert_eq!(get(&o, "d"), Some(&Val::Bool(false)));
        assert_eq!(get(&o, "e"), Some(&Val::Null));
        assert_eq!(o.len(), 6);
        assert_eq!(o[5].0, "f");
    }

    #[test]
    fn empty_object_and_errors() {
        assert!(parse("{}").unwrap().is_empty());
        assert!(parse("").is_err());
        assert!(parse("{\"a\":}").is_err());
        assert!(parse("{\"a\":{}}").is_err());
        assert!(parse("{\"a\":[1]}").is_err());
        assert!(parse("{\"a\":1} x").is_err());
        assert!(parse("{\"a\":\"u").is_err());
        assert!(parse("{\"a\" 1}").is_err());
    }

    #[test]
    fn escapes_roundtrip() {
        let o: Obj = vec![
            ("k\"ey".into(), Val::Str("a\"b\\c\nd\u{1}é".into())),
            ("n".into(), Val::Num("42".into())),
            ("z".into(), Val::Null),
            ("t".into(), Val::Bool(true)),
        ];
        let s = write(&o);
        assert_eq!(parse(&s).unwrap(), o);
        assert!(s.contains(r#"\"b\\c"#));
    }

    #[test]
    fn unicode_escape() {
        let o = parse(r#"{"a":"A\"\\"}"#).unwrap();
        assert_eq!(get(&o, "a"), Some(&Val::Str("A\"\\".into())));
    }
}
