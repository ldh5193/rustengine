//! 바인딩: 글자 안 `{엔티티:컴포넌트.필드|자릿수}`를 월드 값으로 채운다.

use engine_ecs::World;
use engine_reflect::Value;
use engine_scene::TypeRegistry;

use crate::UiError;

/// 템플릿 조각.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Part {
    /// 그대로 쓸 글자.
    Text(String),
    /// 채울 값.
    Bind(Binding),
    /// 번역 `{@키}` (번역문 안의 바인딩도 채운다).
    Tr(String),
}

/// `{엔티티:컴포넌트.필드|자릿수}` 하나.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    /// 이름·씬 키·ID.
    pub entity: String,
    /// 컴포넌트 이름.
    pub component: String,
    /// 컴포넌트 안 필드 경로 (비면 컴포넌트 전체).
    pub path: Vec<String>,
    /// 실수 소수 자릿수.
    pub digits: Option<usize>,
    /// 원문 (`{` `}` 제외, 오류 표시용).
    pub source: String,
}

/// 템플릿을 조각으로 나눈다.
///
/// # Errors
/// 닫히지 않은 `{`, `:`가 없는 바인딩, 잘못된 자릿수.
pub fn parse(template: &str) -> Result<Vec<Part>, UiError> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                text.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                text.push('}');
            }
            '{' => {
                let mut inner = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => inner.push(c),
                        None => return Err(UiError::Unclosed(inner)),
                    }
                }
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                if let Some(key) = inner.strip_prefix('@') {
                    parts.push(Part::Tr(key.trim().to_owned()));
                } else {
                    parts.push(Part::Bind(parse_binding(&inner)?));
                }
            }
            c => text.push(c),
        }
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    Ok(parts)
}

impl Binding {
    fn unknown_component(&self) -> UiError {
        UiError::UnknownComponent {
            binding: self.source.clone(),
            component: self.component.clone(),
        }
    }

    fn missing_component(&self) -> UiError {
        UiError::MissingComponent {
            binding: self.source.clone(),
            entity: self.entity.clone(),
            component: self.component.clone(),
        }
    }

    fn missing_field(&self, field: &str) -> UiError {
        UiError::MissingField {
            binding: self.source.clone(),
            field: field.to_owned(),
        }
    }
}

/// `엔티티:컴포넌트.필드|자릿수` (중괄호 없이). 진행 막대 `bind`도 이 형식.
///
/// # Errors
/// `:`가 없거나 컴포넌트가 비었거나 자릿수가 숫자가 아니면.
pub fn parse_binding(text: &str) -> Result<Binding, UiError> {
    let (body, digits) = match text.rsplit_once('|') {
        Some((body, d)) => (
            body,
            Some(
                d.trim()
                    .parse::<usize>()
                    .map_err(|_| UiError::Digits(text.to_owned()))?,
            ),
        ),
        None => (text, None),
    };
    let Some((entity, path)) = body.rsplit_once(':') else {
        return Err(UiError::BindingFormat(text.to_owned()));
    };
    let mut segments = path.trim().split('.').map(str::to_owned);
    let component = segments.next().unwrap_or_default();
    if entity.trim().is_empty() || component.is_empty() {
        return Err(UiError::BindingNames(text.to_owned()));
    }
    Ok(Binding {
        entity: entity.trim().to_owned(),
        component,
        path: segments.collect(),
        digits,
        source: text.to_owned(),
    })
}

/// 바인딩 값을 읽는다.
///
/// # Errors
/// 엔티티·컴포넌트·필드가 없을 때 이유.
pub fn read(world: &mut World, binding: &Binding) -> Result<Value, UiError> {
    let entity =
        engine_command::resolve_entity(world, &binding.entity).map_err(|e| UiError::Entity {
            binding: binding.source.clone(),
            message: e.message,
        })?;
    let registry = world
        .resource::<TypeRegistry>()
        .ok_or(UiError::NoRegistry)?;
    let registration = registry
        .get(&binding.component)
        .ok_or_else(|| binding.unknown_component())?;
    let mut value = registration
        .value_of(world, entity)
        .ok_or_else(|| binding.missing_component())?;
    for field in &binding.path {
        value = field_of(value, field).ok_or_else(|| binding.missing_field(field))?;
    }
    Ok(value)
}

/// 바인딩 값을 바꾼다: 지금 값을 `f`에 주고 돌려받은 값으로 컴포넌트를 다시 넣는다.
///
/// # Errors
/// 엔티티·컴포넌트·필드가 없거나 `f`가 `None`이거나 타입이 맞지 않을 때 이유.
pub fn write_with(
    world: &mut World,
    binding: &Binding,
    f: impl FnOnce(&Value) -> Option<Value>,
) -> Result<(), UiError> {
    let entity =
        engine_command::resolve_entity(world, &binding.entity).map_err(|e| UiError::Entity {
            binding: binding.source.clone(),
            message: e.message,
        })?;
    let registry = world
        .remove_resource::<TypeRegistry>()
        .ok_or(UiError::NoRegistry)?;
    let result = (|| {
        let registration = registry
            .get(&binding.component)
            .ok_or_else(|| binding.unknown_component())?;
        let mut value = registration
            .value_of(world, entity)
            .ok_or_else(|| binding.missing_component())?;
        let mut leaf = &mut value;
        for field in &binding.path {
            leaf = field_mut(leaf, field).ok_or_else(|| binding.missing_field(field))?;
        }
        *leaf = f(leaf).ok_or_else(|| UiError::ValueKind(binding.source.clone()))?;
        registration
            .insert(world, entity, &value)
            .map_err(|source| UiError::Insert {
                binding: binding.source.clone(),
                source,
            })
    })();
    world.insert_resource(registry);
    result
}

fn field_mut<'a>(value: &'a mut Value, field: &str) -> Option<&'a mut Value> {
    match value {
        Value::Struct(fields) => fields.iter_mut().find(|(n, _)| n == field).map(|(_, v)| v),
        Value::Tuple(items) | Value::List(items) => {
            let i: usize = field.parse().ok()?;
            items.get_mut(i)
        }
        Value::Enum { data, .. } => field_mut(data, field),
        Value::Option(Some(inner)) => field_mut(inner, field),
        _ => None,
    }
}

fn field_of(value: Value, field: &str) -> Option<Value> {
    match value {
        Value::Struct(fields) => fields.into_iter().find(|(n, _)| n == field).map(|(_, v)| v),
        Value::Tuple(items) | Value::List(items) => {
            let i: usize = field.parse().ok()?;
            items.into_iter().nth(i)
        }
        Value::Enum { data, .. } => field_of(*data, field),
        Value::Option(Some(inner)) => field_of(*inner, field),
        _ => None,
    }
}

/// 값을 화면 글자로 바꾼다.
#[must_use]
pub fn format(value: &Value, digits: Option<usize>) -> String {
    match (value, digits) {
        (Value::F32(v), Some(d)) => format!("{v:.d$}"),
        (Value::F64(v), Some(d)) => format!("{v:.d$}"),
        (Value::F32(v), None) => v.to_string(),
        (Value::F64(v), None) => v.to_string(),
        (Value::Int(v), _) => v.to_string(),
        (Value::Bool(v), _) => v.to_string(),
        (Value::String(s), _) => s.clone(),
        (Value::Enum { variant, data }, _) if matches!(**data, Value::Unit) => variant.clone(),
        (Value::Option(None), _) => String::new(),
        (Value::Option(Some(inner)), _) => format(inner, digits),
        (other, _) => engine_reflect::ron::to_string(other),
    }
}

/// 값을 수로 (진행 막대). 수가 아니면 `None`.
#[must_use]
pub fn number(value: &Value) -> Option<f64> {
    match value {
        Value::F32(v) => Some(f64::from(*v)),
        Value::F64(v) => Some(*v),
        #[expect(clippy::cast_precision_loss, reason = "UI에 보일 정수 (2^53 미만)")]
        Value::Int(v) => Some(*v as f64),
        Value::Bool(v) => Some(if *v { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// 템플릿을 채운다. 실패한 바인딩은 `{?원문}`으로 남기고 이유를 `errors`에 넣는다.
pub fn render(world: &mut World, parts: &[Part], errors: &mut Vec<String>) -> String {
    let mut out = String::new();
    for part in parts {
        match part {
            Part::Text(t) => out.push_str(t),
            Part::Tr(key) => {
                let found = world
                    .resource::<crate::Localization>()
                    .and_then(|l| l.get(key).map(str::to_owned));
                match found.map(|text| parse(&text).map(|p| (text, p))) {
                    Some(Ok((_, inner))) if !inner.iter().any(|p| matches!(p, Part::Tr(_))) => {
                        out.push_str(&render(world, &inner, errors));
                    }
                    Some(Ok((text, _))) => {
                        out.push_str(&text);
                        errors.push(format!("`@{key}`: 번역 안에서 다른 번역은 쓸 수 없습니다"));
                    }
                    Some(Err(e)) => {
                        out.push_str(key);
                        errors.push(format!("`@{key}`: {e}"));
                    }
                    None => {
                        let locale =
                            world
                                .resource_mut::<crate::Localization>()
                                .map_or_default(|l| {
                                    l.missing.insert((l.locale.clone(), key.clone()));
                                    l.locale.clone()
                                });
                        out.push_str("{?@");
                        out.push_str(key);
                        out.push('}');
                        errors.push(format!("`@{key}`: 번역 없음 ({locale})"));
                    }
                }
            }
            Part::Bind(b) => match read(world, b) {
                Ok(v) => out.push_str(&format(&v, b.digits)),
                Err(e) => {
                    out.push_str("{?");
                    out.push_str(&b.source);
                    out.push('}');
                    errors.push(e.to_string());
                }
            },
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use engine_reflect::Value;

    use super::{Part, format, parse, parse_binding};

    #[test]
    fn parses_text_bindings_and_escapes() {
        let parts = parse("동전 {Player:Player.coins} {{x}} {hud/bar:Health.current|1}").unwrap();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], Part::Text("동전 ".into()));
        let Part::Bind(b) = &parts[1] else { panic!() };
        assert_eq!(
            (b.entity.as_str(), b.component.as_str()),
            ("Player", "Player")
        );
        assert_eq!(b.path, vec!["coins".to_owned()]);
        assert_eq!(parts[2], Part::Text(" {x} ".into()));
        let Part::Bind(b) = &parts[3] else { panic!() };
        assert_eq!(b.entity, "hud/bar");
        assert_eq!(b.digits, Some(1));
    }

    #[test]
    fn reports_bad_templates() {
        assert!(parse("a {Player").is_err());
        assert!(
            parse("{Player.coins}")
                .unwrap_err()
                .to_string()
                .contains("엔티티:컴포넌트")
        );
        assert!(parse_binding("P:Health.current|x").is_err());
    }

    #[test]
    fn formats_values() {
        assert_eq!(format(&Value::F32(1.25), Some(1)), "1.2");
        assert_eq!(format(&Value::F32(3.0), None), "3");
        assert_eq!(format(&Value::Int(7), Some(2)), "7");
        let idle = Value::Enum {
            variant: "Idle".into(),
            data: Box::new(Value::Unit),
        };
        assert_eq!(format(&idle, None), "Idle");
    }
}
