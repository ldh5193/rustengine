# WASI SDK로 Luau를 wasm32-unknown-unknown에 빌드하는 환경 (mlua tests/wasm/setup.sh와 같은 설정)
W=C:/Users/DHLee/AppData/Local/rustengine-tools/wasi-sdk-34.0-x86_64-windows; L=C:/Users/DHLee/AppData/Local/rustengine-tools/wasi-sdk-34.0-x86_64-windows/share/wasi-sysroot/lib/wasm32-wasip1
export CC_wasm32_unknown_unknown=$W/bin/clang.exe CXX_wasm32_unknown_unknown=$W/bin/clang++.exe AR_wasm32_unknown_unknown=$W/bin/llvm-ar.exe
export CXXSTDLIB_wasm32_unknown_unknown=c++ CFLAGS_wasm32_unknown_unknown=--target=wasm32-wasip1
export LUAU_CXXFLAGS="--target=wasm32-wasip1 -fexceptions -fwasm-exceptions -mllvm -wasm-use-legacy-eh=false"
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-Lnative=$L/eh -Lnative=$L -lstatic=c++abi -lstatic=unwind -lstatic=wasi-emulated-process-clocks -lstatic=c"
