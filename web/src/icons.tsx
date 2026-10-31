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
  close: "M6 6l12 12M18 6L6 18",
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
