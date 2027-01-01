export interface Shot {
  readonly zoom: number;
  readonly pitch: number;
  readonly roll: number;
  /** 1 while framed on the cursor, 0 once framed on the whole window. Also the strength of the blur. */
  readonly near: number;
  readonly opacity: number;
}

const PULL_BACK = 3000;
const CLOSE_UP = 4.6;
/** Without motion, the close-up fades out and the windows fade in, each over `FADE`, around `CUT` into the prompt. */
const CUT = 900;
const FADE = 450;

const easeInOut = (value: number): number => (value < 0.5 ? 4 * value ** 3 : 1 - (-2 * value + 2) ** 3 / 2);

/**
 * Opening shot: hold on the cursor, then pull back while the first prompt types itself. For visitors who asked for less
 * motion nothing moves; the close-up dissolves into the full view instead.
 */
export function cameraAt(at: number, opening: number, motion: boolean): Shot {
  const cut = opening + CUT;
  const near = motion
    ? 1 - easeInOut(Math.min(1, Math.max(0, (at - opening) / PULL_BACK)))
    : at < cut ? 1 : 0;
  const push = motion ? 0.04 * near * Math.min(1, at / opening) : 0;
  return {
    // Interpolating the exponent makes the zoom look constant in speed.
    zoom: CLOSE_UP ** near * (1 + push),
    pitch: 38 * near,
    roll: -14 * near,
    near,
    opacity: motion ? 1 : Math.min(1, Math.abs(at - cut) / FADE),
  };
}
