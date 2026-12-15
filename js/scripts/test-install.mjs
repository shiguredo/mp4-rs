// npm pack で tarball を作り、独立した利用プロジェクトにインストールして、
// Node.js (CommonJS の require() / ESM の import)、TypeScript の型検査、
// Vite でビルドしたページの Chromium での実行を検証する。
//
// 使い方:
//   node scripts/test-install.mjs
//   node scripts/test-install.mjs --pack-destination ../npm-package --expected-version 2026.6.0-canary.4
//   node scripts/test-install.mjs --tarball /path/to/shiguredo-mp4-2026.6.0-canary.4.tgz
//
// --pack-destination を指定した場合は、npm pack で作った tarball を削除せずに残す。
// リリースワークフローは残した tarball を artifact にして、検証したものだけを公開する。

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  cpSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from "node:fs";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { dirname, extname, join, resolve, sep } from "node:path";

import { chromium } from "playwright";

import { packageDirectory, readCargoVersion } from "./package-info.mjs";

const fixturePath = resolve(packageDirectory, "tests/fixtures/black-h264-video.mp4");
const typescriptCliPath = resolve(packageDirectory, "node_modules/typescript/bin/tsc");
const viteCliPath = resolve(packageDirectory, "node_modules/.bin/vite");
// 利用側の型検査で "types": ["node"] を解決できるように、開発時と同じ型定義をコピーする。
// @types/node は undici-types の型を参照する。
const nodeTypesSourcePath = resolve(packageDirectory, "node_modules/@types/node");
// pnpm は undici-types を仮想ストア直下の node_modules に配置する
const undiciTypesSourcePath = resolve(
  packageDirectory,
  "node_modules/.pnpm/node_modules/undici-types",
);

/**
 * コマンドを実行し、標準出力を返す。失敗した場合は標準出力と標準エラーを含めて例外にする。
 */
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

/**
 * コマンドライン引数を解析する。
 */
function parseArguments(argv) {
  const options = {
    packDestination: undefined,
    tarball: undefined,
    expectedVersion: readCargoVersion(),
  };
  for (let index = 0; index < argv.length; index += 1) {
    const argument = argv[index];
    if (argument === "--pack-destination") {
      index += 1;
      const value = argv[index];
      if (value === undefined) {
        throw new Error("--pack-destination にはディレクトリを指定する");
      }
      options.packDestination = resolve(process.cwd(), value);
    } else if (argument === "--tarball") {
      index += 1;
      const value = argv[index];
      if (value === undefined) {
        throw new Error("--tarball には tarball のパスを指定する");
      }
      options.tarball = resolve(process.cwd(), value);
    } else if (argument === "--expected-version") {
      index += 1;
      const value = argv[index];
      if (value === undefined) {
        throw new Error("--expected-version にはバージョンを指定する");
      }
      options.expectedVersion = value;
    } else {
      throw new Error(`不明な引数: ${argument}`);
    }
  }
  if (options.packDestination !== undefined && options.tarball !== undefined) {
    throw new Error("--pack-destination と --tarball は同時に指定できない");
  }
  return options;
}

/**
 * npm pack で tarball を 1 回だけ作り、そのパスを返す。
 * prepack が dist を組み立てるため、呼び出し前にビルドしておく必要はない。
 */
function packTarball(packDirectory) {
  mkdirSync(packDirectory, { recursive: true });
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
  process.stdout.write(`tarball を作成した: ${tarballPath}\n`);
  return tarballPath;
}

/**
 * 独立した利用プロジェクトの package.json を作る。
 */
function createConsumerDirectory(directory, name) {
  mkdirSync(directory, { recursive: true });
  writeFileSync(
    join(directory, "package.json"),
    `${JSON.stringify(
      {
        name,
        version: "0.0.0",
        private: true,
        type: "module",
      },
      null,
      2,
    )}\n`,
    "utf8",
  );
}

/**
 * 利用プロジェクトに tarball をインストールする。
 */
function installTarball(directory, tarballPath) {
  process.stdout.write(`${directory} に tarball をインストールする\n`);
  run("npm", ["install", tarballPath, "--no-audit", "--no-fund"], { cwd: directory });
}

/**
 * インストールされたパッケージの package.json の version を返す。
 */
function readInstalledVersion(directory) {
  const manifestPath = join(directory, "node_modules/@shiguredo/mp4/package.json");
  const manifest = JSON.parse(readFileSync(manifestPath, "utf8"));
  return manifest.version;
}

/**
 * インストールされたパッケージの version が期待する値と一致することを確かめる。
 */
function assertInstalledVersion(directory, expectedVersion) {
  const installedVersion = readInstalledVersion(directory);
  if (installedVersion !== expectedVersion) {
    throw new Error(
      `インストールされたパッケージの version が期待する値と一致しない: ${installedVersion} !== ${expectedVersion}`,
    );
  }
  process.stdout.write(`インストールされたパッケージの version を確認した: ${installedVersion}\n`);
}

/**
 * 実ファイルを demultiplex し、トラックとサンプルが取得できることを確かめるコード片を返す。
 * 読み込み方だけを変えたテストスクリプトから共有する。
 */
function demuxCheckScript(loadingMode) {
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
  assert.equal(version(), process.env.EXPECTED_VERSION);
  console.log(\`${loadingMode} で MP4 の読み込みに成功した (バージョン: \${version()})\`);
} finally {
  demuxer.free();
}
`;
}

// Node.js 向けのエントリーは初期化関数を公開しない。
// 公開する名前は package.json の types が指す dist/node.d.ts と一致する。
const requireTestScript = `const assert = require("node:assert/strict");
const fs = require("node:fs");
const api = require("@shiguredo/mp4");
const { Mp4FileDemuxer, version } = api;
assert.equal(Object.hasOwn(api, "init"), false);
assert.equal(Object.hasOwn(api, "initSync"), false);
assert.equal(Object.hasOwn(api, "default"), false);
${demuxCheckScript("CommonJS require")}`;

const importTestScript = `import assert from "node:assert/strict";
import fs from "node:fs";
import * as api from "@shiguredo/mp4";
import { Mp4FileDemuxer, version } from "@shiguredo/mp4";
assert.equal(Object.hasOwn(api, "init"), false);
assert.equal(Object.hasOwn(api, "initSync"), false);
assert.equal(Object.hasOwn(api, "default"), false);
${demuxCheckScript("ESM import")}
const { WebCodecsFmp4Muxer } = await import("@shiguredo/mp4/webcodecs");
assert.equal(typeof WebCodecsFmp4Muxer, "function");
console.log("WebCodecs のサブパスの読み込みに成功した");
`;

/**
 * Node.js 向けの型定義をコピーし、DOM を追加しない TypeScript の設定で型検査する。
 * 設定は Node.js の利用者が使う NodeNext / lib ES2022 / types node / skipLibCheck false に揃える。
 */
function runTypeScriptTest(consumerDirectory) {
  const typesDirectory = join(consumerDirectory, "node_modules/@types/node");
  mkdirSync(dirname(typesDirectory), { recursive: true });
  cpSync(nodeTypesSourcePath, typesDirectory, { recursive: true, dereference: true });
  if (existsSync(undiciTypesSourcePath)) {
    cpSync(undiciTypesSourcePath, join(consumerDirectory, "node_modules/undici-types"), {
      recursive: true,
      dereference: true,
    });
  }

  writeFileSync(
    join(consumerDirectory, "tsconfig.json"),
    `${JSON.stringify(
      {
        compilerOptions: {
          target: "ES2022",
          module: "NodeNext",
          moduleResolution: "NodeNext",
          lib: ["ES2022", "ESNext.Disposable"],
          types: ["node"],
          strict: true,
          skipLibCheck: false,
          noEmit: true,
        },
        include: ["main.ts"],
      },
      null,
      2,
    )}\n`,
    "utf8",
  );
  writeFileSync(
    join(consumerDirectory, "main.ts"),
    `import { Mp4FileDemuxer, version, type TrackInfo } from "@shiguredo/mp4";

const demuxer = new Mp4FileDemuxer();
demuxer.free();
const libraryVersion: string = version();
const tracks: TrackInfo[] = [];
void libraryVersion;
void tracks;
`,
    "utf8",
  );

  process.stdout.write("Node.js 向けの設定で TypeScript の型検査を行う\n");
  run(process.execPath, [typescriptCliPath, "-p", "tsconfig.json"], { cwd: consumerDirectory });
  process.stdout.write("TypeScript の型検査に成功した\n");
}

/**
 * Vite でビルドした利用側のページを Chromium で開き、wasm の初期化と MP4 の読み取りを確かめる。
 */
function createBrowserMainScript(expectedVersion) {
  return `import init, { Mp4FileDemuxer, version } from "@shiguredo/mp4";
import { WebCodecsFmp4Muxer } from "@shiguredo/mp4/webcodecs";

const expectedVersion = ${JSON.stringify(expectedVersion)};

async function run() {
  await init();
  if (version() !== expectedVersion) {
    throw new Error("version() が package.json の version と一致しない: " + version() + " !== " + expectedVersion);
  }
  const response = await fetch("/input.mp4");
  if (!response.ok) {
    throw new Error("input.mp4 の取得に失敗した: HTTP " + response.status);
  }
  const bytes = new Uint8Array(await response.arrayBuffer());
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
    const sampleJson = demuxer.nextSample();
    if (sampleJson === undefined) {
      throw new Error("nextSample() が undefined を返した");
    }
    const sample = JSON.parse(sampleJson);
    window.__MP4_WASM_TEST_RESULT__ = {
      version: version(),
      trackCount: tracks.length,
      firstTrackId: tracks[0].track_id,
      sampleTrackId: sample.track_id,
      webCodecsMuxerType: typeof WebCodecsFmp4Muxer,
    };
  } finally {
    demuxer.free();
  }
}

run().catch((error) => {
  window.__MP4_WASM_TEST_ERROR__ = error instanceof Error ? (error.stack ?? error.message) : String(error);
});
`;
}

const contentTypes = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".wasm": "application/wasm",
  ".mp4": "video/mp4",
};

/**
 * ビルド済みのディレクトリを配信する最小の HTTP サーバーを起動する。
 * Chromium から wasm と MP4 を fetch できるようにするため、file URL ではなく HTTP で配信する。
 */
function startStaticServer(rootDirectory) {
  return new Promise((resolveServer, reject) => {
    const server = createServer(async (request, response) => {
      try {
        const requestUrl = new URL(request.url ?? "/", "http://127.0.0.1");
        const decodedPath = decodeURIComponent(requestUrl.pathname);
        const relativePath = decodedPath === "/" ? "index.html" : decodedPath.slice(1);
        const filePath = resolve(rootDirectory, relativePath);
        // rootDirectory の外にあるファイルを配信しない
        if (filePath !== rootDirectory && !filePath.startsWith(`${rootDirectory}${sep}`)) {
          response.writeHead(403);
          response.end();
          return;
        }
        const data = await readFile(filePath);
        response.writeHead(200, {
          "content-type": contentTypes[extname(filePath)] ?? "application/octet-stream",
        });
        response.end(data);
      } catch {
        response.writeHead(404);
        response.end();
      }
    });
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      if (address === null || typeof address === "string") {
        reject(new Error("静的ファイルサーバーのアドレスを取得できなかった"));
        return;
      }
      resolveServer({ server, url: `http://127.0.0.1:${address.port}/` });
    });
  });
}

/**
 * ブラウザー向けの利用側プロジェクトを作り、Vite でビルドして Chromium で実行する。
 */
async function runBrowserTest(temporaryRoot, tarballPath, expectedVersion) {
  const browserDirectory = join(temporaryRoot, "browser-consumer");
  createConsumerDirectory(browserDirectory, "shiguredo-mp4-browser-consumer");
  installTarball(browserDirectory, tarballPath);
  assertInstalledVersion(browserDirectory, expectedVersion);

  mkdirSync(join(browserDirectory, "public"), { recursive: true });
  cpSync(fixturePath, join(browserDirectory, "public/input.mp4"));
  writeFileSync(
    join(browserDirectory, "index.html"),
    `<!doctype html>
<html lang="ja">
  <head>
    <meta charset="utf-8" />
    <title>@shiguredo/mp4 の利用側テスト</title>
  </head>
  <body>
    <script type="module" src="/main.js"></script>
  </body>
</html>
`,
    "utf8",
  );
  writeFileSync(
    join(browserDirectory, "main.js"),
    createBrowserMainScript(expectedVersion),
    "utf8",
  );

  process.stdout.write("Vite でブラウザー向けの利用側アプリをビルドする\n");
  run(viteCliPath, ["build", "--logLevel", "error"], { cwd: browserDirectory });

  const { server, url } = await startStaticServer(join(browserDirectory, "dist"));
  try {
    const browser = await chromium.launch({ headless: true });
    try {
      const page = await browser.newPage();
      await page.goto(url, { waitUntil: "load" });
      await page.waitForFunction(
        () =>
          Object.hasOwn(window, "__MP4_WASM_TEST_RESULT__") ||
          Object.hasOwn(window, "__MP4_WASM_TEST_ERROR__"),
        undefined,
        { timeout: 30_000 },
      );
      const outcome = await page.evaluate(() => ({
        result: window.__MP4_WASM_TEST_RESULT__,
        error: window.__MP4_WASM_TEST_ERROR__,
      }));
      if (typeof outcome.error === "string") {
        throw new Error(`ブラウザーでの実行に失敗した: ${outcome.error}`);
      }
      if (outcome.result === undefined) {
        throw new Error("ブラウザーからテスト結果が返らなかった");
      }
      assert.equal(outcome.result.version, expectedVersion);
      assert.equal(outcome.result.trackCount, 1);
      assert.equal(outcome.result.sampleTrackId, outcome.result.firstTrackId);
      assert.equal(outcome.result.webCodecsMuxerType, "function");
      process.stdout.write(
        `Chromium で wasm を初期化し MP4 を読み取れた (バージョン: ${outcome.result.version})\n`,
      );
    } finally {
      await browser.close();
    }
  } finally {
    await new Promise((resolveClose) => server.close(resolveClose));
  }
}

async function main() {
  if (!existsSync(fixturePath)) {
    throw new Error(`fixture not found: ${fixturePath}`);
  }
  if (!existsSync(typescriptCliPath)) {
    throw new Error(`TypeScript が見つからない: ${typescriptCliPath}`);
  }
  if (!existsSync(viteCliPath)) {
    throw new Error(`Vite が見つからない: ${viteCliPath}`);
  }
  if (!existsSync(nodeTypesSourcePath)) {
    throw new Error(`@types/node が見つからない: ${nodeTypesSourcePath}`);
  }

  const options = parseArguments(process.argv.slice(2));
  const temporaryRoot = mkdtempSync(join(tmpdir(), "shiguredo-mp4-npm-"));
  let succeeded = false;
  try {
    let tarballPath = options.tarball;
    if (tarballPath === undefined) {
      const packDirectory = options.packDestination ?? join(temporaryRoot, "pack");
      tarballPath = packTarball(packDirectory);
    } else if (!existsSync(tarballPath)) {
      throw new Error(`tarball が見つからない: ${tarballPath}`);
    }

    const nodeDirectory = join(temporaryRoot, "node-consumer");
    createConsumerDirectory(nodeDirectory, "shiguredo-mp4-node-consumer");
    installTarball(nodeDirectory, tarballPath);
    assertInstalledVersion(nodeDirectory, options.expectedVersion);

    writeFileSync(join(nodeDirectory, "require-test.cjs"), requireTestScript, "utf8");
    writeFileSync(join(nodeDirectory, "import-test.mjs"), importTestScript, "utf8");

    process.stdout.write("CommonJS の require をテストする\n");
    const requireOutput = run(process.execPath, ["require-test.cjs"], {
      cwd: nodeDirectory,
      env: {
        ...process.env,
        MP4_PATH: fixturePath,
        EXPECTED_VERSION: options.expectedVersion,
      },
    });
    process.stdout.write(requireOutput);

    process.stdout.write("ESM の import をテストする\n");
    const importOutput = run(process.execPath, ["import-test.mjs"], {
      cwd: nodeDirectory,
      env: {
        ...process.env,
        MP4_PATH: fixturePath,
        EXPECTED_VERSION: options.expectedVersion,
      },
    });
    process.stdout.write(importOutput);

    runTypeScriptTest(nodeDirectory);

    await runBrowserTest(temporaryRoot, tarballPath, options.expectedVersion);

    succeeded = true;
    process.stdout.write("パッケージのインストールテストに成功した\n");
  } catch (error) {
    process.stderr.write(`調査のため一時ディレクトリを残した: ${temporaryRoot}\n`);
    throw error;
  } finally {
    if (succeeded) {
      rmSync(temporaryRoot, { recursive: true, force: true });
    }
  }
}

try {
  await main();
} catch (error) {
  process.stderr.write(`${error instanceof Error ? error.message : String(error)}\n`);
  process.exitCode = 1;
}
