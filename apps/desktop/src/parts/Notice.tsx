import type { ReactNode } from "react";

type Props = { title: string; children: ReactNode; actions?: ReactNode; waiting?: boolean };

export function Notice({ title, children, actions, waiting }: Props) {
  return (
    <section className="notice" role="status">
      {waiting && <span className="seeking" aria-hidden />}
      <h2>{title}</h2>
      {children}
      {actions && <div className="actions">{actions}</div>}
    </section>
  );
}
