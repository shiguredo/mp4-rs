import { assert, test } from "vitest";
import init, { Mp4FileDemuxer, version } from "../../dist/mp4_wasm.js";
import fixtureUrl from "../fixtures/black-h264-video.mp4?url";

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

test("ブラウザー用エントリーで MP4 を demux できる", async () => {
  // ブラウザーでは wasm の初期化を明示的に行う必要がある
  await init();
  assert.match(version(), /^\d+\.\d+\.\d+/);

  // Vite が解決した実ファイルの URL から MP4 を読み込む
  const response = await fetch(fixtureUrl);
  assert.equal(response.ok, true, `fixture の取得に失敗した: ${response.status}`);
  const bytes = new Uint8Array(await response.arrayBuffer());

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
    assert.equal(tracks.length, 1);
    const firstTrack = tracks[0];
    if (firstTrack === undefined) {
      throw new Error("tracks() returned no tracks");
    }

    const sampleJson = demuxer.nextSample();
    if (sampleJson === undefined) {
      throw new Error("nextSample() returned undefined");
    }
    const sample = JSON.parse(sampleJson) as SampleInfo;
    assert.equal(sample.track_id, firstTrack.track_id);
  } finally {
    // wasm 側のメモリを確実に解放する
    demuxer.free();
  }
});
