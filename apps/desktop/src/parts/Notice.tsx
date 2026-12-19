import type { ReactNode } from "react";

type Props = { title: string; children: ReactNode; actions?: ReactNode };

export function Notice({ title, children, actions }: Props) {
  return (
    <section className="notice" role="status">
      <h2>{title}</h2>
      {children}
      {actions && <div className="actions">{actions}</div>}
    </section>
  );
}
