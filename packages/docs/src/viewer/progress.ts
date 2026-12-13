import type { OpenProgress, OpenProgressStage } from "./protocol.js";

type StageRange = readonly [start: number, end: number];

/** The stages that run one after another once the document's bytes and the engine are there. */
type LaterStage = Exclude<OpenProgressStage, "engine" | "download">;

/**
 * Where each part of an open lies in its overall `0..1` fraction. The start is the part before
 * the scan: the engine's start, the document's download, or both at once, which share its range.
 */
type StageRanges = Readonly<Record<"start" | LaterStage, StageRange>>;

/** An open that waits for the engine to start. */
const COLD_RANGES: StageRanges = {
  start: [0.0, 0.35],
  scan: [0.35, 0.4],
  fonts: [0.4, 0.72],
  layout: [0.72, 0.99],
  render: [1.0, 1.0],
};

/** An open that downloads its document while the engine starts. */
const COLD_DOWNLOAD_RANGES: StageRanges = {
  start: [0.0, 0.4],
  scan: [0.4, 0.44],
  fonts: [0.44, 0.74],
  layout: [0.74, 0.99],
  render: [1.0, 1.0],
};

/** An open with the engine started already. */
const WARM_RANGES: StageRanges = {
  start: [0.0, 0.0],
  scan: [0.0, 0.08],
  fonts: [0.08, 0.48],
  layout: [0.48, 0.99],
  render: [1.0, 1.0],
};

/** An open that downloads its document, with the engine started already. */
const WARM_DOWNLOAD_RANGES: StageRanges = {
  start: [0.0, 0.3],
  scan: [0.3, 0.35],
  fonts: [0.35, 0.65],
  layout: [0.65, 0.99],
  render: [1.0, 1.0],
};

/** The fraction of `raw` clamped to `0..1`, or null when it is not a number. */
function fractionOf(raw: OpenProgress): number | null {
  return raw.fraction !== null && Number.isFinite(raw.fraction)
    ? Math.max(0, Math.min(1, raw.fraction))
    : null;
}

/**
 * Maps per-stage worker/element progress updates onto one monotonic `0..1` overall fraction for
 * a single document open, honoring {@link OpenProgress.fraction}'s contract across cold (engine
 * loading) and warm (engine already ready) opens, with or without a download of the document.
 */
export class OpenProgressTracker {
  #engine: boolean;
  #download = false;
  /** The latest fraction of the engine's start, or null while it is not known. */
  #engineDone: number | null = null;
  /** The latest fraction of the download, or null while it is not known. */
  #downloadDone: number | null = null;
  #highWater: number | null = null;

  constructor(includeEngine = true) {
    this.#engine = includeEngine;
  }

  /** Resets tracking for a new document open, or for a new engine. */
  reset(includeEngine: boolean): void {
    this.#engine = includeEngine;
    this.#download = false;
    this.#engineDone = null;
    this.#downloadDone = null;
    this.#highWater = null;
  }

  /**
   * Begins the progress of an open, which downloads its document when `download` says so: its
   * download then counts in the start, beside the engine's start while that still runs, and
   * begins with none of its bytes. The engine's progress so far stays, and the open's fraction
   * starts again from it.
   */
  begin(download: boolean): void {
    this.#download = download;
    this.#downloadDone = download ? 0 : null;
    this.#highWater = null;
  }

  #ranges(): StageRanges {
    if (this.#engine) {
      return this.#download ? COLD_DOWNLOAD_RANGES : COLD_RANGES;
    }
    return this.#download ? WARM_DOWNLOAD_RANGES : WARM_RANGES;
  }

  /**
   * The fraction of the start: the mean of the parts that run, a part not known yet counting as
   * none done, or null while no part that runs is known.
   */
  #startDone(): number | null {
    const parts = [
      ...(this.#engine ? [this.#engineDone] : []),
      ...(this.#download ? [this.#downloadDone] : []),
    ];
    if (parts.every((part) => part === null)) {
      return null;
    }
    return (
      parts.reduce<number>((sum, part) => sum + (part ?? 0), 0) / parts.length
    );
  }

  /** Converts a raw stage-local snapshot into a monotonic overall progress snapshot. */
  update(raw: OpenProgress): OpenProgress {
    if (raw.complete) {
      this.#highWater = 1;
      return { ...raw, fraction: 1 };
    }

    const ranges = this.#ranges();
    let mapped: number | null;
    if (raw.stage === "engine" || raw.stage === "download") {
      const done = fractionOf(raw);
      if (raw.stage === "engine") {
        this.#engineDone = done ?? this.#engineDone;
      } else {
        this.#downloadDone = done ?? this.#downloadDone;
      }
      const [start, end] = ranges.start;
      const startDone = this.#startDone();
      // Truly indeterminate before any determinate progress has been reported (e.g. bundled
      // WASM instantiation, or a download, without a known length); later it holds.
      mapped =
        startDone !== null
          ? start + (end - start) * startDone
          : this.#highWater === null
            ? null
            : start;
    } else {
      const [start, end] = ranges[raw.stage];
      const done = fractionOf(raw);
      if (done !== null) {
        mapped = start + (end - start) * done;
      } else if (raw.stage === "scan") {
        // Scan emits a single indeterminate snapshot before fonts start.
        mapped = (start + end) / 2;
      } else {
        // Initial layout (or another indeterminate snapshot) holds at the stage floor instead of
        // snapping back to indeterminate or rewinding past completed stages.
        mapped = start;
      }
    }

    if (mapped === null) {
      return { ...raw, fraction: null };
    }

    const monotonic =
      this.#highWater === null ? mapped : Math.max(this.#highWater, mapped);
    const bounded = Math.min(0.99, monotonic);
    this.#highWater = bounded;
    return { ...raw, fraction: bounded };
  }
}
