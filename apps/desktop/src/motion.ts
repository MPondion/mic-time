// How fast things move. One number scales every animation: 0 is none.

import { flushSync } from "react-dom";

const speeds = { off: 0, fast: 0.5, normal: 1, slow: 1.5 };
export type Motion = keyof typeof speeds;
const KEY = "animations";
const EASE = "cubic-bezier(0.2, 0, 0, 1)";

const stillness = () =>
  typeof matchMedia === "function" &&
  matchMedia("(prefers-reduced-motion: reduce)").matches;

/** The person's choice. Until there is one, Windows' own setting decides. */
export function motion(): Motion {
  const saved = localStorage.getItem(KEY);
  if (saved && Object.hasOwn(speeds, saved)) return saved as Motion;
  return stillness() ? "off" : "normal";
}

const apply = () =>
  document.documentElement.style.setProperty("--speed", `${speeds[motion()]}`);

export function setMotion(to: Motion) {
  localStorage.setItem(KEY, to);
  apply();
}

/** Milliseconds at the chosen speed. 0 where nothing can move. */
export const time = (ms: number) =>
  typeof Element.prototype.animate === "function" ? ms * speeds[motion()] : 0;

/** Calls `step` with 0 to 1 over the time, then stops asking for frames. */
export function over(ms: number, step: (part: number) => void) {
  const start = performance.now();
  let frame = 0;
  const tick = () => {
    const part = ms ? Math.min(1, (performance.now() - start) / ms) : 1;
    step(part);
    if (part < 1) frame = requestAnimationFrame(tick);
  };
  tick();
  return () => cancelAnimationFrame(frame);
}

/** How long the first opening shows the mark before the panel. */
export const HELLO = 540;

/** The panel rises from the tray below it, one part just after the other. */
export function arrive(panel: HTMLElement, after = 0) {
  apply();
  delete panel.dataset.away;
  const duration = time(220);
  if (!duration) return;
  panel
    .querySelectorAll(".head, .scene > *, .page > :not(.scene)")
    .forEach((part, i) =>
      part.animate(
        [
          { opacity: 0, transform: "translateY(14px)" },
          { opacity: 1, transform: "none" },
        ],
        {
          duration,
          delay: time(after + Math.min(i, 7) * 30),
          easing: EASE,
          fill: "backwards",
        },
      ),
    );
}

/**
 * Opens or closes Fine-tune. The window cannot be resized smoothly, so it is
 * resized once, before opening or after closing. Inside it, everything
 * glides between where it is and where it will be, measured from the bottom,
 * because that is the edge of the window that stays put.
 */
export async function fold(
  panel: HTMLElement,
  open: boolean,
  set: (open: boolean) => void,
  fit: (height: number) => void,
) {
  const commit = (to: boolean) => flushSync(() => set(to));
  const duration = time(200);
  if (!duration) return commit(open);

  const parts = [
    ...panel.querySelectorAll<HTMLElement>(
      ".head, .ring, .dial > p, .facts, .group, .fold",
    ),
  ];
  const measure = () => {
    const floor = panel.getBoundingClientRect().bottom;
    return parts.map((e) => {
      const r = e.getBoundingClientRect();
      return { x: r.left, up: floor - r.top, width: r.width, height: r.height };
    });
  };
  const before = measure();
  const low = panel.offsetHeight;
  commit(open);
  const after = measure();
  const high = panel.offsetHeight;
  // Nothing has been drawn yet: go back, and start from what is on screen.
  commit(!open);
  if (open) {
    // The window first. Until it has grown, the open layout does not fit, and
    // would be drawn in the wrong place. A full screen never gets there.
    fit(Math.ceil(high));
    for (let i = 0; i < 8; i++) {
      if (panel.getBoundingClientRect().top >= high - low - 1) break;
      await new Promise((r) => requestAnimationFrame(r));
    }
    commit(true);
  }
  const [tall, short] = open ? [after, before] : [before, after];

  const running: Animation[] = [];
  const move = (e: Element, folded: Keyframe, unfolded: Keyframe) =>
    running.push(
      e.animate(open ? [folded, unfolded] : [unfolded, folded], {
        duration,
        easing: EASE,
        fill: "both",
      }),
    );
  parts.forEach((e, i) => {
    const [t, s] = [tall[i]!, short[i]!];
    const ring = e.classList.contains("ring");
    const scale = ring ? s.width / t.width : 1;
    e.style.transformOrigin = "0 0";
    const folded: Keyframe = {
      transform: `translate(${ring ? s.x - t.x : 0}px, ${t.up - s.up}px) scale(${scale})`,
    };
    const unfolded: Keyframe = { transform: "none" };
    if (e.classList.contains("fold")) {
      folded.clipPath = `inset(0 0 ${t.height - s.height}px 0)`;
      unfolded.clipPath = "inset(0)";
      const arrow = e.querySelector("button > svg");
      if (arrow)
        move(arrow, { transform: "none" }, { transform: "rotate(180deg)" });
    }
    move(e, folded, unfolded);
    // The microphone keeps its size while the ring around it changes.
    const mic = ring && e.querySelector("svg");
    if (mic)
      move(mic, { transform: `scale(${1 / scale})` }, { transform: "none" });
  });
  await Promise.allSettled(running.map((a) => a.finished));
  if (!open) commit(false);
  running.forEach((a) => a.cancel());
  parts.forEach((e) => (e.style.transformOrigin = ""));
}
