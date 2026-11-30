// ルートの Cargo.toml の [package] version を package.json に反映する。

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const packageDirectory = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repositoryRoot = resolve(packageDirectory, "../../..");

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
  const cargoVersion = readCargoVersion(resolve(repositoryRoot, "Cargo.toml"));
  const packageJsonPath = resolve(packageDirectory, "package.json");
  const packageJson = JSON.parse(readFileSync(packageJsonPath, "utf8"));
  packageJson.version = cargoVersion;
  writeFileSync(packageJsonPath, `${JSON.stringify(packageJson, null, 2)}\n`, "utf8");
  process.stdout.write(`updated package.json version to ${cargoVersion}\n`);
}

try {
  main();
} catch (error) {
  process.stderr.write(`${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
}
