import { type ReactNode, useEffect, useRef } from "react";
import { time } from "../motion";

type Props = {
  title: string;
  children: ReactNode;
  actions?: ReactNode;
  waiting?: boolean;
};

/**
 * Turns one segment at a time. A CSS animation would redraw at the screen's
 * full rate for as long as the phone is away: 10% of a core, measured.
 */
function Seeking() {
  const ring = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const every = time(200);
    if (!every) return;
    let at = 0;
    const timer = setInterval(() => {
      at = (at + 1) % 12;
      ring.current?.style.setProperty("transform", `rotate(${at * 30}deg)`);
    }, every);
    return () => clearInterval(timer);
  }, []);
  return <span ref={ring} className="seeking" aria-hidden />;
}

export function Notice({ title, children, actions, waiting }: Props) {
  return (
    <section className="notice" role="status">
      {waiting && <Seeking />}
      <h2>{title}</h2>
      {children}
      {actions && <div className="actions">{actions}</div>}
    </section>
  );
}
