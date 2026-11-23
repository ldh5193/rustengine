use crate::{Reflect, ReflectError, TypeKind, Value, ron};

/// 체력. 0이 되면 쓰러진다.
#[derive(Reflect, Debug, PartialEq, Default)]
struct Health {
    /// 현재 체력
    current: f32,
    /// 최대 체력
    max: f32,
}

#[derive(Reflect, Debug, PartialEq)]
struct Name(String);

#[derive(Reflect, Debug, PartialEq)]
struct Player;

#[derive(Reflect, Debug, PartialEq)]
enum State {
    Idle,
    Walk(f32),
    Attack { target: String, power: u32 },
}

#[derive(Reflect, Debug, PartialEq)]
struct Loadout {
    slots: Vec<String>,
    offset: [f32; 3],
    pet: Option<String>,
    state: State,
    stats: Health,
    #[reflect(skip)]
    cache: u64,
}

fn round_trip<T: Reflect + std::fmt::Debug + PartialEq>(value: &T) -> String {
    let text = ron::to_string(&value.to_value());
    let parsed = ron::from_str(&text).unwrap_or_else(|e| panic!("파싱 실패 {e}: {text}"));
    let back = T::from_value(&parsed).unwrap();
    assert_eq!(&back, value, "왕복 결과가 다름: {text}");
    text
}

#[test]
fn type_info_has_fields_and_docs() {
    let info = Health::type_info();
    assert_eq!(info.name, "Health");
    assert!(info.type_path.ends_with("::Health"));
    assert_eq!(info.docs, "체력. 0이 되면 쓰러진다.");
    let TypeKind::Struct(fields) = info.kind else {
        panic!("구조체여야 함");
    };
    assert_eq!(fields.len(), 2);
    assert_eq!(
        (fields[0].name, fields[0].type_name, fields[0].docs),
        ("current", "f32", "현재 체력")
    );
}

#[test]
fn struct_round_trip_and_format() {
    let text = round_trip(&Health {
        current: 0.1,
        max: 100.0,
    });
    assert_eq!(
        text, "(current: 0.1, max: 100.0)",
        "f32 0.1은 0.1로, 100은 100.0으로"
    );
}

#[test]
fn tuple_unit_and_enum_round_trip() {
    assert_eq!(round_trip(&Name("플레이어".into())), "(\"플레이어\")");
    assert_eq!(round_trip(&Player), "()");
    assert_eq!(round_trip(&State::Idle), "Idle");
    assert_eq!(round_trip(&State::Walk(1.5)), "Walk(1.5)");
    assert_eq!(
        round_trip(&State::Attack {
            target: "boss".into(),
            power: 7
        }),
        "Attack(target: \"boss\", power: 7)"
    );
}

#[test]
fn nested_containers_round_trip_and_skip_field() {
    let loadout = Loadout {
        slots: vec!["sword".into(), "shield".into()],
        offset: [0.0, 1.5, -2.0],
        pet: None,
        state: State::Walk(2.0),
        stats: Health::default(),
        cache: 0,
    };
    let text = round_trip(&loadout);
    assert!(!text.contains("cache"), "skip 필드는 저장되지 않음: {text}");
    // 80자를 넘으면 여러 줄
    assert!(text.contains('\n'), "{text}");
}

#[test]
fn reading_is_lenient_where_unambiguous() {
    // 이름 있는 구조체 표기, 주석, 마지막 쉼표, 정수로 적은 실수
    let v = ron::from_str("Health( // 주석\n current: 5, /* 블록 */ max: 10, )").unwrap();
    assert_eq!(
        Health::from_value(&v).unwrap(),
        Health {
            current: 5.0,
            max: 10.0
        }
    );
    // 길이 1 튜플 구조체는 괄호 없이도
    assert_eq!(
        Name::from_value(&Value::String("a".into())).unwrap(),
        Name("a".into())
    );
}

#[test]
fn errors_name_the_field_and_position() {
    let v = ron::from_str("(current: \"많음\", max: 1.0)").unwrap();
    let err = Health::from_value(&v).unwrap_err();
    assert_eq!(
        err.to_string(),
        "current: 실수을(를) 기대했지만 문자열이(가) 왔습니다"
    );

    let err = Health::from_value(&ron::from_str("(current: 1.0)").unwrap()).unwrap_err();
    assert_eq!(
        err,
        ReflectError::MissingField {
            type_name: "Health",
            field: "max"
        }
    );

    let err = State::from_value(&ron::from_str("Run").unwrap()).unwrap_err();
    assert!(matches!(err, ReflectError::UnknownVariant { .. }));

    let err = ron::from_str("(\n  current: 1.0\n  max: 2.0)").unwrap_err();
    assert_eq!((err.line, err.column), (3, 3), "쉼표 빠진 위치: {err}");

    assert!(u8::from_value(&Value::Int(300)).is_err(), "범위 초과");
}

#[test]
fn string_escapes_round_trip() {
    let s = "따옴표 \" 역슬래시 \\ 줄바꿈 \n 탭 \t".to_owned();
    let text = ron::to_string(&s.to_value());
    assert_eq!(
        String::from_value(&ron::from_str(&text).unwrap()).unwrap(),
        s
    );
}

#[test]
fn float_edge_cases() {
    for v in [0.0_f32, -0.5, 1e-7, 3.402_823_5e38, 0.1 + 0.2] {
        let text = ron::to_string(&v.to_value());
        let back = f32::from_value(&ron::from_str(&text).unwrap()).unwrap();
        assert_eq!(back.to_bits(), v.to_bits(), "{v} → {text}");
    }
    assert_eq!(ron::to_string(&Value::F64(f64::NAN)), "NaN");
}
