import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { assert, test } from "vitest";
import { Mp4FileDemuxer, version } from "../../dist/node.js";

interface RequiredInput {
  position: number;
  size: number | null;
}

interface TrackInfo {
  track_id: number;
}

interface SampleInfo {
  track_id: number;
}

const packageJson = JSON.parse(
  readFileSync(new URL("../../package.json", import.meta.url), "utf8"),
) as { version: string };

const fixturePath = fileURLToPath(new URL("../fixtures/black-h264-video.mp4", import.meta.url));

/**
 * requiredInput() が要求する範囲を順に渡して、すべてのサンプルを読み終える。
 *
 * 実ファイルを入力に使い、Node 用エントリーが wasm を初期化したうえで
 * demux できることを確認する。
 */
function demux(bytes: Uint8Array): { tracks: TrackInfo[]; sample: SampleInfo } {
  const demuxer = new Mp4FileDemuxer();
  try {
    for (;;) {
      const requiredJson = demuxer.requiredInput();
      if (requiredJson === undefined) {
        break;
      }
      const required = JSON.parse(requiredJson) as RequiredInput;
      const end = required.size === null ? bytes.length : required.position + required.size;
      demuxer.handleInput(required.position, bytes.subarray(required.position, end));
    }

    const tracks = JSON.parse(demuxer.tracks()) as TrackInfo[];
    const sampleJson = demuxer.nextSample();
    if (sampleJson === undefined) {
      throw new Error("nextSample() returned undefined");
    }
    const sample = JSON.parse(sampleJson) as SampleInfo;
    return { tracks, sample };
  } finally {
    // wasm 側のメモリを確実に解放する
    demuxer.free();
  }
}

test("version() は package.json の version と一致する", () => {
  assert.equal(version(), packageJson.version);
});

test("Node 用エントリーで MP4 を demux できる", () => {
  // 実際の H.264 MP4 を使い、ラッパー経由で wasm が初期化されることを確認する
  const bytes = new Uint8Array(readFileSync(fixturePath));
  const { tracks, sample } = demux(bytes);

  assert.equal(tracks.length, 1);
  const firstTrack = tracks[0];
  if (firstTrack === undefined) {
    throw new Error("tracks() returned no tracks");
  }
  assert.equal(sample.track_id, firstTrack.track_id);
});
