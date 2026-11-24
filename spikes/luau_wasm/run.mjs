// Node(V8, 브라우저와 같은 wasm 엔진)에서 WASI 가져오기로 실행. node run.mjs <wasm>
import { readFile } from 'node:fs/promises';
import { WASI } from 'node:wasi';
const wasi = new WASI({ version: 'preview1', args: [], env: {} });
const bytes = await readFile(process.argv[2]);
const t = performance.now();
const { instance } = await WebAssembly.instantiate(bytes, wasi.getImportObject());
console.log(`instantiate: ${(performance.now() - t).toFixed(1)} ms, wasm ${(bytes.length / 1024).toFixed(0)} KB`);
wasi.initialize(instance);
const failures = instance.exports.run();
process.exit(failures === 0 ? 0 : 1);
