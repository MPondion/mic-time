import { useCallback, useEffect, useState } from "react";
import type { Host } from "../ipc";
import { maker, type Output, shortName } from "../view";
import { Notice } from "./Notice";

type Props = {
  host: Host;
  missing: string | null;
  /** Set when an output is already in use and can be kept. */
  onCancel?: () => void;
  onChosen?: () => void;
};

export function OutputPicker({ host, missing, onCancel, onChosen }: Props) {
  const [devices, setDevices] = useState<Output[] | null>(null);
  const [asking, setAsking] = useState<Output | null>(null);
  const [problem, setProblem] = useState("");

  const look = useCallback(
    () =>
      host.send("outputs").then(setDevices, (e) => {
        setDevices([]);
        setProblem(String(e));
      }),
    [host],
  );
  useEffect(() => void look(), [look]);

  const choose = (device: Output, allowSpeakers: boolean) =>
    host.send("choose_output", { id: device.id, allowSpeakers }).then(
      () => onChosen?.(),
      (e) => {
        setAsking(null);
        setProblem(String(e));
        void look();
      },
    );

  if (asking)
    return (
      <Notice
        title="Play your voice out loud?"
        actions={
          <>
            <button className="button main" onClick={() => setAsking(null)}>
              Cancel
            </button>
            <button
              className="button"
              onClick={() => void choose(asking, true)}
            >
              Use it anyway
            </button>
          </>
        }
      >
        <p>
          {asking.name} is not a virtual cable. You would hear yourself, and
          other apps would not hear you.
        </p>
      </Notice>
    );

  // Until the list is in, expect a cable: that is the usual case.
  const cable = devices?.some((d) => d.isVirtual) ?? true;
  const title = missing
    ? "Your output is gone"
    : cable
      ? "Where should your mic go?"
      : "No virtual cable found";

  return (
    <>
      <Notice title={title}>
        {missing && (
          <p>{shortName(missing)} is no longer on this PC. Pick another.</p>
        )}
        {!missing && cable && (
          <p>
            Pick a virtual cable. Your calls app then listens to its other end.
          </p>
        )}
        {!cable && (
          <p>
            Mic Time plays your voice into a virtual audio device so other apps
            can hear it. Install one, then press Look again.
          </p>
        )}
      </Notice>
      {problem && (
        <p className="error" role="alert">
          {problem}
        </p>
      )}
      <ul className="devices" aria-label="Playback devices">
        {devices?.map((d) => (
          <li key={d.id}>
            <button
              onClick={() =>
                d.isVirtual ? void choose(d, false) : setAsking(d)
              }
            >
              <strong>{shortName(d.name)}</strong>
              <span className="quiet small">
                {d.isVirtual ? "Virtual cable" : maker(d.name)}
              </span>
            </button>
          </li>
        ))}
      </ul>
      <div className="actions">
        <button
          className="button"
          onClick={() => {
            setProblem("");
            if (missing) void host.send("retry");
            void look();
          }}
        >
          Look again
        </button>
        {onCancel && (
          <button className="button" onClick={onCancel}>
            Keep the current one
          </button>
        )}
      </div>
    </>
  );
}
