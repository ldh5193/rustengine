//! 수학 타입(glam)의 리플렉션. 씬 파일에는 `(x: 1.0, y: 2.0, z: 0.0)`처럼 필드 이름으로 적힌다.

use glam::{DVec2, DVec3, Quat, Vec2, Vec3, Vec4};

use crate::__private::{field, struct_fields};
use crate::{FieldInfo, Reflect, ReflectError, TypeInfo, TypeKind, Value};

macro_rules! reflect_vector {
    ($ty:ident, $path:literal, $scalar:ty, $scalar_name:literal, $ctor:path, [$($f:ident),+], $docs:literal) => {
        impl Reflect for $ty {
            fn type_info() -> TypeInfo {
                static FIELDS: &[FieldInfo] = &[$(FieldInfo {
                    name: stringify!($f),
                    type_name: $scalar_name,
                    docs: "",
                    type_info: <$scalar as Reflect>::type_info,
                }),+];
                TypeInfo {
                    name: stringify!($ty),
                    type_path: $path,
                    docs: $docs,
                    kind: TypeKind::Struct(FIELDS),
                }
            }

            fn to_value(&self) -> Value {
                Value::Struct(vec![$((stringify!($f).to_owned(), self.$f.to_value())),+])
            }

            fn from_value(value: &Value) -> Result<Self, ReflectError> {
                let fields = struct_fields(value, stringify!($ty))?;
                Ok($ctor($(field::<$scalar>(fields, stringify!($f), stringify!($ty))?),+))
            }
        }
    };
}

reflect_vector!(
    Vec2,
    "glam::Vec2",
    f32,
    "f32",
    Vec2::new,
    [x, y],
    "2차원 벡터 (f32)"
);
reflect_vector!(
    Vec3,
    "glam::Vec3",
    f32,
    "f32",
    Vec3::new,
    [x, y, z],
    "3차원 벡터 (f32)"
);
reflect_vector!(
    Vec4,
    "glam::Vec4",
    f32,
    "f32",
    Vec4::new,
    [x, y, z, w],
    "4차원 벡터 (f32)"
);
reflect_vector!(
    DVec2,
    "glam::DVec2",
    f64,
    "f64",
    DVec2::new,
    [x, y],
    "2차원 벡터 (f64, 위치용)"
);
reflect_vector!(
    DVec3,
    "glam::DVec3",
    f64,
    "f64",
    DVec3::new,
    [x, y, z],
    "3차원 벡터 (f64, 위치용)"
);
reflect_vector!(
    Quat,
    "glam::Quat",
    f32,
    "f32",
    Quat::from_xyzw,
    [x, y, z, w],
    "회전 (단위 쿼터니언)"
);

#[cfg(test)]
mod tests {
    use glam::{DVec3, Quat};

    use crate::{Reflect, ron};

    #[test]
    fn vectors_round_trip_through_ron() {
        let v = DVec3::new(12_345_678.125, -0.5, 3.0);
        let text = ron::to_string(&v.to_value());
        assert_eq!(text, "(x: 12345678.125, y: -0.5, z: 3.0)");
        assert_eq!(
            DVec3::from_value(&ron::from_str(&text).unwrap()).unwrap(),
            v
        );
        let q = Quat::from_rotation_z(0.5);
        let back =
            Quat::from_value(&ron::from_str(&ron::to_string(&q.to_value())).unwrap()).unwrap();
        assert_eq!(back, q);
    }
}
