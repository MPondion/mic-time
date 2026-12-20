import { useCallback, useEffect, useState } from "react";
import type { Host } from "../ipc";
import type { View } from "../view";
import { type Motion, motion, setMotion } from "../motion";
import { Choice } from "./Choice";
import { Switch } from "./Switch";

const qualityNotes: Record<string, string> = {
  low: "Least data, for weak Wi-Fi.",
  balanced: "Clear voice. The default.",
  high: "Most detail, for recording.",
};

type Props = { host: Host; view: View; onPair: () => void };

export function Settings({ host, view, onPair }: Props) {
  const [phones, setPhones] = useState<string[]>([]);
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
      <div className="section">
        <Switch
          label="Start with Windows"
          on={view.startWithWindows}
          onChange={(on) => void host.send("set_start_with_windows", { on })}
        />
      </div>
      <section className="section group" aria-label="Paired phones">
        <h2>Paired phones</h2>
        {phones.length === 0 && <p className="quiet">None yet.</p>}
        {phones.map((name) => (
          <div className="row" key={name}>
            <span>{name}</span>
            {forgetting === name ? (
              <span className="row">
                <button className="link" onClick={() => setForgetting(null)}>
                  Keep
                </button>
                <button
                  className="link"
                  onClick={() => {
                    setForgetting(null);
                    void host.send("forget", { name }).then(load);
                  }}
                >
                  Yes, forget it
                </button>
              </span>
            ) : (
              <button
                className="link"
                aria-label={`Forget ${name}`}
                onClick={() => setForgetting(name)}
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
