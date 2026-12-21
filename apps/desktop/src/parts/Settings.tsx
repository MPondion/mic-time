import { useCallback, useEffect, useState } from "react";
import type { Host } from "../ipc";
import type { Connection, Phone, View, WindowMode } from "../view";
import { type Motion, motion, setMotion } from "../motion";
import { Choice } from "./Choice";
import { Switch } from "./Switch";

const qualityNotes: Record<string, string> = {
  low: "Least data, for weak Wi-Fi.",
  balanced: "Clear voice. The default.",
  high: "Most detail, for recording.",
};

const windowNotes: Record<WindowMode, string> = {
  window: "An ordinary window. Closing it keeps the sound going.",
  pinned: "Stays above your other windows.",
  popup: "Opens by the tray icon, hides when you click elsewhere.",
};

const times = (n: number) => (n === 1 ? "Once" : `${n} times`);

/** Says where breaks in the sound came from, so the right thing gets fixed. */
export function breaks({ network, pc, longestMs }: Connection): string {
  if (!network && !pc) return "No breaks in the last hour.";
  const parts = [];
  if (network)
    parts.push(`${times(network)} nothing arrived from the phone, usually the Wi-Fi.`);
  if (pc) parts.push(`${times(pc)} this PC was too busy to play.`);
  return `${parts.join(" ")} Longest: ${(longestMs / 1000).toFixed(1)} s.`;
}

type Props = {
  host: Host;
  view: View;
  onPair: () => void;
  onHotkeys: () => void;
};

export function Settings({ host, view, onPair, onHotkeys }: Props) {
  const [phones, setPhones] = useState<Phone[]>([]);
  const [moves, setMoves] = useState(motion);
  const [forgetting, setForgetting] = useState<string | null>(null);
  const load = useCallback(
    () => host.send("phones").then(setPhones, () => setPhones([])),
    [host],
  );
  useEffect(() => void load(), [load]);

  return (
    <>
      <Choice
        label="Quality"
        options={[
          ["low", "Low"],
          ["balanced", "Balanced"],
          ["high", "High"],
        ]}
        chosen={view.quality}
        note={`${qualityNotes[view.quality] ?? ""} Changing it reconnects the phone.`}
        onPick={(name) => void host.send("set_quality", { name })}
      />
      <Choice
        label="Animations"
        options={[
          ["off", "Off"],
          ["fast", "Fast"],
          ["normal", "Normal"],
          ["slow", "Slow"],
        ]}
        chosen={moves}
        onPick={(name) => {
          setMotion(name as Motion);
          setMoves(name as Motion);
        }}
      />
      <Choice
        label="Window"
        options={[
          ["window", "Normal"],
          ["pinned", "Pin on top"],
          ["popup", "Pop-up"],
        ]}
        chosen={view.window}
        note={windowNotes[view.window]}
        onPick={(window) =>
          void host.send("set_window", { window: window as WindowMode })
        }
      />
      <div className="section group">
        <Switch
          label="Start with Windows"
          on={view.startWithWindows}
          onChange={(on) => void host.send("set_start_with_windows", { on })}
        />
        <div className="row">
          <span>
            Hotkeys{" "}
            <span className="quiet">
              {view.hotkeys.filter((h) => h.on).length || "none"} on
            </span>
          </span>
          <button className="link" aria-label="Set up hotkeys" onClick={onHotkeys}>
            Set up
          </button>
        </div>
      </div>
      <section className="section group" aria-label="Sound breaks">
        <h2>Sound breaks</h2>
        <p className="quiet">{breaks(view.connection)}</p>
      </section>
      <section className="section group" aria-label="Paired phones">
        <h2>Paired phones</h2>
        {phones.length === 0 && <p className="quiet">None yet.</p>}
        {phones.map(({ id, name }) => (
          <div className="row" key={id}>
            <span>{name}</span>
            {forgetting === id ? (
              <span className="row">
                <button className="link" onClick={() => setForgetting(null)}>
                  Keep
                </button>
                <button
                  className="link"
                  onClick={() => {
                    setForgetting(null);
                    void host.send("forget", { id }).then(load);
                  }}
                >
                  Yes, forget it
                </button>
              </span>
            ) : (
              <button
                className="link"
                aria-label={`Forget ${name}`}
                onClick={() => setForgetting(id)}
              >
                Forget
              </button>
            )}
          </div>
        ))}
        <div className="actions">
          <button className="button" onClick={onPair}>
            Pair a phone
          </button>
        </div>
      </section>
    </>
  );
}
