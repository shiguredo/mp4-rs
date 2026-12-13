// @ts-check
// Node.js では wasm を同期的に初期化し、require(esm) でも読み込めるようにする。
// トップレベル await を使うと require(esm) が失敗するため、initSync を使う。
import { readFileSync } from "node:fs";
import { initSync } from "./mp4_wasm.js";

const wasmBytes = readFileSync(new URL("./mp4_wasm_bg.wasm", import.meta.url));
initSync({ module: new WebAssembly.Module(wasmBytes) });

export * from "./mp4_wasm.js";
export { default } from "./mp4_wasm.js";
