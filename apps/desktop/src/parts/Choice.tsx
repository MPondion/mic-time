import type { CSSProperties } from "react";

type Props = {
  label: string;
  options: [id: string, name: string][];
  chosen: string | null;
  note?: string;
  onPick: (id: string) => void;
};

export function Choice({ label, options, chosen, note, onPick }: Props) {
  const at = options.findIndex(([id]) => id === chosen);
  return (
    <section className="group" aria-label={label}>
      <h2>{label}</h2>
      <div className="segments">
        <span
          className={at < 0 ? "marker none" : "marker"}
          style={{ "--n": options.length, "--at": Math.max(at, 0) } as CSSProperties}
        />
        {options.map(([id, name]) => (
          <button
            key={id}
            aria-pressed={id === chosen}
            onClick={() => onPick(id)}
          >
            {name}
          </button>
        ))}
      </div>
      {note && <p key={note} className="quiet small note">{note}</p>}
    </section>
  );
}
