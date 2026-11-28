//! `engine_reflect::Value` ↔ 컴팩트 바이너리 (네트워크용).
//!
//! 형식: 태그 1바이트 + 내용. 정수·길이는 varint(LEB128, 부호는 지그재그), 실수는 비트 그대로(리틀 엔디언) —
//! **값이 비트 단위로 보존**된다 (`NaN` 비트, `-0.0`까지). 같은 값이면 같은 바이트가 나오므로 바이트 비교로 변경을 감지할 수 있다.
//!
//! 자기 기술형이라 스키마 없이 읽을 수 있다. 필드·변형 이름은 [`Dictionary`]에 있으면 번호(대개 1바이트)로 줄인다
//! (양쪽이 같은 바이너리 = 같은 등록 타입 → 같은 사전). 사전에 없는 이름은 문자열 그대로.
//!
//! 받은 바이트는 믿지 않는다: 깊이 제한, 남은 바이트보다 큰 길이 거부 (거대 할당 방지).

use std::collections::{BTreeSet, HashMap};

use engine_reflect::{FieldInfo, TypeInfo, TypeKind, Value, VariantKind};

/// 필드·변형 이름 사전. 서버와 클라이언트가 **같은 이름 집합**으로 만들어야 한다 (내부에서 정렬).
#[derive(Debug, Clone, Default)]
pub struct Dictionary {
    names: Vec<String>,
    index: HashMap<String, u32>,
}

impl Dictionary {
    /// 이름 목록으로 (정렬·중복 제거).
    #[must_use]
    pub fn new<S: Into<String>>(names: impl IntoIterator<Item = S>) -> Self {
        let sorted: BTreeSet<String> = names.into_iter().map(Into::into).collect();
        let names: Vec<String> = sorted.into_iter().collect();
        let index = names
            .iter()
            .enumerate()
            .filter_map(|(i, n)| Some((n.clone(), u32::try_from(i).ok()?)))
            .collect();
        Self { names, index }
    }

    /// 타입 정보에서 모든 필드·변형 이름을 (중첩 타입까지) 모은다.
    #[must_use]
    pub fn from_types(types: impl IntoIterator<Item = TypeInfo>) -> Self {
        fn fields(list: &[FieldInfo], names: &mut BTreeSet<String>, stack: &mut Vec<TypeInfo>) {
            for field in list {
                names.insert(field.name.to_owned());
                stack.push((field.type_info)());
            }
        }
        let mut names = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut stack: Vec<TypeInfo> = types.into_iter().collect();
        while let Some(info) = stack.pop() {
            if !seen.insert(info.key()) {
                continue;
            }
            match info.kind {
                TypeKind::Struct(list) | TypeKind::TupleStruct(list) => {
                    fields(list, &mut names, &mut stack);
                }
                TypeKind::Enum(variants) => {
                    for variant in variants {
                        names.insert(variant.name.to_owned());
                        if let VariantKind::Tuple(list) | VariantKind::Struct(list) = variant.kind {
                            fields(list, &mut names, &mut stack);
                        }
                    }
                }
                TypeKind::List(item) | TypeKind::Option(item) => stack.push(item()),
                TypeKind::Unit | TypeKind::Primitive => {}
            }
        }
        Self::new(names)
    }

    /// 이름 목록 (정렬됨).
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// 이름 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.names.len()
    }

    /// 비었는지.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// 이름 목록의 해시 (FNV-1a). 서버·클라이언트가 같은 사전인지 연결 때 확인한다.
    #[must_use]
    pub fn hash(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for name in &self.names {
            for byte in name.bytes().chain([0]) {
                h ^= u64::from(byte);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
        }
        h
    }
}

/// 이름: 0이면 뒤에 문자열, n이면 사전의 n-1번째.
pub fn write_name(out: &mut Vec<u8>, dict: &Dictionary, name: &str) {
    if let Some(&i) = dict.index.get(name) {
        write_varint(out, u128::from(i) + 1);
    } else {
        out.push(0);
        write_str(out, name);
    }
}

/// 디코딩 실패. 상대가 보낸 바이트가 깨졌거나 악의적이다.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DecodeError {
    /// 바이트가 중간에 끝났다
    #[error("바이트가 중간에 끝났습니다")]
    Eof,
    /// 모르는 태그
    #[error("알 수 없는 태그 {0}")]
    BadTag(u8),
    /// varint가 너무 길다
    #[error("정수가 범위를 넘습니다")]
    Overflow,
    /// 문자열이 UTF-8이 아니다
    #[error("문자열이 UTF-8이 아닙니다")]
    Utf8,
    /// 중첩이 너무 깊다
    #[error("중첩이 {MAX_DEPTH}단을 넘습니다")]
    TooDeep,
    /// 길이가 남은 바이트보다 크다
    #[error("길이 {0}이 남은 바이트보다 큽니다")]
    BadLength(u64),
    /// 사전에 없는 이름 번호 (양쪽 바이너리가 다르다)
    #[error("사전에 없는 이름 번호 {0}")]
    UnknownName(u64),
    /// 값 뒤에 바이트가 남았다
    #[error("값 뒤에 {0}바이트가 남았습니다")]
    Trailing(usize),
}

/// 중첩 깊이 제한.
pub const MAX_DEPTH: usize = 64;

mod tag {
    pub const UNIT: u8 = 0;
    pub const FALSE: u8 = 1;
    pub const TRUE: u8 = 2;
    pub const INT: u8 = 3;
    pub const F32: u8 = 4;
    pub const F64: u8 = 5;
    pub const STRING: u8 = 6;
    pub const LIST: u8 = 7;
    pub const TUPLE: u8 = 8;
    pub const STRUCT: u8 = 9;
    pub const MAP: u8 = 10;
    pub const ENUM: u8 = 11;
    pub const NONE: u8 = 12;
    pub const SOME: u8 = 13;
}

/// 값을 `out` 뒤에 붙인다.
pub fn encode(value: &Value, dict: &Dictionary, out: &mut Vec<u8>) {
    match value {
        Value::Unit => out.push(tag::UNIT),
        Value::Bool(false) => out.push(tag::FALSE),
        Value::Bool(true) => out.push(tag::TRUE),
        Value::Int(i) => {
            out.push(tag::INT);
            #[expect(clippy::cast_sign_loss, reason = "지그재그: 비트 재해석이 목적")]
            let zigzag = ((i << 1) ^ (i >> 127)) as u128;
            write_varint(out, zigzag);
        }
        Value::F32(f) => {
            out.push(tag::F32);
            out.extend_from_slice(&f.to_bits().to_le_bytes());
        }
        Value::F64(f) => {
            out.push(tag::F64);
            out.extend_from_slice(&f.to_bits().to_le_bytes());
        }
        Value::String(s) => {
            out.push(tag::STRING);
            write_str(out, s);
        }
        Value::List(items) | Value::Tuple(items) => {
            out.push(if matches!(value, Value::List(_)) {
                tag::LIST
            } else {
                tag::TUPLE
            });
            write_len(out, items.len());
            for item in items {
                encode(item, dict, out);
            }
        }
        Value::Struct(fields) => {
            out.push(tag::STRUCT);
            write_len(out, fields.len());
            for (name, field) in fields {
                write_name(out, dict, name);
                encode(field, dict, out);
            }
        }
        Value::Map(entries) => {
            out.push(tag::MAP);
            write_len(out, entries.len());
            for (key, entry) in entries {
                encode(key, dict, out);
                encode(entry, dict, out);
            }
        }
        Value::Enum { variant, data } => {
            out.push(tag::ENUM);
            write_name(out, dict, variant);
            encode(data, dict, out);
        }
        Value::Option(None) => out.push(tag::NONE),
        Value::Option(Some(inner)) => {
            out.push(tag::SOME);
            encode(inner, dict, out);
        }
    }
}

/// 중첩 깊이 (단순 값 = 0, 그 안에 든 값마다 +1). 받는 쪽은 이것이 [`MAX_DEPTH`]를 넘으면 거부한다.
#[must_use]
pub fn nesting(value: &Value) -> usize {
    // 재귀 대신 명시적 스택 (깊은 값에서도 스택이 넘치지 않게)
    let mut deepest = 0;
    let mut stack = vec![(value, 0usize)];
    while let Some((value, depth)) = stack.pop() {
        deepest = deepest.max(depth);
        let next = depth + 1;
        match value {
            Value::List(items) | Value::Tuple(items) => {
                stack.extend(items.iter().map(|v| (v, next)));
            }
            Value::Struct(fields) => stack.extend(fields.iter().map(|(_, v)| (v, next))),
            Value::Map(entries) => {
                for (key, entry) in entries {
                    stack.push((key, next));
                    stack.push((entry, next));
                }
            }
            Value::Enum { data, .. } => stack.push((data, next)),
            Value::Option(Some(inner)) => stack.push((inner, next)),
            _ => {}
        }
    }
    deepest
}

/// 받는 쪽이 읽을 수 있는 깊이인지 (보내기 전에 확인).
#[must_use]
pub fn fits_depth(value: &Value) -> bool {
    nesting(value) <= MAX_DEPTH
}

/// 값 하나를 새 버퍼로.
#[must_use]
pub fn to_bytes(value: &Value, dict: &Dictionary) -> Vec<u8> {
    let mut out = Vec::new();
    encode(value, dict, &mut out);
    out
}

/// 바이트 전체가 값 하나여야 한다.
///
/// # Errors
/// 깨졌거나, 너무 깊거나, 값 뒤에 바이트가 남으면 [`DecodeError`].
pub fn from_bytes(bytes: &[u8], dict: &Dictionary) -> Result<Value, DecodeError> {
    let mut reader = Reader::new(bytes, dict);
    let value = reader.value(0)?;
    match bytes.len() - reader.pos {
        0 => Ok(value),
        rest => Err(DecodeError::Trailing(rest)),
    }
}

/// 바이트 앞부분에서 값 하나를 읽고, 읽은 바이트 수를 함께 돌려준다 (여러 값을 이어 붙인 메시지용).
///
/// # Errors
/// 깨졌거나 너무 깊으면 [`DecodeError`].
pub fn decode_prefix(bytes: &[u8], dict: &Dictionary) -> Result<(Value, usize), DecodeError> {
    let mut reader = Reader::new(bytes, dict);
    let value = reader.value(0)?;
    Ok((value, reader.pos))
}

/// 부호 없는 varint (LEB128)를 붙인다.
pub fn write_varint(out: &mut Vec<u8>, mut v: u128) {
    loop {
        let byte = u8::try_from(v & 0x7f).unwrap_or(0);
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn write_len(out: &mut Vec<u8>, len: usize) {
    write_varint(out, len as u128);
}

/// 문자열(길이 + UTF-8)을 붙인다.
pub fn write_str(out: &mut Vec<u8>, s: &str) {
    write_len(out, s.len());
    out.extend_from_slice(s.as_bytes());
}

/// 바이트 읽기 커서. 메시지 형식(`message.rs`)도 쓴다.
#[derive(Debug)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
    dict: &'a Dictionary,
}

impl<'a> Reader<'a> {
    /// 처음부터 읽는다.
    #[must_use]
    pub fn new(bytes: &'a [u8], dict: &'a Dictionary) -> Self {
        Self {
            bytes,
            pos: 0,
            dict,
        }
    }

    /// 남은 바이트 수.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    /// 한 바이트.
    ///
    /// # Errors
    /// 끝이면 [`DecodeError::Eof`].
    pub fn byte(&mut self) -> Result<u8, DecodeError> {
        let byte = *self.bytes.get(self.pos).ok_or(DecodeError::Eof)?;
        self.pos += 1;
        Ok(byte)
    }

    /// `n`바이트.
    ///
    /// # Errors
    /// 모자라면 [`DecodeError::Eof`].
    pub fn take(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let end = self.pos.checked_add(n).ok_or(DecodeError::Eof)?;
        let slice = self.bytes.get(self.pos..end).ok_or(DecodeError::Eof)?;
        self.pos = end;
        Ok(slice)
    }

    /// 부호 없는 varint.
    ///
    /// # Errors
    /// 끝나거나 128비트를 넘으면 에러.
    pub fn varint(&mut self) -> Result<u128, DecodeError> {
        let mut v: u128 = 0;
        for shift in (0..128).step_by(7) {
            let byte = self.byte()?;
            let bits = u128::from(byte & 0x7f);
            if shift == 126 && bits > 0b11 {
                return Err(DecodeError::Overflow);
            }
            v |= bits << shift;
            if byte & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(DecodeError::Overflow)
    }

    /// `u64` varint.
    ///
    /// # Errors
    /// 범위를 넘으면 [`DecodeError::Overflow`].
    pub fn varint_u64(&mut self) -> Result<u64, DecodeError> {
        u64::try_from(self.varint()?).map_err(|_| DecodeError::Overflow)
    }

    /// 길이: 항목마다 최소 `min_item`바이트라고 보고 남은 바이트로 상한을 건다.
    fn len(&mut self, min_item: usize) -> Result<usize, DecodeError> {
        let len = self.varint_u64()?;
        let max = self.remaining() / min_item.max(1);
        match usize::try_from(len) {
            Ok(n) if n <= max => Ok(n),
            _ => Err(DecodeError::BadLength(len)),
        }
    }

    /// 문자열.
    ///
    /// # Errors
    /// 깨졌으면 에러.
    pub fn string(&mut self) -> Result<String, DecodeError> {
        let len = self.len(1)?;
        let bytes = self.take(len)?;
        String::from_utf8(bytes.to_vec()).map_err(|_| DecodeError::Utf8)
    }

    /// 이름 (사전 번호 또는 문자열).
    ///
    /// # Errors
    /// 사전에 없는 번호이거나 깨졌으면 에러.
    pub fn name(&mut self) -> Result<String, DecodeError> {
        match self.varint_u64()? {
            0 => self.string(),
            n => usize::try_from(n - 1)
                .ok()
                .and_then(|i| self.dict.names.get(i))
                .cloned()
                .ok_or(DecodeError::UnknownName(n - 1)),
        }
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    fn items(&mut self, depth: usize) -> Result<Vec<Value>, DecodeError> {
        let len = self.len(1)?;
        (0..len).map(|_| self.value(depth + 1)).collect()
    }

    /// 값 하나.
    ///
    /// # Errors
    /// 깨졌거나 너무 깊으면 [`DecodeError`].
    pub fn value(&mut self, depth: usize) -> Result<Value, DecodeError> {
        if depth > MAX_DEPTH {
            return Err(DecodeError::TooDeep);
        }
        Ok(match self.byte()? {
            tag::UNIT => Value::Unit,
            tag::FALSE => Value::Bool(false),
            tag::TRUE => Value::Bool(true),
            tag::INT => {
                let z = self.varint()?;
                #[expect(
                    clippy::cast_possible_wrap,
                    reason = "지그재그 복원: 비트 재해석이 목적"
                )]
                let i = ((z >> 1) as i128) ^ -((z & 1) as i128);
                Value::Int(i)
            }
            tag::F32 => Value::F32(f32::from_bits(u32::from_le_bytes(self.array()?))),
            tag::F64 => Value::F64(f64::from_bits(u64::from_le_bytes(self.array()?))),
            tag::STRING => Value::String(self.string()?),
            tag::LIST => Value::List(self.items(depth)?),
            tag::TUPLE => Value::Tuple(self.items(depth)?),
            tag::STRUCT => {
                let len = self.len(2)?;
                let mut fields = Vec::with_capacity(len);
                for _ in 0..len {
                    let name = self.name()?;
                    fields.push((name, self.value(depth + 1)?));
                }
                Value::Struct(fields)
            }
            tag::MAP => {
                let len = self.len(2)?;
                let mut entries = Vec::with_capacity(len);
                for _ in 0..len {
                    let key = self.value(depth + 1)?;
                    entries.push((key, self.value(depth + 1)?));
                }
                Value::Map(entries)
            }
            tag::ENUM => {
                let variant = self.name()?;
                let data = Box::new(self.value(depth + 1)?);
                Value::Enum { variant, data }
            }
            tag::NONE => Value::Option(None),
            tag::SOME => Value::Option(Some(Box::new(self.value(depth + 1)?))),
            other => return Err(DecodeError::BadTag(other)),
        })
    }
}
