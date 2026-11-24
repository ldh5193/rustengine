use mlua::prelude::*;
use std::time::Instant;

fn main() -> LuaResult<()> {
    let lua = Lua::new();
    lua.sandbox(true)?;
    let v: i64 = lua.load("local t = 0 for i = 1, 1000 do t += i end return t").eval()?;
    println!("luau ok: {v}");

    // boundary cost: Rust fn called from Luau
    let add = lua.create_function(|_, (a, b): (f64, f64)| Ok(a + b))?;
    lua.globals().set("add", add)?;
    let f: LuaFunction = lua.load("return function(n) local s = 0 for i = 1, n do s = add(s, 1) end return s end").eval()?;
    let n = 1_000_000;
    let t = Instant::now();
    let _: f64 = f.call(n)?;
    println!("luau->rust call: {:.1} ns", t.elapsed().as_nanos() as f64 / n as f64);

    // Rust -> Luau call
    let g: LuaFunction = lua.load("return function(x) return x + 1 end").eval()?;
    let t = Instant::now();
    let mut x = 0.0f64;
    for _ in 0..n { x = g.call(x)?; }
    println!("rust->luau call: {:.1} ns (x={x})", t.elapsed().as_nanos() as f64 / n as f64);

    // pure luau loop
    let h: LuaFunction = lua.load("return function(n) local s = 0 for i = 1, n do s += i * 0.5 end return s end").eval()?;
    let t = Instant::now();
    let _: f64 = h.call(n)?;
    println!("pure luau iter: {:.1} ns", t.elapsed().as_nanos() as f64 / n as f64);

    // compile to bytecode
    let bc = mlua::chunk::Compiler::new().set_optimization_level(2).compile("return 1 + 2")?;
    println!("bytecode bytes: {}", bc.len());
    Ok(())
}
