// wasm-bindgen の生成物と手書きの JavaScript / TypeScript 宣言を dist に配置する。

import { cpSync, existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";

import { packageDirectory, packageJsonPath, readCargoVersion } from "./package-info.mjs";

const wasmDirectory = resolve(packageDirectory, "../wasm/pkg/web");
const sourceDirectory = resolve(packageDirectory, "src");
const distributionDirectory = resolve(packageDirectory, "dist");

const wasmFiles = ["mp4_wasm.js", "mp4_wasm_bg.wasm", "mp4_wasm.d.ts", "mp4_wasm_bg.wasm.d.ts"];

function main() {
  for (const fileName of wasmFiles) {
    const sourcePath = join(wasmDirectory, fileName);
    if (!existsSync(sourcePath)) {
      throw new Error(
        `Missing ${sourcePath}; run "wasm/scripts/build-wasm.sh web" from the repository root`,
      );
    }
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
    cpSync(join(wasmDirectory, fileName), join(distributionDirectory, fileName));
  }
  for (const fileName of ["node.js", "node.d.ts", "webcodecs.js", "webcodecs.d.ts"]) {
    cpSync(join(sourceDirectory, fileName), join(distributionDirectory, fileName));
  }

  // prepack からも呼ばれるため、npm pack --json の標準出力にログを混ぜない。
  process.stderr.write(`copied wasm artifacts from ${wasmDirectory}\n`);
  process.stderr.write(`built npm package artifacts in ${distributionDirectory}\n`);
}

try {
  main();
} catch (error) {
  process.stderr.write(`${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
}
