import { type KeyboardEvent, useState } from "react";
import type { Host } from "../ipc";
import type { Hotkey } from "../view";
import { Switch } from "./Switch";

const names: Record<Hotkey["action"], string> = {
  mute: "Mute or unmute",
  connect: "Connect or disconnect",
  pair: "Pair a phone",
  open: "Open Mic Time",
};

/** The keys held down, as the engine writes them: "Ctrl+Alt+M". Null while
 * only Ctrl, Alt and the like are down. */
export function pressed(e: {
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}): string | null {
  if (!e.code || /^(Control|Alt|Shift|Meta|OS)/.test(e.code)) return null;
  return [
    e.ctrlKey && "Ctrl",
    e.altKey && "Alt",
    e.shiftKey && "Shift",
    e.metaKey && "Super",
    e.code.replace(/^(Key|Digit)/, ""),
  ]
    .filter(Boolean)
    .join("+");
}

export function Hotkeys({ host, hotkeys }: { host: Host; hotkeys: Hotkey[] }) {
  const [waiting, setWaiting] = useState<Hotkey["action"] | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const change = (hotkey: Hotkey) =>
    host.send("set_hotkey", { hotkey }).then(
      () => setProblem(null),
      (why) => setProblem(String(why)),
    );
  const listen = (e: KeyboardEvent, h: Hotkey) => {
    if (waiting !== h.action || e.code === "Tab") return;
    e.preventDefault();
    e.stopPropagation();
    if (e.code === "Escape") return setWaiting(null);
    const keys = pressed(e);
    if (!keys) return;
    setWaiting(null);
    void change({ ...h, keys, on: true });
  };
  return (
    <>
      <p className="quiet">
        These work while another program or a game is in front. Click the keys
        to change them.
      </p>
      {hotkeys.map((h) => (
        <section className="section hotkey" key={h.action} aria-label={names[h.action]}>
          <Switch
            label={names[h.action]}
            on={h.on}
            onChange={(on) => void change({ ...h, on })}
          />
          <button
            className="keys"
            aria-label={
              waiting === h.action
                ? "Press the new keys"
                : `Change ${h.keys} for ${names[h.action]}`
            }
            onClick={() => setWaiting(h.action)}
            onBlur={() => setWaiting(null)}
            onKeyDown={(e) => listen(e, h)}
          >
            {waiting === h.action
              ? "Press the new keys, or Esc"
              : h.keys.replace("Super", "Win").split("+").join(" + ")}
          </button>
        </section>
      ))}
      {problem && (
        <p className="error" role="alert">
          {problem}.
        </p>
      )}
    </>
  );
}
