import type { VoiceRecordMode } from "@tavcode/shared";

export const VOICE_SEGMENT_MIN_SECONDS = 5;
export const VOICE_SEGMENT_MAX_SECONDS = 600;
export const VOICE_SEGMENT_DEFAULT_SECONDS = 60;

export function normalizeVoiceRecordMode(raw?: string | null): VoiceRecordMode {
  if (raw === "chunked" || raw === "limit") return raw;
  return "unlimited";
}

export function clampVoiceSegmentSeconds(raw?: number | string | null): number {
  const num = typeof raw === "string" ? Number(raw.trim()) : raw;
  if (typeof num !== "number" || !Number.isFinite(num)) return VOICE_SEGMENT_DEFAULT_SECONDS;
  return Math.min(VOICE_SEGMENT_MAX_SECONDS, Math.max(VOICE_SEGMENT_MIN_SECONDS, Math.round(num)));
}

export function appendTranscriptText(prev: string, next: string): string {
  const clean = next.trim();
  if (!clean) return prev;
  if (!prev.trimEnd()) return clean;
  return prev + (/\s$/.test(prev) ? "" : " ") + clean;
}

export function formatVoiceDuration(totalSeconds: number): string {
  const safe = Math.max(0, Math.floor(totalSeconds));
  const m = Math.floor(safe / 60);
  const s = safe % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

export interface VoiceSegment<TAudio = Blob> {
  index: number;
  audio: TAudio;
  mimeType: string;
  isTail: boolean;
}

export interface VoiceTranscriptionQueueOptions<TAudio = Blob> {
  allowEmpty: boolean;
  transcribe: (segment: VoiceSegment<TAudio>, signal: AbortSignal) => Promise<string>;
  onTranscript: (text: string, segment: VoiceSegment<TAudio>) => void;
  onStateChange?: (state: VoiceQueueSnapshot) => void;
  onError?: (error: Error, segment: VoiceSegment<TAudio>) => void;
  onComplete?: (summary: { transcribedCount: number; emptyCount: number }) => void;
}

export interface VoiceQueueSnapshot {
  processing: boolean;
  failed: boolean;
  pendingCount: number;
  recordingFinished: boolean;
  transcribedCount: number;
}

/**
 * Strict FIFO sequential voice transcription queue.
 * - Transcribes segments strictly one at a time in index order.
 * - Preserves failed segment and all subsequent queued segments so retry recovers in exact order.
 * - Supports silent/empty segments in chunked mode without aborting the session.
 * - Aborts in-flight requests and clears state immediately on cancel().
 */
export class VoiceTranscriptionQueue<TAudio = Blob> {
  private readonly options: VoiceTranscriptionQueueOptions<TAudio>;
  private queue: Array<VoiceSegment<TAudio>> = [];
  private processing = false;
  private failed = false;
  private recordingFinished = false;
  private transcribedCount = 0;
  private emptyCount = 0;
  private generation = 0;
  private activeAbort: AbortController | null = null;
  private completionEmitted = false;

  constructor(options: VoiceTranscriptionQueueOptions<TAudio>) {
    this.options = options;
  }

  getSnapshot(): VoiceQueueSnapshot {
    return {
      processing: this.processing,
      failed: this.failed,
      pendingCount: this.queue.length,
      recordingFinished: this.recordingFinished,
      transcribedCount: this.transcribedCount,
    };
  }

  enqueue(segment: VoiceSegment<TAudio>): void {
    // Keep strict segment index ordering even if callbacks arrive slightly out of order.
    const insertAt = this.queue.findIndex((item) => item.index > segment.index);
    if (insertAt === -1) this.queue.push(segment);
    else this.queue.splice(insertAt, 0, segment);
    this.emitState();
    if (!this.processing && !this.failed) {
      void this.drain();
    }
  }

  markRecordingFinished(): void {
    this.recordingFinished = true;
    this.emitState();
    this.maybeEmitComplete();
  }

  retry(): void {
    if (!this.failed || this.processing) return;
    this.failed = false;
    this.emitState();
    void this.drain();
  }

  cancel(): void {
    this.generation += 1;
    this.activeAbort?.abort();
    this.activeAbort = null;
    this.queue = [];
    this.processing = false;
    this.failed = false;
    this.recordingFinished = false;
    this.transcribedCount = 0;
    this.emptyCount = 0;
    this.completionEmitted = false;
    this.emitState();
  }

  private emitState(): void {
    this.options.onStateChange?.(this.getSnapshot());
  }

  private maybeEmitComplete(): void {
    if (
      this.completionEmitted ||
      !this.recordingFinished ||
      this.processing ||
      this.failed ||
      this.queue.length > 0
    ) {
      return;
    }
    this.completionEmitted = true;
    this.options.onComplete?.({
      transcribedCount: this.transcribedCount,
      emptyCount: this.emptyCount,
    });
  }

  private async drain(): Promise<void> {
    if (this.processing || this.failed) return;
    const gen = this.generation;
    this.processing = true;
    this.emitState();

    while (gen === this.generation && !this.failed && this.queue.length > 0) {
      const head = this.queue[0]!;
      const controller = new AbortController();
      this.activeAbort = controller;
      try {
        const transcript = await this.options.transcribe(head, controller.signal);
        if (gen !== this.generation || controller.signal.aborted) return;
        const clean = transcript.trim();
        if (!clean && !this.options.allowEmpty) {
          throw new Error("未辨識到語音內容");
        }
        this.queue.shift();
        if (clean) {
          this.transcribedCount += 1;
          this.options.onTranscript(clean, head);
        } else {
          this.emptyCount += 1;
        }
        this.emitState();
      } catch (err) {
        if (gen !== this.generation || controller.signal.aborted) return;
        const error = err instanceof Error ? err : new Error("語音轉寫失敗");
        this.failed = true;
        this.processing = false;
        this.activeAbort = null;
        this.emitState();
        this.options.onError?.(error, head);
        return;
      } finally {
        if (this.activeAbort === controller) this.activeAbort = null;
      }
    }

    if (gen !== this.generation) return;
    this.processing = false;
    this.emitState();
    this.maybeEmitComplete();
  }
}

export interface RecorderLike {
  readonly state: RecordingState;
  readonly mimeType: string;
  ondataavailable: ((ev: { data?: Blob }) => void) | null;
  onstop: (() => void) | null;
  onerror: ((ev: Event & { error?: { message?: string } }) => void) | null;
  start: () => void;
  stop: () => void;
}

export interface VoiceRecorderControllerOptions {
  mode: VoiceRecordMode;
  segmentSeconds: number;
  stream: MediaStream;
  onSegment: (segment: VoiceSegment<Blob>) => void;
  onLimitReached?: () => void;
  onStopped: (summary: { cancelled: boolean; emittedSegments: number }) => void;
  onError: (error: Error) => void;
  createRecorder?: (stream: MediaStream, mimeType?: string) => RecorderLike;
}

const PREFERRED_MIME_TYPES = [
  "audio/webm;codecs=opus",
  "audio/webm",
  "audio/mp4",
  "audio/ogg;codecs=opus",
];

function pickSupportedMimeType(): string | undefined {
  if (typeof MediaRecorder === "undefined" || typeof MediaRecorder.isTypeSupported !== "function") {
    return undefined;
  }
  return PREFERRED_MIME_TYPES.find((t) => MediaRecorder.isTypeSupported(t));
}

function defaultCreateRecorder(stream: MediaStream, mimeType?: string): RecorderLike {
  return mimeType ? new MediaRecorder(stream, { mimeType }) : new MediaRecorder(stream);
}

/**
 * Manages MediaRecorder lifecycles across `unlimited`, `chunked`, and `limit` modes.
 * In `chunked` mode, each segment gets its own fresh MediaRecorder on the same MediaStream
 * so every emitted Blob is an independently decodable audio container with full headers.
 */
export class VoiceRecorderController {
  private readonly mode: VoiceRecordMode;
  private readonly segmentMs: number;
  private readonly stream: MediaStream;
  private readonly chosenMimeType: string | undefined;
  private readonly createRecorder: (stream: MediaStream, mimeType?: string) => RecorderLike;
  private readonly onSegment: (segment: VoiceSegment<Blob>) => void;
  private readonly onLimitReached?: () => void;
  private readonly onStopped: (summary: { cancelled: boolean; emittedSegments: number }) => void;
  private readonly onError: (error: Error) => void;

  private activeRecorder: RecorderLike | null = null;
  private timerId: ReturnType<typeof setTimeout> | null = null;
  private nextIndex = 0;
  private nextEmitIndex = 0;
  private readyBuffer = new Map<number, VoiceSegment<Blob> | null>();
  private pendingStops = 0;
  private emittedSegments = 0;
  private stopping = false;
  private cancelled = false;
  private finished = false;
  private trackCleanups: Array<() => void> = [];

  constructor(options: VoiceRecorderControllerOptions) {
    this.mode = normalizeVoiceRecordMode(options.mode);
    this.segmentMs = clampVoiceSegmentSeconds(options.segmentSeconds) * 1000;
    this.stream = options.stream;
    this.createRecorder = options.createRecorder ?? defaultCreateRecorder;
    this.chosenMimeType = options.createRecorder ? undefined : pickSupportedMimeType();
    this.onSegment = options.onSegment;
    this.onLimitReached = options.onLimitReached;
    this.onStopped = options.onStopped;
    this.onError = options.onError;
  }

  start(): void {
    this.attachTrackListeners();
    try {
      this.startSegmentRecorder();
    } catch (err) {
      this.releaseResources();
      throw err;
    }
    this.scheduleTimer();
  }

  stop(): void {
    if (this.finished || this.stopping || this.cancelled) return;
    this.stopping = true;
    this.clearTimer();
    const rec = this.activeRecorder;
    this.activeRecorder = null;
    if (rec && rec.state !== "inactive") {
      try {
        rec.stop();
        return;
      } catch {
        // Fall through to finalize if already stopped.
      }
    }
    this.maybeFinalize();
  }

  cancel(): void {
    if (this.finished) return;
    this.cancelled = true;
    this.stopping = true;
    this.clearTimer();
    const rec = this.activeRecorder;
    this.activeRecorder = null;
    if (rec && rec.state !== "inactive") {
      try {
        rec.stop();
      } catch {
        // ignore
      }
    }
    this.readyBuffer.clear();
    this.releaseResources();
    this.finished = true;
    this.onStopped({ cancelled: true, emittedSegments: this.emittedSegments });
  }

  private attachTrackListeners(): void {
    const tracks = typeof this.stream.getAudioTracks === "function"
      ? this.stream.getAudioTracks()
      : this.stream.getTracks();
    for (const track of tracks) {
      const onEnded = () => {
        if (this.finished || this.stopping || this.cancelled) return;
        this.stop();
      };
      if (typeof track.addEventListener === "function") {
        track.addEventListener("ended", onEnded);
        this.trackCleanups.push(() => track.removeEventListener("ended", onEnded));
      }
    }
  }

  private clearTimer(): void {
    if (this.timerId !== null) {
      clearTimeout(this.timerId);
      this.timerId = null;
    }
  }

  private scheduleTimer(): void {
    this.clearTimer();
    if (this.finished || this.stopping || this.cancelled) return;
    if (this.mode === "limit") {
      this.timerId = setTimeout(() => {
        this.timerId = null;
        if (this.finished || this.stopping || this.cancelled) return;
        this.onLimitReached?.();
        this.stop();
      }, this.segmentMs);
    } else if (this.mode === "chunked") {
      this.timerId = setTimeout(() => {
        this.timerId = null;
        this.rotateChunk();
      }, this.segmentMs);
    }
  }

  private rotateChunk(): void {
    if (this.finished || this.stopping || this.cancelled) return;
    const prev = this.activeRecorder;
    if (!prev) return;

    // Prefer starting the next standalone recorder immediately for minimal audio gap.
    // Some mobile browsers (e.g. iOS Safari) disallow two recorders on the same MediaStream;
    // in that case fall back to starting the next recorder right when `prev.onstop` fires.
    let startedNext = false;
    try {
      this.startSegmentRecorder();
      startedNext = true;
    } catch {
      this.activeRecorder = null;
    }

    if (startedNext) {
      this.scheduleTimer();
    } else {
      const origStop = prev.onstop;
      prev.onstop = () => {
        origStop?.();
        if (!this.finished && !this.stopping && !this.cancelled) {
          try {
            this.startSegmentRecorder();
            this.scheduleTimer();
          } catch (err) {
            this.handleFatalError(err instanceof Error ? err : new Error("分段錄音無法啟動下一段"));
          }
        }
      };
    }

    if (prev.state !== "inactive") {
      try {
        prev.stop();
      } catch (err) {
        this.handleFatalError(err instanceof Error ? err : new Error("分段錄音切換失敗"));
      }
    }
  }

  private startSegmentRecorder(): void {
    const segIndex = this.nextIndex;
    const recorder = this.createRecorder(this.stream, this.chosenMimeType);
    const chunks: Blob[] = [];

    recorder.ondataavailable = (ev) => {
      if (ev.data && ev.data.size > 0) chunks.push(ev.data);
    };

    recorder.onerror = (ev) => {
      if (this.cancelled || this.finished) return;
      const msg = ev?.error?.message || "麥克風錄音發生錯誤";
      this.handleFatalError(new Error(msg));
    };

    recorder.onstop = () => {
      this.pendingStops = Math.max(0, this.pendingStops - 1);
      if (this.activeRecorder === recorder) {
        this.activeRecorder = null;
      }
      if (this.cancelled || this.finished) {
        return;
      }

      const isTail = this.stopping && this.pendingStops === 0 && this.activeRecorder === null;
      if (chunks.length > 0) {
        const mimeType = recorder.mimeType || this.chosenMimeType || "audio/webm";
        const audio = new Blob(chunks, { type: mimeType });
        this.readyBuffer.set(segIndex, {
          index: segIndex,
          audio,
          mimeType,
          isTail,
        });
      } else {
        this.readyBuffer.set(segIndex, null);
      }

      this.flushOrderedSegments();
      this.maybeFinalize();
    };

    recorder.start();
    this.nextIndex += 1;
    this.pendingStops += 1;
    this.activeRecorder = recorder;
  }

  private flushOrderedSegments(): void {
    while (this.readyBuffer.has(this.nextEmitIndex)) {
      const seg = this.readyBuffer.get(this.nextEmitIndex);
      this.readyBuffer.delete(this.nextEmitIndex);
      this.nextEmitIndex += 1;
      if (seg) {
        this.emittedSegments += 1;
        this.onSegment(seg);
      }
    }
  }

  private maybeFinalize(): void {
    if (this.finished || this.cancelled || !this.stopping) return;
    if (this.pendingStops > 0 || this.activeRecorder !== null) return;
    this.flushOrderedSegments();
    this.releaseResources();
    this.finished = true;
    this.onStopped({ cancelled: false, emittedSegments: this.emittedSegments });
  }

  private handleFatalError(error: Error): void {
    if (this.finished || this.cancelled) return;
    this.clearTimer();
    this.stopping = true;
    const rec = this.activeRecorder;
    this.activeRecorder = null;
    if (rec && rec.state !== "inactive") {
      try {
        rec.stop();
      } catch {
        // ignore
      }
    }
    this.releaseResources();
    this.finished = true;
    this.onError(error);
  }

  private releaseResources(): void {
    this.clearTimer();
    for (const cleanup of this.trackCleanups) cleanup();
    this.trackCleanups = [];
    try {
      this.stream.getTracks().forEach((t) => t.stop());
    } catch {
      // ignore
    }
  }
}
