// What the engine says, as `src-tauri/src/view.rs` writes it.

export type Screen =
  | { kind: "chooseOutput"; missing: string | null }
  | { kind: "noPhone" }
  | { kind: "disconnected" }
  | { kind: "searching" }
  | { kind: "several"; phones: Phone[] }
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

/** Two phones can have the same name, never the same id. */
export type Phone = { id: string; name: string };

export type WindowMode = "popup" | "pinned" | "window";

export type Hotkey = {
  action: "mute" | "connect" | "pair" | "open";
  keys: string;
  on: boolean;
};

/** Breaks in the sound over the last hour. */
export type Connection = { network: number; pc: number; longestMs: number };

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
  window: WindowMode;
  hotkeys: Hotkey[];
  connection: Connection;
};

/** Device names carry the maker in brackets: "Speakers (Realtek Audio)". */
export const shortName = (name: string) => name.split(" (")[0] || name;

export const maker = (name: string) => / \((.*)\)$/.exec(name)?.[1] ?? "";
