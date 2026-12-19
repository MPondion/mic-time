import { useId } from "react";

type Props = { label: string; on: boolean; onChange: (on: boolean) => void };

export function Switch({ label, on, onChange }: Props) {
  const id = useId();
  return (
    <div className="row">
      <span id={id}>{label}</span>
      <button
        className="switch"
        role="switch"
        aria-checked={on}
        aria-labelledby={id}
        onClick={() => onChange(!on)}
      />
    </div>
  );
}
