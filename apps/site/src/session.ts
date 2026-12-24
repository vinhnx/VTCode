/** The recorded session the page replays. Written by `scripts/prepare-session.ts`. */
export type SessionEvent =
  | { readonly at: number; readonly kind: "prompt"; readonly text: string; readonly typing: number }
  | { readonly at: number; readonly kind: "say"; readonly text: string; readonly streaming: number; readonly final: boolean }
  | { readonly at: number; readonly kind: "run"; readonly command: string }
  | { readonly at: number; readonly kind: "ran"; readonly exit: number; readonly total: number; readonly lines: readonly string[] }
  | { readonly at: number; readonly kind: "patch"; readonly file: string; readonly lines: readonly string[] };

export interface Session {
  readonly version: string;
  readonly model: string;
  /** Length of the opening close-up, before the first prompt is typed. */
  readonly opening: number;
  readonly duration: number;
  /** End time of each turn, in order. */
  readonly turns: readonly number[];
  readonly events: readonly SessionEvent[];
}
