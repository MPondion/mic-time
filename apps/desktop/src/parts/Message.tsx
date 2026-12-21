import type { Host } from "../ipc";
import type { Screen } from "../view";
import { Notice } from "./Notice";

export const capital = (s: string) => s.charAt(0).toUpperCase() + s.slice(1);

/** What is going on and what to do about it, when there is no sound. */
export function Message({ host, screen }: { host: Host; screen: Screen }) {
  const pair = (
    <button className="button main" onClick={() => void host.send("pair")}>
      Pair a phone
    </button>
  );
  const stop = (
    <button className="button" onClick={() => void host.send("disconnect")}>
      Stop looking
    </button>
  );
  switch (screen.kind) {
    case "disconnected":
      return (
        <Notice
          title="Disconnected"
          actions={
            <button
              className="button main"
              onClick={() => void host.send("connect")}
            >
              Connect
            </button>
          }
        >
          <p>Your phone's microphone is off until you connect again.</p>
        </Notice>
      );
    case "noPhone":
      return (
        <Notice title="Pair your phone" actions={pair}>
          <p>Open the app on your phone, press Start, then Pair a PC.</p>
        </Notice>
      );
    case "searching":
      return (
        <Notice title="Looking for your phone" waiting actions={stop}>
          <p>Press Start in the phone app. Both need the same Wi-Fi.</p>
        </Notice>
      );
    case "calling":
      return (
        <Notice title="Calling your phone" waiting actions={stop}>
          <p>This takes a moment.</p>
        </Notice>
      );
    case "several":
      return (
        <Notice
          title="Which phone?"
          actions={
            <>
              {screen.phones.map((p) => (
                <button
                  className="button"
                  key={p.id}
                  onClick={() => void host.send("pick_phone", { id: p.id })}
                >
                  {p.name} <span className="quiet">{p.id}</span>
                </button>
              ))}
            </>
          }
        >
          <p>More than one is nearby. Yours shows its number in the app.</p>
        </Notice>
      );
    case "pairing": {
      const answer = (matches: boolean) =>
        void host.send("answer_pairing", { matches });
      return (
        <Notice
          title="Does your phone show this code?"
          actions={
            <>
              <button className="button main" onClick={() => answer(true)}>
                It matches
              </button>
              <button className="button" onClick={() => answer(false)}>
                It doesn't
              </button>
            </>
          }
        >
          <p className="code">{screen.code}</p>
          <p className="quiet">
            This should be on {screen.phone}. Confirm it there too.
          </p>
        </Notice>
      );
    }
    case "micFailed":
      return (
        <Notice title="The phone can't open its microphone">
          <p>
            Another app may be using it. Press Stop, then Start, on the phone.
          </p>
        </Notice>
      );
    case "lost":
      return (
        <Notice title="Lost the phone" waiting actions={stop}>
          <p>Calling it again.</p>
        </Notice>
      );
    case "retrying":
      return (
        <Notice title="Trying again" waiting actions={stop}>
          <p>{capital(screen.why)}.</p>
        </Notice>
      );
    case "forgotten":
      return (
        <Notice title="Your phone no longer knows this PC" actions={pair}>
          <p>Pair again to reconnect.</p>
        </Notice>
      );
    case "failed":
      return (
        <Notice
          title="Stopped"
          actions={
            <button
              className="button main"
              onClick={() => void host.send("retry")}
            >
              Try again
            </button>
          }
        >
          <p>{capital(screen.why)}.</p>
        </Notice>
      );
    default:
      return null;
  }
}
