// Draws the tray and app icons: node apps/desktop/src-tauri/icons/draw.mjs
// Tray: four shapes, for light and dark taskbars, at 100 to 200% scaling.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const cli = join(here, "../../node_modules/@tauri-apps/cli/tauri.js");
const sizes = [16, 20, 24, 32];

const mic = (ink, solid) =>
  `<rect x="5.5" y="1.5" width="5" height="8" rx="2.5" fill="${solid ? ink : "none"}" stroke="${ink}" stroke-width="1.3"/>` +
  `<path d="M3 7.5a5 5 0 0 0 10 0M8 12.5v2" fill="none" stroke="${ink}" stroke-width="1.3" stroke-linecap="round"/>`;
// Clears the corner for the dot, or a channel for the slash.
const without = (hole, drawing) =>
  `<mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="16" height="16"><rect width="16" height="16" fill="#fff"/>${hole}</mask><g mask="url(#m)">${drawing}</g>`;
const corner = '<circle cx="12.6" cy="12.6" r="4.2" fill="#000"/><rect x="11.6" y="6" width="5" height="5" fill="#000"/>';
const svg = (inside, box = 16) =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="${box * 16}" height="${box * 16}" viewBox="0 0 ${box} ${box}">${inside}</svg>`;

const states = {
  off: (ink) => mic(ink, false),
  waiting: (ink) =>
    without(corner, mic(ink, false)) +
    `<circle cx="12.6" cy="12.6" r="2.3" fill="none" stroke="${ink}" stroke-width="1.3"/>`,
  live: (ink, red) =>
    without(corner, mic(ink, true)) + `<circle cx="12.6" cy="12.6" r="3" fill="${red}"/>`,
  muted: (ink) =>
    without('<path d="M2 2l12 12" stroke="#000" stroke-width="4"/>', mic(ink, false)) +
    `<path d="M2 2l12 12" stroke="${ink}" stroke-width="1.5" stroke-linecap="round"/>`,
};

const temp = mkdtempSync(join(tmpdir(), "mic-icons-"));
const render = (name, drawing, args) => {
  const file = join(temp, `${name}.svg`);
  writeFileSync(file, drawing);
  execFileSync(process.execPath, [cli, "icon", file, "-o", join(temp, name), ...args]);
  return join(temp, name);
};
for (const [theme, ink, red] of [["light", "#1c1c1b", "#d63a26"], ["dark", "#f2f2f2", "#f0583f"]])
  for (const [state, draw] of Object.entries(states)) {
    const out = render(`${state}-${theme}`, svg(draw(ink, red)), sizes.flatMap((s) => ["-p", `${s}`]));
    for (const f of readdirSync(out)) renameSync(join(out, f), join(here, "tray", `${state}-${theme}-${parseInt(f)}.png`));
  }
const app = svg(`<rect width="24" height="24" rx="5.5" fill="#1c1c1b"/><g transform="translate(4 4)">${mic("#eceae5", true)}</g>`, 24);
renameSync(join(render("app", app, []), "icon.ico"), join(here, "icon.ico"));
rmSync(temp, { recursive: true });
