import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Host } from "./ipc";
import { arrive, HELLO, time } from "./motion";
import { Choice } from "./parts/Choice";
import { Dial } from "./parts/Dial";
import { FineTune } from "./parts/FineTune";
import { Hotkeys } from "./parts/Hotkeys";
import { Back, Close, Mic, Sliders } from "./parts/icons";
import { capital, Message } from "./parts/Message";
import { OutputPicker } from "./parts/OutputPicker";
import { Settings } from "./parts/Settings";
import { type Screen, shortName, type View } from "./view";

const notes: Record<string, string> = {
  calls: "Clear voice, steady background removed. The default.",
  gaming: "Stronger cleanup for keyboards and fans.",
  recording: "Lighter touch, no automatic level.",
  raw: "Nothing changed. Echo removal stays on.",
};

const words: Record<Screen["kind"], string> = {
  chooseOutput: "Not set up",
  noPhone: "Not paired",
  disconnected: "Off",
  searching: "Looking",
  several: "Looking",
  calling: "Calling",
  pairing: "Pairing",
  live: "Live",
  phoneMuted: "Muted",
  micFailed: "No sound",
  lost: "Lost",
  retrying: "Waiting",
  forgotten: "Not paired",
  failed: "Stopped",
};

function Controls({ host, view }: { host: Host; view: View }) {
  const onPhone = view.screen.kind === "phoneMuted";
  const live = view.screen.kind === "live" && !view.muted;
  const hint = onPhone
    ? "Muted on the phone. Unmute in the phone app."
    : view.muted
      ? "Muted. Click to go live again"
      : "Click to mute";
  return (
    <>
      <Dial host={host} live={live} muted={view.muted} hint={hint} />
      <dl className="facts">
        <div>
          <dt>Delay</dt>
          <dd>{view.delayMs === null ? "..." : `${view.delayMs} ms`}</dd>
        </div>
        <div>
          <dt>Quality</dt>
          <dd>{capital(view.quality)}</dd>
        </div>
      </dl>
      <Choice
        label="Sound"
        options={[
          ["calls", "Calls"],
          ["gaming", "Gaming"],
          ["recording", "Record"],
          ["raw", "Raw"],
        ]}
        chosen={view.preset}
        note={notes[view.preset ?? ""] ?? "Your own settings."}
        onPick={(name) => void host.send("set_preset", { name })}
      />
      <FineTune host={host} effects={view.effects} />
    </>
  );
}

function PhoneRow({ host, name }: { host: Host; name: string }) {
  return (
    <section className="section">
      <div className="row">
        <span>
          <span className="quiet">Microphone </span>
          <strong>{name}</strong>
        </span>
        <button className="link" onClick={() => void host.send("disconnect")}>
          Disconnect
        </button>
      </div>
    </section>
  );
}

function PlayingInto({ view, onChange }: { view: View; onChange: () => void }) {
  if (!view.output) return null;
  const name = shortName(view.output.name);
  return (
    <section className="section group">
      <div className="row">
        <span>
          <span className="quiet">Playing into </span>
          <strong>{name}</strong>
        </span>
        <button
          className="link"
          aria-label="Change where it plays"
          onClick={onChange}
        >
          Change
        </button>
      </div>
      {view.output.isVirtual ? (
        <p>
          In Discord or WhatsApp, choose{" "}
          <strong>{view.listenTo ?? `the other end of ${name}`}</strong> as
          your microphone.
        </p>
      ) : (
        <p>This is not a virtual cable, so other apps can't hear you.</p>
      )}
    </section>
  );
}

export function App({ host }: { host: Host }) {
  const [view, setView] = useState<View | null>(null);
  const [page, setPage] = useState<
    "main" | "settings" | "output" | "hotkeys"
  >("main");
  const [hello, setHello] = useState(() => time(1) > 0);
  const panel = useRef<HTMLElement>(null);

  useEffect(() => {
    const stop = host.onView(setView);
    void host.send("view").then((v) => setView((newer) => newer ?? v));
    return stop;
  }, [host]);

  const kind = view?.screen.kind;
  const popup = view?.window === "popup";
  // These two need an answer, whatever was open.
  const urgent = kind === "pairing" || kind === "chooseOutput";
  useEffect(() => {
    if (urgent) setPage("main");
  }, [urgent]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") void host.send("hide");
    };
    // An ordinary window does not vanish on Escape.
    if (!popup) return;
    addEventListener("keydown", onKey);
    return () => removeEventListener("keydown", onKey);
  }, [host, popup]);

  // The window is as tall as the panel. An observer alone is not enough: it
  // sleeps while the window is hidden, and the window waits for this to show.
  const ready = view !== null;
  useLayoutEffect(() => {
    const el = panel.current;
    if (!el) return;
    let told = 0;
    const tell = () => {
      const height = Math.ceil(el.offsetHeight);
      if (height !== told) void host.send("fit", { height });
      told = height;
    };
    // The window opens on the first word of its height. Say it when there is a
    // picture to show, or soon anyway if Windows draws nothing while hidden.
    const watch =
      typeof ResizeObserver === "undefined" ? null : new ResizeObserver(tell);
    const begin = () => {
      paint?.disconnect();
      clearTimeout(late);
      tell();
      watch?.observe(el);
    };
    const paint =
      typeof PerformanceObserver === "undefined"
        ? null
        : new PerformanceObserver(begin);
    paint?.observe({ type: "paint", buffered: true });
    const late = setTimeout(begin, 900);
    return () => {
      paint?.disconnect();
      clearTimeout(late);
      watch?.disconnect();
    };
  }, [host, ready]);

  useLayoutEffect(() => {
    if (!ready) return;
    const el = panel.current!;
    const seen = () => {
      // Emptied while hidden, so the old picture does not flash on opening.
      if (document.hidden) el.dataset.away = "";
      else arrive(el);
    };
    arrive(el, HELLO);
    document.addEventListener("visibilitychange", seen);
    return () => document.removeEventListener("visibilitychange", seen);
  }, [ready]);

  if (!view) return null;
  const { screen } = view;
  const live = screen.kind === "live" && !view.muted;
  const connected =
    ["live", "phoneMuted", "micFailed"].includes(screen.kind);
  const shown = urgent ? "main" : page;
  const titles = {
    main: "Mic Time",
    settings: "Settings",
    output: "Mic Time",
    hotkeys: "Hotkeys",
  };
  // The bar at the top moves the window. A popup has its place by the tray.
  const grip = popup ? {} : { "data-tauri-drag-region": true };
  // A new key is a new screen, which fades in. Muting on the phone is not one.
  const scene = screen.kind === "phoneMuted" ? "live" : screen.kind;

  return (
    <main className="panel" ref={panel}>
      {hello && (
        <div
          className="hello"
          aria-hidden
          onAnimationEnd={(e) =>
            e.animationName === "leave" && setHello(false)
          }
        >
          <Mic slashed={false} />
        </div>
      )}
      <header className="head" {...grip}>
        <div className="who" {...grip}>
          <h1 {...grip}>{titles[shown]}</h1>
          <p className="quiet" {...grip}>
            {view.phone && connected
              ? `${view.phone} on Wi-Fi, encrypted`
              : "No phone connected"}
          </p>
        </div>
        <span className={live ? "pill on" : "pill"}>
          {screen.kind === "live" && view.muted ? "Muted" : words[screen.kind]}
        </span>
        {!urgent && (
          <button
            className="icon-button"
            aria-label={shown === "main" ? "Settings" : "Back"}
            onClick={() =>
              setPage(
                shown === "main" || shown === "hotkeys" ? "settings" : "main",
              )
            }
          >
            {shown === "main" ? <Sliders /> : <Back />}
          </button>
        )}
        {!popup && (
          <button
            className="icon-button"
            aria-label="Close, keep running"
            title="Close. The sound keeps going."
            onClick={() => void host.send("hide")}
          >
            <Close />
          </button>
        )}
      </header>

      <div key={shown} className={shown === "main" ? "page back" : "page"}>
      {shown === "settings" && (
        <Settings
          host={host}
          view={view}
          onHotkeys={() => setPage("hotkeys")}
          onPair={() => {
            setPage("main");
            void host.send("pair");
          }}
        />
      )}
      {shown === "hotkeys" && (
        <Hotkeys host={host} hotkeys={view.hotkeys} />
      )}
      {shown === "output" && (
        <OutputPicker
          host={host}
          missing={null}
          onCancel={() => setPage("main")}
          onChosen={() => setPage("main")}
        />
      )}
      {shown === "main" && (
        <>
          <div key={scene} className="scene">
          {screen.kind === "chooseOutput" ? (
            <OutputPicker
              key={screen.missing}
              host={host}
              missing={screen.missing}
            />
          ) : screen.kind === "live" || screen.kind === "phoneMuted" ? (
            <Controls host={host} view={view} />
          ) : (
            <Message host={host} screen={screen} />
          )}
          </div>
          {connected && view.phone && (
            <PhoneRow host={host} name={view.phone} />
          )}
          {screen.kind !== "pairing" && (
            <PlayingInto view={view} onChange={() => setPage("output")} />
          )}
        </>
      )}
      </div>
    </main>
  );
}
