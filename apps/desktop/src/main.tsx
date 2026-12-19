import "@fontsource-variable/hanken-grotesk";
import { createRoot } from "react-dom/client";
import { App } from "./App";
import { type Host, tauri } from "./ipc";
import "./style.css";

async function host(): Promise<Host> {
  const mock = new URLSearchParams(location.search).get("mock");
  // Left out of release builds.
  if (import.meta.env.DEV && mock) return (await import("./mock")).mockHost(mock);
  return tauri;
}

if (!import.meta.env.DEV)
  addEventListener("contextmenu", (e) => e.preventDefault());

void host().then((h) =>
  createRoot(document.getElementById("root")!).render(<App host={h} />),
);
