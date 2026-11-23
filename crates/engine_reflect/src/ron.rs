//! RON(Rust Object Notation) 읽기·쓰기 — 외부 크레이트 없이 직접 구현.
//!
//! 직접 만든 이유: `ron` 크레이트의 범용 값은 enum 변형 이름(`Idle`)을 잃어버린다.
//! 또 에러 위치(줄·칸)를 우리 도구(`rengine asset check`)에 그대로 넘길 수 있다.
//!
//! 쓰기 규칙 (설계 §4.7.5): 실수는 왕복 가능한 최단 표현(`0.1`), 정수 값의 실수는 `1.0`,
//! 한 줄 80자 이하면 한 줄, 넘으면 여러 줄 + 4칸 들여쓰기, 필드 순서는 값 트리 순서 그대로.

use std::fmt::Write as _;

use crate::Value;

const MAX_INLINE: usize = 80;

/// 값을 RON 텍스트로 쓴다.
#[must_use]
pub fn to_string(value: &Value) -> String {
    to_string_at(value, 0)
}

/// 이미 `indent`칸 들여쓴 위치에 이어 쓸 값을 RON 텍스트로 쓴다 (80칸 규칙에 들여쓰기 포함).
#[must_use]
pub fn to_string_at(value: &Value, indent: usize) -> String {
    let mut out = String::new();
    write_value(&mut out, value, indent);
    out
}

fn write_value(out: &mut String, value: &Value, indent: usize) {
    let inline = inline(value);
    if inline.len() + indent <= MAX_INLINE && !inline.contains('\n') {
        out.push_str(&inline);
        return;
    }
    match value {
        Value::List(items) => write_block(out, "[", "]", items.iter().map(|v| (None, v)), indent),
        Value::Tuple(items) => write_block(out, "(", ")", items.iter().map(|v| (None, v)), indent),
        Value::Struct(fields) => write_block(
            out,
            "(",
            ")",
            fields.iter().map(|(k, v)| (Some(k.clone()), v)),
            indent,
        ),
        Value::Map(entries) => write_block(
            out,
            "{",
            "}",
            entries.iter().map(|(k, v)| (Some(inline_of(k)), v)),
            indent,
        ),
        Value::Enum { variant, data } => {
            out.push_str(variant);
            write_value(out, data, indent);
        }
        Value::Option(Some(inner)) => {
            out.push_str("Some(");
            write_value(out, inner, indent);
            out.push(')');
        }
        _ => out.push_str(&inline),
    }
}

fn write_block<'v>(
    out: &mut String,
    open: &str,
    close: &str,
    items: impl Iterator<Item = (Option<String>, &'v Value)>,
    indent: usize,
) {
    out.push_str(open);
    out.push('\n');
    for (key, value) in items {
        out.push_str(&" ".repeat(indent + 4));
        if let Some(key) = key {
            out.push_str(&key);
            out.push_str(": ");
        }
        write_value(out, value, indent + 4);
        out.push_str(",\n");
    }
    out.push_str(&" ".repeat(indent));
    out.push_str(close);
}

fn inline_of(value: &Value) -> String {
    inline(value)
}

fn join<'v>(items: impl Iterator<Item = &'v Value>) -> String {
    items.map(inline).collect::<Vec<_>>().join(", ")
}

fn inline(value: &Value) -> String {
    match value {
        Value::Unit => "()".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Int(i) => i.to_string(),
        Value::F32(v) => float(*v, v.is_nan(), v.is_infinite(), v.is_sign_negative()),
        Value::F64(v) => float(*v, v.is_nan(), v.is_infinite(), v.is_sign_negative()),
        Value::String(s) => quote(s),
        Value::List(items) => format!("[{}]", join(items.iter())),
        Value::Tuple(items) => format!("({})", join(items.iter())),
        Value::Struct(fields) if fields.is_empty() => "()".to_owned(),
        Value::Struct(fields) => {
            let body: Vec<String> = fields
                .iter()
                .map(|(k, v)| format!("{k}: {}", inline(v)))
                .collect();
            format!("({})", body.join(", "))
        }
        Value::Map(entries) => {
            let body: Vec<String> = entries
                .iter()
                .map(|(k, v)| format!("{}: {}", inline(k), inline(v)))
                .collect();
            format!("{{{}}}", body.join(", "))
        }
        Value::Enum { variant, data } => match data.as_ref() {
            Value::Unit => variant.clone(),
            data => format!("{variant}{}", inline(data)),
        },
        Value::Option(None) => "None".to_owned(),
        Value::Option(Some(inner)) => format!("Some({})", inline(inner)),
    }
}

fn float<T: std::fmt::Display>(v: T, nan: bool, inf: bool, negative: bool) -> String {
    if nan {
        return "NaN".to_owned();
    }
    if inf {
        return if negative { "-inf" } else { "inf" }.to_owned();
    }
    // Rust의 Display는 왕복 가능한 최단 10진 표현을 낸다 (0.1f32 → "0.1").
    let mut s = v.to_string();
    if !s.contains('.') {
        s.push_str(".0");
    }
    s
}

fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:x}}}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ====================================================================== 읽기

/// RON 파싱 에러. 위치는 1부터 센다.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{line}:{column}: {message}")]
pub struct ParseError {
    /// 줄 번호.
    pub line: usize,
    /// 칸 번호 (문자 단위).
    pub column: usize,
    /// 내용.
    pub message: String,
}

/// RON 텍스트를 값 트리로 읽는다.
///
/// # Errors
/// 문법 오류면 위치가 담긴 [`ParseError`].
pub fn from_str(text: &str) -> Result<Value, ParseError> {
    let mut parser = Parser {
        text,
        pos: 0,
        depth: 0,
    };
    let value = parser.value()?;
    parser.skip_ws()?;
    if parser.pos < text.len() {
        return Err(parser.error("값 뒤에 알 수 없는 내용이 있습니다"));
    }
    Ok(value)
}

const MAX_DEPTH: usize = 128;

struct Parser<'t> {
    text: &'t str,
    pos: usize,
    depth: usize,
}

impl Parser<'_> {
    fn error(&self, message: impl Into<String>) -> ParseError {
        let before = &self.text[..self.pos.min(self.text.len())];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        ParseError {
            line,
            column,
            message: message.into(),
        }
    }

    fn rest(&self) -> &str {
        &self.text[self.pos..]
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }

    fn skip_ws(&mut self) -> Result<(), ParseError> {
        loop {
            let rest = self.rest();
            if rest.starts_with("//") {
                self.pos += rest.find('\n').unwrap_or(rest.len());
            } else if let Some(body) = rest.strip_prefix("/*") {
                let Some(end) = body.find("*/") else {
                    return Err(self.error("닫히지 않은 /* 주석"));
                };
                self.pos += end + 4;
            } else if self.peek().is_some_and(char::is_whitespace) {
                self.bump();
            } else {
                return Ok(());
            }
        }
    }

    fn expect(&mut self, c: char) -> Result<(), ParseError> {
        self.skip_ws()?;
        if self.peek() == Some(c) {
            self.bump();
            Ok(())
        } else {
            Err(self.error(format!(
                "`{c}`가 필요한데 {}",
                self.peek().map_or_else(
                    || "파일이 끝났습니다".to_owned(),
                    |f| format!("`{f}`가 있습니다")
                )
            )))
        }
    }

    fn value(&mut self) -> Result<Value, ParseError> {
        self.skip_ws()?;
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(self.error("값이 너무 깊게 중첩되어 있습니다"));
        }
        let result = match self.peek() {
            None => Err(self.error("값이 필요한데 파일이 끝났습니다")),
            Some('(') => self.paren(),
            Some('[') => self.list(),
            Some('{') => self.map(),
            Some('"') => self.string().map(Value::String),
            Some(c) if c == '-' || c == '+' || c.is_ascii_digit() || c == '.' => self.number(),
            Some(c) if c.is_alphabetic() || c == '_' => self.ident_value(),
            Some(c) => Err(self.error(format!("값이 올 수 없는 문자 `{c}`"))),
        };
        self.depth -= 1;
        result
    }

    /// `(...)`: 비어 있으면 Unit, `ident:`로 시작하면 구조체, 아니면 튜플.
    fn paren(&mut self) -> Result<Value, ParseError> {
        self.expect('(')?;
        self.skip_ws()?;
        if self.peek() == Some(')') {
            self.bump();
            return Ok(Value::Unit);
        }
        if self.at_field() {
            let mut fields = Vec::new();
            loop {
                self.skip_ws()?;
                if self.peek() == Some(')') {
                    self.bump();
                    return Ok(Value::Struct(fields));
                }
                let name = self.ident()?;
                if fields.iter().any(|(k, _)| k == &name) {
                    return Err(self.error(format!("필드 `{name}`가 두 번 나옵니다")));
                }
                self.expect(':')?;
                let value = self.value()?;
                fields.push((name, value));
                if !self.comma_or(')')? {
                    return Ok(Value::Struct(fields));
                }
            }
        }
        let items = self.items(')')?;
        Ok(Value::Tuple(items))
    }

    fn at_field(&self) -> bool {
        let rest = self.rest();
        let len = rest
            .char_indices()
            .find(|(_, c)| !(c.is_alphanumeric() || *c == '_'))
            .map_or(rest.len(), |(i, _)| i);
        if len == 0 || !rest.starts_with(|c: char| c.is_alphabetic() || c == '_') {
            return false;
        }
        let after = rest[len..].trim_start();
        after.starts_with(':') && !after.starts_with("::")
    }

    /// 쉼표 또는 닫는 괄호. 계속해야 하면 true, 닫혔으면 false.
    fn comma_or(&mut self, close: char) -> Result<bool, ParseError> {
        self.skip_ws()?;
        match self.peek() {
            Some(',') => {
                self.bump();
                Ok(true)
            }
            Some(c) if c == close => {
                self.bump();
                Ok(false)
            }
            _ => Err(self.error(format!("`,` 또는 `{close}`가 필요합니다"))),
        }
    }

    fn items(&mut self, close: char) -> Result<Vec<Value>, ParseError> {
        let mut items = Vec::new();
        loop {
            self.skip_ws()?;
            if self.peek() == Some(close) {
                self.bump();
                return Ok(items);
            }
            items.push(self.value()?);
            if !self.comma_or(close)? {
                return Ok(items);
            }
        }
    }

    fn list(&mut self) -> Result<Value, ParseError> {
        self.expect('[')?;
        self.items(']').map(Value::List)
    }

    fn map(&mut self) -> Result<Value, ParseError> {
        self.expect('{')?;
        let mut entries = Vec::new();
        loop {
            self.skip_ws()?;
            if self.peek() == Some('}') {
                self.bump();
                return Ok(Value::Map(entries));
            }
            let key = self.value()?;
            if entries.iter().any(|(k, _)| k == &key) {
                return Err(self.error("맵 키가 두 번 나옵니다"));
            }
            self.expect(':')?;
            let value = self.value()?;
            entries.push((key, value));
            if !self.comma_or('}')? {
                return Ok(Value::Map(entries));
            }
        }
    }

    fn ident(&mut self) -> Result<String, ParseError> {
        self.skip_ws()?;
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_alphanumeric() || c == '_') {
            self.bump();
        }
        if self.pos == start {
            return Err(self.error("이름이 필요합니다"));
        }
        Ok(self.text[start..self.pos].to_owned())
    }

    fn ident_value(&mut self) -> Result<Value, ParseError> {
        let name = self.ident()?;
        match name.as_str() {
            "true" => return Ok(Value::Bool(true)),
            "false" => return Ok(Value::Bool(false)),
            "None" => return Ok(Value::Option(None)),
            "NaN" => return Ok(Value::F64(f64::NAN)),
            "inf" => return Ok(Value::F64(f64::INFINITY)),
            _ => {}
        }
        self.skip_ws()?;
        if self.peek() != Some('(') {
            return Ok(Value::Enum {
                variant: name,
                data: Box::new(Value::Unit),
            });
        }
        if name == "Some" {
            self.expect('(')?;
            let inner = self.value()?;
            self.expect(')')?;
            return Ok(Value::Option(Some(Box::new(inner))));
        }
        let data = self.paren()?;
        Ok(Value::Enum {
            variant: name,
            data: Box::new(data),
        })
    }

    fn number(&mut self) -> Result<Value, ParseError> {
        let start = self.pos;
        if matches!(self.peek(), Some('-' | '+')) {
            self.bump();
        }
        if self.rest().starts_with("inf") {
            self.pos += 3;
            let negative = self.text[start..].starts_with('-');
            return Ok(Value::F64(if negative {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            }));
        }
        let mut is_float = false;
        while let Some(c) = self.peek() {
            match c {
                '0'..='9' | '_' => {}
                '.' | 'e' | 'E' => is_float = true,
                '-' | '+' if matches!(self.text[..self.pos].chars().last(), Some('e' | 'E')) => {}
                _ => break,
            }
            self.bump();
        }
        let raw: String = self.text[start..self.pos]
            .chars()
            .filter(|&c| c != '_')
            .collect();
        if is_float {
            raw.parse::<f64>()
                .map(Value::F64)
                .map_err(|_| self.error(format!("잘못된 실수 `{raw}`")))
        } else {
            raw.parse::<i128>()
                .map(Value::Int)
                .map_err(|_| self.error(format!("잘못된 정수 `{raw}`")))
        }
    }

    fn string(&mut self) -> Result<String, ParseError> {
        self.expect('"')?;
        let mut out = String::new();
        loop {
            let Some(c) = self.bump() else {
                return Err(self.error("닫히지 않은 문자열"));
            };
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let escaped = match self.bump() {
                        Some('n') => '\n',
                        Some('r') => '\r',
                        Some('t') => '\t',
                        Some('0') => '\0',
                        Some('"') => '"',
                        Some('\\') => '\\',
                        Some('u') => self.unicode_escape()?,
                        _ => return Err(self.error("알 수 없는 이스케이프")),
                    };
                    out.push(escaped);
                }
                c => out.push(c),
            }
        }
    }

    fn unicode_escape(&mut self) -> Result<char, ParseError> {
        self.expect('{')?;
        let start = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
            self.bump();
        }
        let hex = &self.text[start..self.pos];
        self.expect('}')?;
        u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .ok_or_else(|| self.error(format!("잘못된 유니코드 이스케이프 `{hex}`")))
    }
}
