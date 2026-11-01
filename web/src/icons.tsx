const PATHS: Record<string, string> = {
  back: "M15 18l-6-6 6-6",
  list: "M4 6h16M4 12h16M4 18h10",
  tune: "M4 7h10M18 7h2M4 17h4M12 17h8M14 4v6M8 14v6",
  play: "M7 4.5v15l13-7.5z",
  pause: "M7 4h3.5v16H7zM13.5 4H17v16h-3.5z",
  prev: "M18 6L9 12l9 6zM6 6v12",
  next: "M6 6l9 6-9 6zM18 6v12",
  "skip-back": "M11 6l-7 6 7 6zM20 6l-7 6 7 6z",
  "skip-forward": "M13 6l7 6-7 6zM4 6l7 6-7 6z",
  moon: "M20 14.5A8 8 0 019.5 4a8 8 0 1010.5 10.5z",
  note: "M5 4h10l4 4v12H5zM14 4v5h5M8 13h8M8 17h5",
  copy: "M9 9h11v11H9zM5 15V4h11",
  translate: "M4 5h9M8.5 3v2M6 5c.5 3 3 6 6 7M11 5c-.5 3-3 6-6.5 7.5M13 21l4-9 4 9M14.5 18h5",
  gear: "M12 15a3 3 0 100-6 3 3 0 000 6zM19.4 15a1.7 1.7 0 00.3 1.8l.1.1a2 2 0 11-2.8 2.8l-.1-.1a1.7 1.7 0 00-1.8-.3 1.7 1.7 0 00-1 1.5V21a2 2 0 11-4 0v-.1a1.7 1.7 0 00-1.1-1.5 1.7 1.7 0 00-1.8.3l-.1.1a2 2 0 11-2.8-2.8l.1-.1a1.7 1.7 0 00.3-1.8 1.7 1.7 0 00-1.5-1H3a2 2 0 110-4h.1a1.7 1.7 0 001.5-1.1 1.7 1.7 0 00-.3-1.8l-.1-.1a2 2 0 112.8-2.8l.1.1a1.7 1.7 0 001.8.3H9a1.7 1.7 0 001-1.5V3a2 2 0 114 0v.1a1.7 1.7 0 001 1.5 1.7 1.7 0 001.8-.3l.1-.1a2 2 0 112.8 2.8l-.1.1a1.7 1.7 0 00-.3 1.8V9a1.7 1.7 0 001.5 1H21a2 2 0 110 4h-.1a1.7 1.7 0 00-1.5 1z",
  info: "M12 22a10 10 0 100-20 10 10 0 000 20zM12 16v-4M12 8h.01",
  book: "M4 5a2 2 0 012-2h13v16H6a2 2 0 00-2 2zM4 19V5M8 7h7",
  close: "M6 6l12 12M18 6L6 18",
  check: "M5 12.5l4.5 4.5L19 7.5",
  chevron: "M9 6l6 6-6 6",
  target: "M12 3v3M12 18v3M3 12h3M18 12h3M12 8a4 4 0 100 8 4 4 0 000-8z",
};

const FILLED = new Set(["play", "pause", "prev", "next", "skip-back", "skip-forward"]);

export function Icon({ name }: { name: string }) {
  const filled = FILLED.has(name);
  return (
    <svg
      width="20"
      height="20"
      viewBox="0 0 24 24"
      fill={filled ? "currentColor" : "none"}
      stroke="currentColor"
      strokeWidth={filled ? 0 : 2}
      strokeLinecap="round"
      strokeLinejoin="round"
      aria-hidden="true"
    >
      <path d={PATHS[name]} />
      {filled && (name === "prev" || name === "next") && (
        <path d={name === "prev" ? "M6 6v12" : "M18 6v12"} stroke="currentColor" strokeWidth={2} />
      )}
    </svg>
  );
}
