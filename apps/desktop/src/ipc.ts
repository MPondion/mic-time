import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Hotkey, Output, Phone, View, WindowMode } from "./view";

type Commands = {
  view: [undefined, View];
  outputs: [undefined, Output[]];
  phones: [undefined, Phone[]];
  set_muted: [{ muted: boolean }, void];
  set_preset: [{ name: string }, void];
  set_effect: [{ name: string; value: string }, void];
  choose_output: [{ id: string; allowSpeakers: boolean }, void];
  set_quality: [{ name: string }, void];
  disconnect: [undefined, void];
  connect: [undefined, void];
  pair: [undefined, void];
  answer_pairing: [{ matches: boolean }, void];
  retry: [undefined, void];
  forget: [{ id: string }, void];
  pick_phone: [{ id: string }, void];
  set_start_with_windows: [{ on: boolean }, void];
  set_window: [{ window: WindowMode }, void];
  set_hotkey: [{ hotkey: Hotkey }, void];
  fit: [{ height: number }, void];
  hide: [undefined, void];
};

/** The program behind the panel. Tests and the preview swap it. */
export type Host = {
  onView(cb: (view: View) => void): () => void;
  /** The loudest sample since the last one, 0 to 1. */
  onLevel(cb: (level: number) => void): () => void;
  send<C extends keyof Commands>(
    command: C,
    args?: Commands[C][0],
  ): Promise<Commands[C][1]>;
};

function on<T>(event: string, cb: (payload: T) => void) {
  const ready = listen<T>(event, (e) => cb(e.payload));
  return () => void ready.then((stop) => stop());
}

export const tauri: Host = {
  onView: (cb) => on("view", cb),
  onLevel: (cb) => on("level", cb),
  send: (command, args) => invoke(command, args),
};
