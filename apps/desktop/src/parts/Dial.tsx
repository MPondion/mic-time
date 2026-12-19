import { useEffect, useRef } from "react";
import type { Host } from "../ipc";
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

  // Straight to the element: twenty React renders a second would cost more
  // than the drawing.
  useEffect(() => {
    if (!live) return;
    let shown = 0;
    const draw = (n: number) => {
      if (n === shown) return;
      shown = n;
      ring.current?.style.setProperty("--level", `${n * 9}deg`);
    };
    const stop = host.onLevel((level) => {
      // Up at once, down a few segments at a time, so it can be read.
      // Silence is said only once, so it has to empty the dial by itself.
      draw(level > 0 ? Math.max(segments(level), shown - 3) : 0);
    });
    return () => {
      stop();
      draw(0);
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
