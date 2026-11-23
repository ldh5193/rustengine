//! 타입 정보 — UE의 `UStruct`/`FProperty` 메타데이터에 해당. 스키마 내보내기·인스펙터·문서가 이것을 읽는다.

/// 타입 하나의 모양.
#[derive(Debug, Clone)]
pub struct TypeInfo {
    /// 짧은 이름 (`Health`). 씬 파일의 컴포넌트 키.
    pub name: &'static str,
    /// 전체 경로 (`my_game::combat::Health`).
    pub type_path: &'static str,
    /// `///` 문서 주석.
    pub docs: &'static str,
    /// 모양.
    pub kind: TypeKind,
}

/// 타입의 모양.
#[derive(Debug, Clone)]
pub enum TypeKind {
    /// 이름 있는 필드: `struct A { x: f32 }`.
    Struct(&'static [FieldInfo]),
    /// 번호 필드: `struct A(f32, f32)`. 필드 이름은 `"0"`, `"1"`.
    TupleStruct(&'static [FieldInfo]),
    /// 필드 없음: `struct Marker;`.
    Unit,
    /// enum.
    Enum(&'static [VariantInfo]),
    /// 기본 타입 (`f32`, `String` ..).
    Primitive,
    /// 리스트 (`Vec<T>`, `[T; N]`). 요소 타입 정보.
    List(fn() -> TypeInfo),
    /// `Option<T>`. 안쪽 타입 정보.
    Option(fn() -> TypeInfo),
}

/// 필드 하나.
#[derive(Debug, Clone)]
pub struct FieldInfo {
    /// 필드 이름.
    pub name: &'static str,
    /// 타입 이름 (소스에 적힌 그대로, 공백 제거: `Vec<u32>`, `[f32;3]`).
    pub type_name: &'static str,
    /// `///` 문서 주석.
    pub docs: &'static str,
    /// 필드 타입의 타입 정보 (중첩 타입을 따라가 스키마 전체를 만들 때 쓴다).
    pub type_info: fn() -> TypeInfo,
}

/// enum 변형 하나.
#[derive(Debug, Clone)]
pub struct VariantInfo {
    /// 변형 이름.
    pub name: &'static str,
    /// `///` 문서 주석.
    pub docs: &'static str,
    /// 변형의 데이터 모양.
    pub kind: VariantKind,
}

/// enum 변형의 데이터 모양.
#[derive(Debug, Clone)]
pub enum VariantKind {
    /// 데이터 없음: `Idle`.
    Unit,
    /// 번호 필드: `Move(f32)`.
    Tuple(&'static [FieldInfo]),
    /// 이름 있는 필드: `Move { speed: f32 }`.
    Struct(&'static [FieldInfo]),
}

impl TypeInfo {
    /// 스키마에서 이 타입을 가리키는 키. 이름 있는 타입은 이름, 리스트는 `[요소]`, 옵션은 `Option<안쪽>`.
    #[must_use]
    pub fn key(&self) -> String {
        match self.kind {
            TypeKind::List(item) => format!("[{}]", item().key()),
            TypeKind::Option(some) => format!("Option<{}>", some().key()),
            _ => self.name.to_owned(),
        }
    }
}
