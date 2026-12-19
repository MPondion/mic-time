// What the engine says, as `src-tauri/src/view.rs` writes it.

export type Screen =
  | { kind: "chooseOutput"; missing: string | null }
  | { kind: "noPhone" }
  | { kind: "searching" }
  | { kind: "several"; names: string[] }
  | { kind: "calling" }
  | { kind: "pairing"; phone: string; code: string }
  | { kind: "live" }
  | { kind: "phoneMuted" }
  | { kind: "micFailed" }
  | { kind: "lost" }
  | { kind: "retrying"; why: string }
  | { kind: "forgotten" }
  | { kind: "failed"; why: string };

export type Output = { id: string; name: string; isVirtual: boolean };

export type Effects = {
  noise: number;
  gainDb: number;
  gateDb: number | null;
  echo: boolean;
  steady: string;
  autoLevel: boolean;
  bypass: boolean;
};

export type View = {
  screen: Screen;
  phone: string | null;
  muted: boolean;
  delayMs: number | null;
  quality: string;
  effects: Effects;
  preset: string | null;
  output: Output | null;
  listenTo: string | null;
  startWithWindows: boolean;
};

/** Device names carry the maker in brackets: "Speakers (Realtek Audio)". */
export const shortName = (name: string) => name.split(" (")[0] || name;

export const maker = (name: string) => / \((.*)\)$/.exec(name)?.[1] ?? "";
