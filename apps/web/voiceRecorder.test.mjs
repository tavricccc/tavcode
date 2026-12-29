import assert from "node:assert/strict";
import test from "node:test";
import { VoiceRecorderController, VoiceTranscriptionQueue } from "./src/lib/voiceRecorder.ts";

function record(t, mode) {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const segments = [];
  let released = false;
  let finished;
  let count = 0;
  const controller = new VoiceRecorderController({
    mode, segmentSeconds: 60,
    stream: { getTracks: () => [{ stop: () => { released = true; } }] },
    createRecorder() {
      const id = count++;
      return {
        mimeType: "audio/webm",
        start() { this.state = "recording"; },
        stop() {
          this.state = "inactive";
          this.ondataavailable({ data: new Blob([String(id)]) });
          this.onstop(new Event("stop"));
        },
      };
    },
    onSegment: s => segments.push(s),
    onStopped: state => { finished = state; },
    onError: error => assert.fail(error),
  });
  controller.start();
  return { controller, segments, released: () => released, finished: () => finished };
}

test("60-second cap stops and releases the microphone once", t => {
  const r = record(t, "limit");
  t.mock.timers.tick(59999);
  assert.equal(r.segments.length, 0);
  t.mock.timers.tick(1);
  assert.equal(r.finished().emittedSegments, 1);
  assert.equal(r.released(), true);
  r.controller.stop();
  assert.equal(r.segments.length, 1);
});

test("continuous mode keeps two full recordings and the short tail in order", async t => {
  const r = record(t, "chunked");
  t.mock.timers.tick(60000);
  t.mock.timers.tick(60000);
  assert.equal(r.released(), false);
  t.mock.timers.tick(1200);
  r.controller.stop();
  assert.deepEqual(await Promise.all(r.segments.map(s => s.audio.text())), ["0", "1", "2"]);
  assert.equal(r.segments[2].isTail, true);
  assert.equal(r.released(), true);
});

test("retry preserves pending speech and skips a silent segment", async () => {
  const output = [];
  let first = true;
  const queue = new VoiceTranscriptionQueue({
    allowEmpty: true,
    transcribe: async s => {
      if (first) { first = false; throw new Error("offline"); }
      return s.audio;
    },
    onTranscript: text => output.push(text),
  });
  ["甲", "", "乙"].forEach((audio, index) => queue.enqueue({ audio, index }));
  queue.markRecordingFinished();
  await new Promise(resolve => setImmediate(resolve));
  assert.equal(queue.getSnapshot().failed, true);
  queue.retry();
  await new Promise(resolve => setImmediate(resolve));
  assert.deepEqual(output, ["甲", "乙"]);
});
