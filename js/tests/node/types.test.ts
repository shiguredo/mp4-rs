import { assert, test } from "vitest";
import type {
  EncryptionInfo,
  Fmp4SegmentMuxerOptions,
  Mp4FileMuxerOptions,
  MuxSample,
  PsshBox,
  Sample,
  StypBox,
  TrackInfo,
} from "../../dist/mp4_wasm.js";

test("JSON API の型が .d.ts から公開されている", () => {
  // 各型が実際に export されていることだけを型チェックで確認する。
  // 実行時は値を持たないため、assert でテストとして成立させる。
  const track: TrackInfo = {
    track_id: 1,
    kind: "video",
    duration: 3_000,
    timescale: 90_000,
    movie_timescale: 1000,
  };
  const pssh: PsshBox = {
    version: 0,
    systemId: Array.from({ length: 16 }, () => 0),
    kids: [],
    data: [],
  };
  const styp: StypBox = {
    majorBrand: "cmfs",
    minorVersion: 0,
    compatibleBrands: ["cmfs"],
  };
  const encryptionInfo: EncryptionInfo = {
    iv: [1, 2, 3, 4, 5, 6, 7, 8],
    subsamples: [],
    kid: null,
    constantIv: null,
  };
  const sample: Sample = {
    track_id: 1,
    keyframe: true,
    timestamp: 0,
    duration: 3_000,
    composition_time_offset: null,
    data_offset: 0,
    data_size: 4,
    encryption_info: encryptionInfo,
  };
  const muxSample: MuxSample = {
    track_kind: "video",
    timescale: 90_000,
    duration: 3_000,
    keyframe: true,
    data_size: 4,
  };
  const mp4Options: Mp4FileMuxerOptions = { reservedMoovBoxSize: 0 };
  const segmentOptions: Fmp4SegmentMuxerOptions = {
    psshBoxes: [pssh],
    styp,
  };

  assert.equal(track.track_id, 1);
  assert.equal(sample.data_size, 4);
  assert.equal(muxSample.track_kind, "video");
  assert.equal(pssh.systemId.length, 16);
  assert.equal(styp.majorBrand, "cmfs");
  assert.equal(mp4Options.reservedMoovBoxSize, 0);
  assert.equal(segmentOptions.psshBoxes?.length, 1);
});
