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

/// 정수 필드에 정수 값의 실수(Luau 수, 타입 없는 JSON): 받는다. 소수부가 있거나 범위 밖이면 오류.
#[test]
fn integral_floats_fill_int_fields() {
    assert_eq!(u32::from_value(&Value::F64(3.0)).unwrap(), 3);
    assert_eq!(i8::from_value(&Value::F32(-4.0)).unwrap(), -4);
    assert!(u32::from_value(&Value::F64(3.5)).is_err(), "소수부");
    assert!(u8::from_value(&Value::F64(-1.0)).is_err(), "범위 밖");
    assert!(u64::from_value(&Value::F64(f64::NAN)).is_err());
    assert!(i64::from_value(&Value::F64(1e300)).is_err());
    // 다른 변형의 데이터·None이던 Option·빈 Vec처럼 틀 없이 만든 값
    let attack = Value::Enum {
        variant: "Attack".into(),
        data: Box::new(Value::Struct(vec![
            ("power".into(), Value::F64(7.0)),
            ("target".into(), Value::String("orc".into())),
        ])),
    };
    assert_eq!(
        State::from_value(&attack).unwrap(),
        State::Attack {
            target: "orc".into(),
            power: 7
        }
    );
    assert_eq!(
        Option::<u32>::from_value(&Value::Option(Some(Box::new(Value::F64(2.0))))).unwrap(),
        Some(2)
    );
    assert_eq!(
        Vec::<i32>::from_value(&Value::List(vec![Value::F64(1.0), Value::F64(-2.0)])).unwrap(),
        vec![1, -2]
    );
    // 정수는 정수로 쓴다 (RON 왕복은 그대로)
    assert_eq!(ron::to_string(&7_u32.to_value()), "7");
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

mod json_bridge {
    use super::{Health, Loadout, Name, State};
    use crate::json::{from_json, schema, set_path, to_json};
    use crate::{Reflect, ReflectError};
    use serde_json::json;

    fn loadout() -> Loadout {
        Loadout {
            slots: vec!["검".into()],
            offset: [0.1, 0.0, -2.5],
            pet: None,
            state: State::Attack {
                target: "Slime".into(),
                power: 7,
            },
            stats: Health {
                current: 21.999_893,
                max: 30.0,
            },
            cache: 0,
        }
    }

    #[test]
    fn json_round_trip_keeps_shape_and_short_floats() {
        let value = loadout();
        let info = Loadout::type_info();
        let json = to_json(&value.to_value(), &info);
        assert_eq!(
            json,
            json!({
                "slots": ["검"],
                "offset": [0.1, 0.0, -2.5],
                "pet": null,
                "state": { "Attack": { "target": "Slime", "power": 7 } },
                "stats": { "current": 21.999_893, "max": 30.0 },
            })
        );
        let back = Loadout::from_value(&from_json(&json, &info).unwrap()).unwrap();
        assert_eq!(back, value);

        // 필드 하나짜리 튜플 구조체는 감싸지 않는다.
        let name = Name("Slime".into());
        assert_eq!(
            to_json(&name.to_value(), &Name::type_info()),
            json!("Slime")
        );
        let state = State::Walk(1.5);
        assert_eq!(
            to_json(&state.to_value(), &State::type_info()),
            json!({"Walk": 1.5})
        );
    }

    #[test]
    fn json_errors_name_the_path() {
        let info = Loadout::type_info();
        let mut json = to_json(&loadout().to_value(), &info);
        json["stats"]["curent"] = json!(1.0);
        let err = from_json(&json, &info).unwrap_err();
        assert!(
            matches!(&err, ReflectError::UnknownField { field, expected, .. }
                if field == "curent" && expected == "current, max"),
            "{err}"
        );

        let err = from_json(&json!({"Run": 1}), &State::type_info()).unwrap_err();
        assert!(matches!(err, ReflectError::UnknownVariant { .. }));

        let err =
            from_json(&json!({"current": "많이", "max": 1}), &Health::type_info()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "current: 숫자을(를) 기대했지만 문자열이(가) 왔습니다"
        );
    }

    #[test]
    fn set_path_changes_one_field() {
        let info = Loadout::type_info();
        let mut value = loadout().to_value();
        set_path(&mut value, &info, "stats.max", &json!(50)).unwrap();
        set_path(&mut value, &info, "offset.2", &json!(1.0)).unwrap();
        set_path(&mut value, &info, "state.Attack.power", &json!(9)).unwrap();
        let back = Loadout::from_value(&value).unwrap();
        assert!((back.stats.max - 50.0).abs() < f32::EPSILON);
        assert!((back.offset[2] - 1.0).abs() < f32::EPSILON);
        assert_eq!(
            back.state,
            State::Attack {
                target: "Slime".into(),
                power: 9
            }
        );

        let err = set_path(&mut value, &info, "stats.hp", &json!(1)).unwrap_err();
        assert!(matches!(err, ReflectError::UnknownField { .. }), "{err}");
    }

    #[test]
    fn schema_describes_fields_with_docs() {
        let s = schema(&Health::type_info());
        assert_eq!(s["type"], "object");
        assert_eq!(s["description"], "체력. 0이 되면 쓰러진다.");
        assert_eq!(s["properties"]["max"]["type"], "number");
        assert_eq!(s["properties"]["max"]["description"], "최대 체력");
        assert_eq!(s["required"], json!(["current", "max"]));

        let s = schema(&Loadout::type_info());
        assert_eq!(
            s["required"],
            json!(["slots", "offset", "state", "stats"]),
            "Option은 선택"
        );
        assert_eq!(s["properties"]["offset"]["items"]["type"], "number");
        assert_eq!(s["properties"]["state"]["oneOf"][0]["const"], "Idle");
    }
}
