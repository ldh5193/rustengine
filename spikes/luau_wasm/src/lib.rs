//! M5 스파이크: Luau(mlua)를 엔진 웹 대상(wasm32-unknown-unknown)으로 빌드해 브라우저와 같은 조건에서 돌린다.
//! C 런타임은 WASI SDK의 wasi-libc (호스트가 WASI 가져오기 + wasm 예외를 제공해야 함).
#![cfg(target_family = "wasm")]

use std::alloc::{GlobalAlloc, Layout};
use std::ffi::{CString, c_char, c_void};
use std::time::Duration;

use mlua::{Error, Lua, LuaOptions, StdLib, VmState};

// Rust와 wasi-libc가 같은 할당자를 써야 한다 (mlua docs/wasm32.md)
struct WasiAllocator;
unsafe extern "C" {
    fn posix_memalign(ptr: *mut *mut c_void, align: usize, size: usize) -> i32;
    fn free(ptr: *mut c_void);
    fn puts(s: *const c_char) -> i32;
    fn fflush(f: *mut c_void) -> i32;
    fn clock_gettime(id: u32, ts: *mut Timespec) -> i32;
}
#[repr(C)]
struct Timespec {
    sec: i64,
    nsec: i64,
}
unsafe impl GlobalAlloc for WasiAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut ptr = std::ptr::null_mut();
        if unsafe {
            posix_memalign(
                &mut ptr,
                layout.align().max(size_of::<usize>()),
                layout.size(),
            )
        } != 0
        {
            return std::ptr::null_mut();
        }
        ptr.cast()
    }
    unsafe fn dealloc(&self, ptr: *mut u8, _: Layout) {
        unsafe { free(ptr.cast()) };
    }
}
#[global_allocator]
static ALLOCATOR: WasiAllocator = WasiAllocator;

fn say(s: &str) {
    let c = CString::new(s).unwrap();
    unsafe {
        puts(c.as_ptr());
        fflush(std::ptr::null_mut())
    };
}
fn now() -> Duration {
    let mut ts = Timespec { sec: 0, nsec: 0 };
    unsafe { clock_gettime(1, &mut ts) }; // CLOCK_MONOTONIC
    Duration::new(ts.sec as u64, ts.nsec as u32)
}

fn check(name: &str, ok: bool, failures: &mut u32) {
    say(&format!("{} {name}", if ok { "PASS" } else { "FAIL" }));
    if !ok {
        *failures += 1;
    }
}

/// 0 = 모두 통과
#[unsafe(no_mangle)]
pub extern "C" fn run() -> u32 {
    let mut f = 0;
    let lua = Lua::new_with(StdLib::ALL_SAFE, LuaOptions::default()).unwrap();
    lua.sandbox(true).unwrap();

    check(
        "eval",
        lua.load("local t = 0 for i = 1, 1000 do t += i end return t")
            .eval::<i64>()
            .ok()
            == Some(500500),
        &mut f,
    );
    say("-- syntax");
    check(
        "syntax error -> Err",
        matches!(lua.load("local =").exec(), Err(Error::SyntaxError { .. })),
        &mut f,
    );
    say("-- runtime");
    check(
        "runtime error -> Err",
        matches!(
            lua.load("error('boom')").exec(),
            Err(Error::RuntimeError(_))
        ),
        &mut f,
    );
    check(
        "pcall catches",
        lua.load("return pcall(function() error('x') end)")
            .eval::<bool>()
            .ok()
            == Some(false),
        &mut f,
    );
    let fail = lua
        .create_function(|_, ()| Err::<(), _>(Error::runtime("rust err")))
        .unwrap();
    lua.globals().set("fail", fail).unwrap();
    check(
        "rust callback error",
        matches!(lua.load("fail()").exec(), Err(Error::CallbackError { .. })),
        &mut f,
    );
    check(
        "sandbox: no os.execute/io",
        lua.load("return io == nil and (os.execute == nil)")
            .eval::<bool>()
            .ok()
            == Some(true),
        &mut f,
    );

    // 엔진처럼: 인터럽트로 무한 루프 중단
    let start = now();
    lua.set_interrupt(move |_| {
        if now() - start > Duration::from_millis(250) {
            Err(Error::runtime("budget"))
        } else {
            Ok(VmState::Continue)
        }
    });
    let r = lua.load("while true do end").exec();
    lua.remove_interrupt();
    check(
        &format!("interrupt stops infinite loop ({r:?})")
            .chars()
            .take(80)
            .collect::<String>(),
        r.is_err() || now() - start < Duration::from_secs(2),
        &mut f,
    );

    // 코루틴
    let co = lua
        .load("local n = ...; coroutine.yield(n); return n * 2")
        .into_function()
        .unwrap();
    let th = lua.create_thread(co).unwrap();
    check(
        "coroutine",
        th.resume::<i32>(21).ok() == Some(21) && th.resume::<i32>(()).ok() == Some(42),
        &mut f,
    );

    // 바이트코드
    let bc = mlua::chunk::Compiler::new()
        .set_optimization_level(2)
        .compile("return 1 + 2");
    check("bytecode compile", bc.is_ok(), &mut f);

    // 경계 비용
    let add = lua
        .create_function(|_, (a, b): (f64, f64)| Ok(a + b))
        .unwrap();
    lua.globals().set("add", add).unwrap();
    let n = 1_000_000u32;
    let g: mlua::Function = lua
        .load("return function(n) local s = 0 for i = 1, n do s = add(s, 1) end return s end")
        .eval()
        .unwrap();
    let t = now();
    let _: f64 = g.call(n).unwrap();
    say(&format!(
        "luau->rust call: {:.1} ns",
        (now() - t).as_nanos() as f64 / f64::from(n)
    ));
    let h: mlua::Function = lua
        .load("return function(x) return x + 1 end")
        .eval()
        .unwrap();
    let t = now();
    let mut x = 0.0f64;
    for _ in 0..n {
        x = h.call(x).unwrap();
    }
    say(&format!(
        "rust->luau call: {:.1} ns (x={x})",
        (now() - t).as_nanos() as f64 / f64::from(n)
    ));
    let p: mlua::Function = lua
        .load("return function(n) local s = 0 for i = 1, n do s += i * 0.5 end return s end")
        .eval()
        .unwrap();
    let t = now();
    let _: f64 = p.call(n).unwrap();
    say(&format!(
        "pure luau iter: {:.1} ns",
        (now() - t).as_nanos() as f64 / f64::from(n)
    ));
    say(&format!("failures: {f}"));
    f
}

/// wasm-bindgen 경로(엔진 웹 빌드와 같은 도구)로도 내보낸다.
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn run_web() -> u32 {
    run()
}
