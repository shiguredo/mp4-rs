// 梱包、バージョン同期、インストール検証で共有するパッケージ情報。

import { readFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const packageDirectory = resolve(dirname(fileURLToPath(import.meta.url)), "..");
export const packageJsonPath = resolve(packageDirectory, "package.json");

// npm パッケージのバージョンは Rust 本体の [package] セクションを正本とする。
export function readCargoVersion() {
  const manifestPath = resolve(packageDirectory, "../Cargo.toml");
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
  throw new Error(`Version not found in [package] section of ${manifestPath}`);
}
