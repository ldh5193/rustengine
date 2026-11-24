// wasm-bindgen(--target web) 결과물을 브라우저처럼 불러 실행. WASI 가져오기는 shim이 넘겨준다 (브라우저에서는 browser_wasi_shim 같은 JS).
import { readFile } from 'node:fs/promises';
import init, { run_web } from './pkg/luau_wasm.js';
import { wasi } from './pkg/wasi_shim.mjs';
const exports = await init({ module_or_path: await readFile('./pkg/luau_wasm_bg.wasm') });
wasi.initialize({ exports: { memory: exports.memory } });
process.exit(run_web() === 0 ? 0 : 1);
