// A made-up engine, for looking at every screen in a browser:
// ?mock=live&theme=dark. Only in development builds.

import type { Host } from "./ipc";
import type { Hotkey, Output, Screen, View, WindowMode } from "./view";

const cable: Output = {
  id: "cable",
  name: "CABLE Input (VB-Audio Virtual Cable)",
  isVirtual: true,
};
const speakers: Output = {
  id: "speakers",
  name: "Speakers (Realtek(R) Audio)",
  isVirtual: false,
};
const monitor: Output = {
  id: "monitor",
  name: "LG ULTRAGEAR (NVIDIA High Definition Audio)",
  isVirtual: false,
};

const screens: Record<string, Screen> = {
  chooseOutput: { kind: "chooseOutput", missing: null },
  noCable: { kind: "chooseOutput", missing: null },
  missing: { kind: "chooseOutput", missing: cable.name },
  noPhone: { kind: "noPhone" },
  disconnected: { kind: "disconnected" },
  searching: { kind: "searching" },
  several: {
    kind: "several",
    phones: [
      { id: "3F-A0-12-9C", name: "Galaxy A54" },
      { id: "71-0B-E4-5D", name: "Galaxy Tab S9" },
    ],
  },
  calling: { kind: "calling" },
  pairing: { kind: "pairing", phone: "Galaxy A54", code: "418 203" },
  live: { kind: "live" },
  muted: { kind: "live" },
  phoneMuted: { kind: "phoneMuted" },
  micFailed: { kind: "micFailed" },
  lost: { kind: "lost" },
  retrying: { kind: "retrying", why: "the phone is busy with another PC" },
  forgotten: { kind: "forgotten" },
  failed: {
    kind: "failed",
    why: "nobody answered the pairing request in time, so pairing stopped",
  },
};

export const mockNames = Object.keys(screens);

export function mockView(name: string): View {
  const screen = screens[name] ?? screens.live!;
  const on = ["live", "phoneMuted", "micFailed", "lost"].includes(screen.kind);
  const chosen = screen.kind !== "chooseOutput";
  return {
    screen,
    phone: on ? "Galaxy A54" : null,
    muted: name === "muted",
    delayMs: screen.kind === "live" || screen.kind === "phoneMuted" ? 38 : null,
    quality: "balanced",
    effects: {
      noise: 80,
      gainDb: 0,
      gateDb: null,
      echo: true,
      steady: "medium",
      autoLevel: true,
      bypass: false,
    },
    preset: "calls",
    output: chosen ? cable : null,
    listenTo: chosen ? "CABLE Output" : null,
    startWithWindows: false,
    window: "window",
    hotkeys: [
      { action: "mute", keys: "Ctrl+Alt+M", on: true },
      { action: "connect", keys: "Ctrl+Alt+K", on: false },
      { action: "pair", keys: "Ctrl+Alt+P", on: false },
      { action: "open", keys: "Ctrl+Alt+O", on: false },
    ],
    connection: { network: 3, pc: 0, longestMs: 620 },
  };
}

/** `jump` goes to another screen, as the engine would. */
export function mockHost(
  name: string,
): Host & { jump: (name: string) => void } {
  let view = mockView(name);
  const listeners = new Set<(v: View) => void>();
  const change = (part: Partial<View>) => {
    view = { ...view, ...part };
    listeners.forEach((l) => l(view));
  };
  const answers: Record<string, (args: never) => unknown> = {
    view: () => view,
    outputs: () =>
      name === "noCable" ? [speakers, monitor] : [cable, speakers, monitor],
    phones: () => [{ id: "3F-A0-12-9C", name: "Galaxy A54" }],
    pick_phone: () => change(mockView("calling")),
    set_muted: (a: { muted: boolean }) => change({ muted: a.muted }),
    set_preset: (a: { name: string }) =>
      change({
        preset: a.name,
        effects: {
          ...view.effects,
          noise: { gaming: 100, recording: 40 }[a.name] ?? 80,
          gateDb: a.name === "gaming" ? -50 : null,
          bypass: a.name === "raw",
        },
      }),
    set_effect: (a: { name: string; value: string }) => {
      const n = Number(a.value);
      const part = {
        noise: { noise: n },
        gain: { gainDb: n },
        gate: { gateDb: a.value === "off" ? null : n },
        echo: { echo: a.value === "on" },
      }[a.name];
      change({ preset: null, effects: { ...view.effects, ...part } });
    },
    choose_output: () =>
      change({ ...mockView("searching"), output: cable }),
    set_quality: (a: { name: string }) => change({ quality: a.name }),
    set_start_with_windows: (a: { on: boolean }) =>
      change({ startWithWindows: a.on }),
    set_window: (a: { window: WindowMode }) => change({ window: a.window }),
    set_hotkey: (a: { hotkey: Hotkey }) =>
      change({
        hotkeys: view.hotkeys.map((h) =>
          h.action === a.hotkey.action ? a.hotkey : h,
        ),
      }),
    disconnect: () => change(mockView("disconnected")),
    connect: () => change(mockView("live")),
    pair: () => change(mockView("pairing")),
    answer_pairing: (a: { matches: boolean }) =>
      change(mockView(a.matches ? "live" : "noPhone")),
  };
  return {
    jump: (to) => change(mockView(to)),
    onView(cb) {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    onLevel(cb) {
      let level = 0.4;
      const timer = setInterval(() => {
        level = Math.max(0.02, Math.min(0.9, level + (Math.random() - 0.5) * 0.3));
        cb(view.screen.kind === "live" && !view.muted ? level : 0);
      }, 50);
      return () => clearInterval(timer);
    },
    send: async (command, args) =>
      answers[command]?.(args as never) as never,
  };
}
