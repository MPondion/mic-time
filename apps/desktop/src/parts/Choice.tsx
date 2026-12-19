type Props = {
  label: string;
  options: [id: string, name: string][];
  chosen: string | null;
  note?: string;
  onPick: (id: string) => void;
};

export function Choice({ label, options, chosen, note, onPick }: Props) {
  return (
    <section className="group" aria-label={label}>
      <h2>{label}</h2>
      <div className="segments">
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
      {note && <p className="quiet small">{note}</p>}
    </section>
  );
}
