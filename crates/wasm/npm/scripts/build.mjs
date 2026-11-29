// wasm-bindgen の生成物と Node 用 ESM ラッパーを npm パッケージの dist に配置する。

import { cpSync, existsSync, mkdirSync, readFileSync, rmSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const packageDirectory = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repositoryRoot = resolve(packageDirectory, "../../..");
const wasmDirectory = resolve(repositoryRoot, "crates/wasm/pkg/web");
const distributionDirectory = resolve(packageDirectory, "dist");

const wasmFiles = ["mp4_wasm.js", "mp4_wasm_bg.wasm", "mp4_wasm.d.ts", "mp4_wasm_bg.wasm.d.ts"];

function fail(message) {
  // `npm pack --json` の標準出力を汚さないよう、ログは標準エラー出力に書く。
  process.stderr.write(`${message}\n`);
  process.exitCode = 1;
}

function readCargoVersion(manifestPath) {
  const text = readFileSync(manifestPath, "utf8");
  let inPackageSection = false;
  for (const line of text.split("\n")) {
    const trimmedLine = line.trim();
    if (trimmedLine === "[package]") {
      inPackageSection = true;
      continue;
    }
    if (!inPackageSection) {
      continue;
    }
    if (trimmedLine.startsWith("[")) {
      break;
    }
    const match = /^version\s*=\s*"([^"]+)"$/.exec(trimmedLine);
    if (match) {
      return match[1];
    }
  }
  throw new Error(`version not found in [package] section of ${manifestPath}`);
}

function main() {
  for (const fileName of wasmFiles) {
    const sourcePath = join(wasmDirectory, fileName);
    if (!existsSync(sourcePath)) {
      throw new Error(
        `missing ${sourcePath}. Build the wasm package first: cargo build -p wasm --target wasm32-unknown-unknown --profile release-wasm, wasm-bindgen --target web, and wasm-opt.`,
      );
    }
  }

  const cargoVersion = readCargoVersion(resolve(repositoryRoot, "Cargo.toml"));
  const packageJsonPath = resolve(packageDirectory, "package.json");
  const packageJson = JSON.parse(readFileSync(packageJsonPath, "utf8"));
  if (packageJson.version !== cargoVersion) {
    throw new Error(
      `package.json version ${packageJson.version} does not match Cargo.toml version ${cargoVersion}. Run "vp run sync-version" and retry.`,
    );
  }

  rmSync(distributionDirectory, { recursive: true, force: true });
  mkdirSync(distributionDirectory, { recursive: true });

  for (const fileName of wasmFiles) {
    cpSync(join(wasmDirectory, fileName), join(distributionDirectory, fileName));
  }
  cpSync(resolve(packageDirectory, "templates/node.js"), resolve(distributionDirectory, "node.js"));
  cpSync(
    resolve(packageDirectory, "templates/node.d.ts"),
    resolve(distributionDirectory, "node.d.ts"),
  );

  process.stderr.write(`copied wasm artifacts from ${wasmDirectory}\n`);
  process.stderr.write(`built npm package artifacts in ${distributionDirectory}\n`);
}

try {
  main();
} catch (error) {
  fail(error instanceof Error ? error.message : String(error));
}
