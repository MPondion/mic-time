const line = {
  fill: "none",
  stroke: "currentColor",
  strokeLinecap: "round",
  strokeLinejoin: "round",
  viewBox: "0 0 24 24",
  "aria-hidden": true,
} as const;

export const Mic = ({ slashed }: { slashed: boolean }) => (
  <svg {...line} width="40" height="40" strokeWidth="1.6">
    <rect x="9" y="3" width="6" height="11" rx="3" pathLength="1" />
    <path d="M5 11a7 7 0 0 0 14 0" pathLength="1" />
    <path d="M12 18v3" pathLength="1" />
    <path className={slashed ? "slash" : "slash none"} d="M4 4l16 16" pathLength="1" />
  </svg>
);

export const Chevron = () => (
  <svg {...line} width="18" height="18" strokeWidth="1.8">
    <path d="M6 9l6 6 6-6" />
  </svg>
);

export const Sliders = () => (
  <svg {...line} width="18" height="18" strokeWidth="1.8">
    <path d="M4 8h9M19 8h1M4 16h1M11 16h9" />
    <circle cx="16" cy="8" r="2.5" />
    <circle cx="8" cy="16" r="2.5" />
  </svg>
);

export const Back = () => (
  <svg {...line} width="18" height="18" strokeWidth="1.8">
    <path d="M15 6l-6 6 6 6" />
  </svg>
);

export const Close = () => (
  <svg {...line} width="18" height="18" strokeWidth="1.8">
    <path d="M6 6l12 12M18 6L6 18" />
  </svg>
);
