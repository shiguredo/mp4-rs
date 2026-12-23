// wasm-bindgen の生成物と手書きの JavaScript / TypeScript 宣言を dist に配置する。
//
// ブラウザー向けには --target web の生成物を使い、Node.js 向けの型定義には
// --target nodejs の .d.ts を使う。Node.js 向けの初期化はブラウザー向けの
// initSync() を node.js の中で呼び出し、同梱する .wasm は 1 個に保つ。

import { cpSync, existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";

import { packageDirectory, packageJsonPath, readCargoVersion } from "./package-info.mjs";

const webWasmDirectory = resolve(packageDirectory, "../wasm/pkg/web");
const nodeWasmDirectory = resolve(packageDirectory, "../wasm/pkg/node");
const sourceDirectory = resolve(packageDirectory, "src");
const distributionDirectory = resolve(packageDirectory, "dist");

const wasmFiles = ["mp4_wasm.js", "mp4_wasm_bg.wasm", "mp4_wasm.d.ts", "mp4_wasm_bg.wasm.d.ts"];

function main() {
  for (const fileName of wasmFiles) {
    const sourcePath = join(webWasmDirectory, fileName);
    if (!existsSync(sourcePath)) {
      throw new Error(
        `Missing ${sourcePath}; run "wasm/scripts/build-wasm.sh all" from the repository root`,
      );
    }
  }

  // Node.js 向けの型定義は nodejs ターゲットの生成物をそのまま使う。
  // web ターゲットの宣言に含まれる init() / initSync() は DOM の型を参照するため、
  // Node.js 向けの公開型には使わない。
  const nodeTypeDeclarationPath = join(nodeWasmDirectory, "mp4_wasm.d.ts");
  if (!existsSync(nodeTypeDeclarationPath)) {
    throw new Error(
      `Missing ${nodeTypeDeclarationPath}; run "wasm/scripts/build-wasm.sh all" from the repository root`,
    );
  }

  const cargoVersion = readCargoVersion();
  const packageJson = JSON.parse(readFileSync(packageJsonPath, "utf8"));
  if (packageJson.version !== cargoVersion) {
    throw new Error(
      `Expected package.json version ${cargoVersion} from Cargo.toml, got ${packageJson.version}; run "vp run sync-version"`,
    );
  }

  rmSync(distributionDirectory, { recursive: true, force: true });
  mkdirSync(distributionDirectory, { recursive: true });

  for (const fileName of wasmFiles) {
    cpSync(join(webWasmDirectory, fileName), join(distributionDirectory, fileName));
  }
  cpSync(nodeTypeDeclarationPath, join(distributionDirectory, "node.d.ts"));
  for (const fileName of [
    "node.js",
    "webcodecs.js",
    "webcodecs.d.ts",
    "webcodecs-pending.js",
    "webcodecs-pending-utils.js",
  ]) {
    cpSync(join(sourceDirectory, fileName), join(distributionDirectory, fileName));
  }

  // prepack からも呼ばれるため、npm pack --json の標準出力にログを混ぜない。
  process.stderr.write(`copied wasm artifacts from ${webWasmDirectory}\n`);
  process.stderr.write(`copied Node.js type declarations from ${nodeWasmDirectory}\n`);
  process.stderr.write(`built npm package artifacts in ${distributionDirectory}\n`);
}

try {
  main();
} catch (error) {
  process.stderr.write(`${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
}
