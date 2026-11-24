//! `TypeId`를 키로 쓰는 해시맵. `TypeId`는 이미 컴파일러가 만든 고른 해시값이라 다시 해싱하지 않는다.
//!
//! 기본 `HashMap`은 해시 충돌 공격을 막는 `SipHash`를 쓴다. 키가 외부 입력이 아닌 타입 ID라면 필요 없는 비용이다
//! (리소스 조회는 프레임마다 수십 번 일어난다). UE 대응: `TMap`에 `GetTypeHash`를 그대로 쓰는 것과 같다.

use std::any::TypeId;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// `TypeId` 전용 해셔: 들어온 64비트 값을 그대로 해시로 쓴다.
#[derive(Default)]
pub(crate) struct TypeIdHasher(u64);

impl Hasher for TypeIdHasher {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write_u64(&mut self, value: u64) {
        self.0 = self.0.rotate_left(29) ^ value;
    }

    /// `TypeId`의 해시 방식이 바뀌어 바이트로 들어와도 동작하도록 FNV-1a로 섞는다.
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
}

/// `TypeId` → 값 맵.
pub(crate) type TypeIdMap<V> = HashMap<TypeId, V, BuildHasherDefault<TypeIdHasher>>;
