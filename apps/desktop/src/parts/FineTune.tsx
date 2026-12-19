import { useEffect, useRef, useState } from "react";
import type { Host } from "../ipc";
import type { Effects } from "../view";
import { Chevron } from "./icons";
import { Switch } from "./Switch";

type SliderProps = {
  label: string;
  value: number;
  min: number;
  max: number;
  step: number;
  show: (n: number) => string;
  disabled: boolean;
  onChange: (n: number) => void;
};

function Slider(p: SliderProps) {
  const [mine, setMine] = useState(p.value);
  const touched = useRef(0);
  // The engine echoes every step back a little late. While the person is
  // dragging, those echoes must not pull the slider away.
  useEffect(() => {
    const wait = touched.current + 400 - Date.now();
    if (wait <= 0) return setMine(p.value);
    const timer = setTimeout(() => setMine(p.value), wait);
    return () => clearTimeout(timer);
  }, [p.value]);

  return (
    <label className="slider">
      <span className="row">
        <span>{p.label}</span>
        <span className="quiet">{p.show(mine)}</span>
      </span>
      <input
        type="range"
        min={p.min}
        max={p.max}
        step={p.step}
        value={mine}
        disabled={p.disabled}
        aria-valuetext={p.show(mine)}
        onChange={(e) => {
          const n = e.target.valueAsNumber;
          touched.current = Date.now();
          setMine(n);
          p.onChange(n);
        }}
      />
    </label>
  );
}

/** Here and below the gate is off. */
const GATE_OFF = -80;

export function FineTune({ host, effects }: { host: Host; effects: Effects }) {
  const [open, setOpen] = useState(false);
  const set = (name: string) => (value: number | string) =>
    void host.send("set_effect", { name, value: String(value) });
  const raw = effects.bypass;
  return (
    <section className="fold">
      <button aria-expanded={open} onClick={() => setOpen(!open)}>
        Fine-tune
        <Chevron />
      </button>
      {open && (
        <div className="controls">
          {raw && (
            <p className="quiet">
              Raw skips these. Pick another sound to change them.
            </p>
          )}
          <Slider
            label="Background noise removal"
            value={effects.noise}
            min={0}
            max={100}
            step={5}
            show={(n) => (n === 0 ? "Off" : `${n}%`)}
            disabled={raw}
            onChange={set("noise")}
          />
          <Slider
            label="Gain"
            value={effects.gainDb}
            min={-12}
            max={12}
            step={1}
            show={(n) => `${n > 0 ? "+" : ""}${n} dB`}
            disabled={raw}
            onChange={set("gain")}
          />
          <Slider
            label="Gate, silence below"
            value={effects.gateDb ?? GATE_OFF}
            min={GATE_OFF}
            max={-20}
            step={1}
            show={(n) => (n <= GATE_OFF ? "Off" : `${n} dB`)}
            disabled={raw}
            onChange={(n) => set("gate")(n <= GATE_OFF ? "off" : n)}
          />
          <Switch
            label="Remove my speakers' echo"
            on={effects.echo}
            onChange={(on) => set("echo")(on ? "on" : "off")}
          />
        </div>
      )}
    </section>
  );
}
