// npm pack で tarball を作り、一時ディレクトリにインストールして
// CommonJS の require() と ESM の import の両方から利用できることを確認する。

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

import { packageDirectory } from "./package-info.mjs";

const fixturePath = resolve(packageDirectory, "tests/fixtures/black-h264-video.mp4");

// 読み込み方だけを変え、どちらの経路でも同じ MP4 を読み取れることを検証する。
function demuxTestScript(loadingMode) {
  return `
const mp4Path = process.env.MP4_PATH;
assert.ok(mp4Path, "MP4_PATH が指定されていない");
const bytes = new Uint8Array(fs.readFileSync(mp4Path));
const demuxer = new Mp4FileDemuxer();
try {
  for (;;) {
    const requiredJson = demuxer.requiredInput();
    if (requiredJson === undefined) break;
    const required = JSON.parse(requiredJson);
    const end = required.size === null ? bytes.length : required.position + required.size;
    demuxer.handleInput(required.position, bytes.subarray(required.position, end));
  }
  const tracks = JSON.parse(demuxer.tracks());
  const sample = JSON.parse(demuxer.nextSample());
  assert.equal(tracks.length, 1);
  assert.equal(sample.track_id, tracks[0].track_id);
  console.log(\`${loadingMode} で MP4 の読み込みに成功した (バージョン: \${version()})\`);
} finally {
  demuxer.free();
}
`;
}

const requireTestScript = `const assert = require("node:assert/strict");
const fs = require("node:fs");
const { Mp4FileDemuxer, version } = require("@shiguredo/mp4");
${demuxTestScript("CommonJS require")}`;

const importTestScript = `import assert from "node:assert/strict";
import fs from "node:fs";
import { Mp4FileDemuxer, version } from "@shiguredo/mp4";
${demuxTestScript("ESM import")}
const { WebCodecsFmp4Muxer } = await import("@shiguredo/mp4/webcodecs");
assert.equal(typeof WebCodecsFmp4Muxer, "function");
console.log("WebCodecs のサブパスの読み込みに成功した");
`;

function run(command, args, options) {
  const result = spawnSync(command, args, {
    encoding: "utf8",
    stdio: "pipe",
    ...options,
  });
  if (result.error) {
    throw result.error;
  }
  if (result.status !== 0) {
    const stdout = result.stdout ?? "";
    const stderr = result.stderr ?? "";
    throw new Error(
      `command failed: ${command} ${args.join(" ")}\nstdout:\n${stdout}\nstderr:\n${stderr}`,
    );
  }
  return result.stdout;
}

function main() {
  if (!existsSync(fixturePath)) {
    throw new Error(`fixture not found: ${fixturePath}`);
  }

  let temporaryRoot = "";
  let succeeded = false;
  try {
    temporaryRoot = mkdtempSync(join(tmpdir(), "shiguredo-mp4-npm-"));
    const packDirectory = join(temporaryRoot, "pack");
    mkdirSync(packDirectory);

    process.stdout.write("@shiguredo/mp4 を梱包する\n");
    const packOutput = run("npm", ["pack", "--json", "--pack-destination", packDirectory], {
      cwd: packageDirectory,
    });
    const packEntries = JSON.parse(packOutput);
    const packEntry = Array.isArray(packEntries) ? packEntries[0] : undefined;
    if (!packEntry || typeof packEntry.filename !== "string") {
      throw new Error(`unexpected npm pack output: ${packOutput}`);
    }
    const tarballPath = join(packDirectory, packEntry.filename);

    const consumerDirectory = join(temporaryRoot, "consumer");
    mkdirSync(consumerDirectory);
    writeFileSync(
      join(consumerDirectory, "package.json"),
      `${JSON.stringify(
        {
          name: "shiguredo-mp4-consumer",
          version: "0.0.0",
          private: true,
        },
        null,
        2,
      )}\n`,
      "utf8",
    );

    process.stdout.write("一時ディレクトリにパッケージをインストールする\n");
    run("npm", ["install", tarballPath, "--no-audit", "--no-fund"], {
      cwd: consumerDirectory,
    });

    writeFileSync(join(consumerDirectory, "require-test.cjs"), requireTestScript, "utf8");
    writeFileSync(join(consumerDirectory, "import-test.mjs"), importTestScript, "utf8");

    process.stdout.write("CommonJS の require をテストする\n");
    const requireOutput = run(process.execPath, ["require-test.cjs"], {
      cwd: consumerDirectory,
      env: { ...process.env, MP4_PATH: fixturePath },
    });
    process.stdout.write(requireOutput);

    process.stdout.write("ESM の import をテストする\n");
    const importOutput = run(process.execPath, ["import-test.mjs"], {
      cwd: consumerDirectory,
      env: { ...process.env, MP4_PATH: fixturePath },
    });
    process.stdout.write(importOutput);

    succeeded = true;
    process.stdout.write("パッケージのインストールテストに成功した\n");
  } catch (error) {
    if (temporaryRoot !== "") {
      process.stderr.write(`調査のため一時ディレクトリを残した: ${temporaryRoot}\n`);
    }
    throw error;
  } finally {
    if (succeeded && temporaryRoot !== "") {
      rmSync(temporaryRoot, { recursive: true, force: true });
    }
  }
}

try {
  main();
} catch (error) {
  process.stderr.write(`${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
}
