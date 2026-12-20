import { useEffect, useRef } from "react";
import type { Host } from "../ipc";
import { over, time } from "../motion";
import { Mic } from "./icons";

const SEGMENTS = 30;

/** Segments to light for a peak of 0 to 1: -60 dB is none, 0 dB is all. */
export function segments(level: number) {
  if (level <= 0.001) return 0;
  const db = 20 * Math.log10(level);
  return Math.max(0, Math.min(SEGMENTS, Math.round((1 + db / 60) * SEGMENTS)));
}

type Props = { host: Host; live: boolean; muted: boolean; hint: string };

export function Dial({ host, live, muted, hint }: Props) {
  const ring = useRef<HTMLDivElement>(null);
  const shown = useRef(0);

  // Straight to the element: twenty React renders a second would cost more
  // than the drawing.
  useEffect(() => {
    const draw = (n: number) => {
      if (n === shown.current) return;
      shown.current = n;
      ring.current?.style.setProperty("--level", `${n * 9}deg`);
    };
    if (!live) {
      const from = shown.current;
      return over(time(180), (part) => draw(Math.round(from * (1 - part))));
    }
    // Going live, the dial sweeps up to the voice, never past it.
    let [cap, heard] = [SEGMENTS, 0];
    const settle = over(time(350), (part) => {
      cap = Math.round(SEGMENTS * part);
      draw(Math.min(heard, cap));
    });
    const stop = host.onLevel((level) => {
      // Up at once, down a few segments at a time, so it can be read.
      // Silence is said only once, so it has to empty the dial by itself.
      heard = level > 0 ? Math.max(segments(level), shown.current - 3) : 0;
      draw(Math.min(heard, cap));
    });
    return () => {
      stop();
      settle();
    };
  }, [host, live]);

  return (
    <div className="dial">
      <div ref={ring} className={live ? "ring" : "ring off"}>
        <button
          aria-label={muted ? "Unmute" : "Mute"}
          onClick={() => void host.send("set_muted", { muted: !muted })}
        >
          <Mic slashed={!live} />
        </button>
      </div>
      <p className="quiet">{hint}</p>
    </div>
  );
}
