# WASI SDK로 Luau를 wasm32-unknown-unknown에 빌드하는 환경 (mlua tests/wasm/setup.sh와 같은 설정)
# WASI_SDK = wasi-sdk-34.0 설치 폴더 (기본: %LOCALAPPDATA%/rustengine-tools/wasi-sdk-34.0-x86_64-windows)
W=${WASI_SDK:-$(cygpath -m "$LOCALAPPDATA" 2>/dev/null || echo "$LOCALAPPDATA")/rustengine-tools/wasi-sdk-34.0-x86_64-windows}; L=$W/share/wasi-sysroot/lib/wasm32-wasip1
export CC_wasm32_unknown_unknown=$W/bin/clang.exe CXX_wasm32_unknown_unknown=$W/bin/clang++.exe AR_wasm32_unknown_unknown=$W/bin/llvm-ar.exe
export CXXSTDLIB_wasm32_unknown_unknown=c++ CFLAGS_wasm32_unknown_unknown=--target=wasm32-wasip1
export LUAU_CXXFLAGS="--target=wasm32-wasip1 -fexceptions -fwasm-exceptions -mllvm -wasm-use-legacy-eh=false"
export CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS="-Lnative=$L/eh -Lnative=$L -lstatic=c++abi -lstatic=unwind -lstatic=wasi-emulated-process-clocks -lstatic=c"
