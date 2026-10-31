import { StrictMode, useEffect, useState } from "react";
import { createRoot } from "react-dom/client";
import { Library } from "./Library";
import { Player } from "./Player";
import "./styles.css";

/** `#/` is the library, `#/book/<id>` the player. */
function parseRoute(): number | null {
  const m = /^#\/book\/(\d+)/.exec(window.location.hash);
  return m ? Number(m[1]) : null;
}

function App() {
  const [bookId, setBookId] = useState(parseRoute);

  useEffect(() => {
    const onHash = () => setBookId(parseRoute());
    window.addEventListener("hashchange", onHash);
    return () => window.removeEventListener("hashchange", onHash);
  }, []);

  return bookId === null ? (
    <Library onOpen={(id) => (window.location.hash = `#/book/${id}`)} />
  ) : (
    <Player key={bookId} bookId={bookId} onBack={() => (window.location.hash = "#/")} />
  );
}

createRoot(document.getElementById("root")!).render(
  <StrictMode>
    <App />
  </StrictMode>,
);
