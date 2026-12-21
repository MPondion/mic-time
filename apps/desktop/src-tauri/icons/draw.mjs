// Draws the tray and app icons: node apps/desktop/src-tauri/icons/draw.mjs
// Also writes the Android app icon and docs/icon.png.
// Tray: four shapes, for light and dark taskbars, at 100 to 200% scaling.
import { execFileSync } from "node:child_process";
import { mkdtempSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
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

// The app icon is the level dial, on Android's 108 grid of which 72 show.
const [plate, cream, red, unlit] = ["#1c1c1b", "#eceae5", "#f0583f", "#4d4a45"];
const at = (r, deg) => {
  const a = (deg * Math.PI) / 180;
  return `${(54 + r * Math.cos(a)).toFixed(2)},${(54 + r * Math.sin(a)).toFixed(2)}`;
};
// A path is { d, color, and width for a line or none for a filled shape }.
const dial = (count, lit, r, width, gap) =>
  Array.from({ length: count }, (_, i) => {
    const step = 270 / count;
    const from = 135 + i * step;
    return {
      d: `M${at(r, from + gap / 2)}A${r},${r} 0 0,1 ${at(r, from + step - gap / 2)}`,
      color: i < lit ? red : unlit,
      width,
    };
  });
const pill = (x, y, w, h) =>
  `M${x},${y + w / 2}a${w / 2},${w / 2} 0 0,1 ${w},0v${h - w}a${w / 2},${w / 2} 0 0,1 ${-w},0z`;
const full = [
  ...dial(15, 11, 28, 7.5, 5),
  { d: pill(47, 37, 14, 22), color: cream },
  { d: "M41.5,52a12.5,12.5 0 0,0 25,0M54,64.5v6", color: cream, width: 4, round: true },
];
// The taskbar's sizes have room for fewer, thicker parts.
const small = [...dial(7, 5, 28, 9.5, 11), { d: pill(44.5, 37, 19, 33), color: cream }];
const paths = (parts) =>
  parts
    .map((p) =>
      p.width
        ? `<path d="${p.d}" fill="none" stroke="${p.color}" stroke-width="${p.width}"${p.round ? ' stroke-linecap="round"' : ""}/>`
        : `<path d="${p.d}" fill="${p.color}"/>`,
    )
    .join("");
// The rim keeps the dark plate visible on a dark taskbar.
const app = (parts, rim) =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="18 18 72 72"><rect x="${18 + rim / 2}" y="${18 + rim / 2}" width="${72 - rim}" height="${72 - rim}" rx="16" fill="${plate}" stroke="#6b675f" stroke-width="${rim}"/>${paths(parts)}</svg>`;
// Tauri shows the first picture in the file on the window, so 32 comes first.
const pictures = [32, 16, 20, 24, 40, 48, 64, 256].map((size) => {
  const out = render(`app-${size}`, app(size <= 24 ? small : full, size <= 24 ? 4 : 2), ["-p", `${size}`]);
  return { size, png: readFileSync(join(out, readdirSync(out)[0])) };
});
const head = Buffer.alloc(6 + 16 * pictures.length);
head.writeUInt16LE(1, 2);
head.writeUInt16LE(pictures.length, 4);
let offset = head.length;
pictures.forEach(({ size, png }, i) => {
  const e = 6 + 16 * i;
  head.writeUInt8(size % 256, e);
  head.writeUInt8(size % 256, e + 1);
  head.writeUInt16LE(1, e + 4);
  head.writeUInt16LE(32, e + 6);
  head.writeUInt32LE(png.length, e + 8);
  head.writeUInt32LE(offset, e + 12);
  offset += png.length;
});
writeFileSync(join(here, "icon.ico"), Buffer.concat([head, ...pictures.map((p) => p.png)]));
writeFileSync(join(here, "../../../../docs/icon.png"), pictures.find((p) => p.size === 256).png);

const res = join(here, "../../../android/app/src/main/res");
const vector = (parts) =>
  `<!-- Drawn by apps/desktop/src-tauri/icons/draw.mjs -->
<vector xmlns:android="http://schemas.android.com/apk/res/android"
    android:width="108dp" android:height="108dp"
    android:viewportWidth="108" android:viewportHeight="108">
${parts
  .map((p) =>
    p.width
      ? `    <path android:pathData="${p.d}" android:strokeColor="${p.color}" android:strokeWidth="${p.width}"${p.round ? ' android:strokeLineCap="round"' : ""} />`
      : `    <path android:pathData="${p.d}" android:fillColor="${p.color}" />`,
  )
  .join("\n")}
</vector>
`;
writeFileSync(join(res, "drawable/ic_launcher_front.xml"), vector(full));
// One colour for Android's themed icons: the lit part of the dial and the mic.
writeFileSync(join(res, "drawable/ic_launcher_mono.xml"), vector(full.filter((p) => p.color !== unlit)));
mkdirSync(join(res, "mipmap-anydpi"), { recursive: true });
writeFileSync(
  join(res, "mipmap-anydpi/ic_launcher.xml"),
  `<!-- Drawn by apps/desktop/src-tauri/icons/draw.mjs -->
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@color/ic_launcher_plate" />
    <foreground android:drawable="@drawable/ic_launcher_front" />
    <monochrome android:drawable="@drawable/ic_launcher_mono" />
</adaptive-icon>
`,
);
writeFileSync(
  join(res, "values/ic_launcher.xml"),
  `<resources>\n    <color name="ic_launcher_plate">${plate}</color>\n</resources>\n`,
);
rmSync(temp, { recursive: true });
