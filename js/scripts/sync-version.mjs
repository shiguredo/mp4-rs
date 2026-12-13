// ルートの Cargo.toml の [package] version を package.json に反映する。

import { readFileSync, writeFileSync } from "node:fs";

import { packageJsonPath, readCargoVersion } from "./package-info.mjs";

function main() {
  const cargoVersion = readCargoVersion();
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
