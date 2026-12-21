import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Profiler } from "react";
import { afterEach, expect, test, vi } from "vitest";
import { App } from "./App";
import type { Host } from "./ipc";
import { mockHost } from "./mock";
import { motion, setMotion } from "./motion";
import { segments } from "./parts/Dial";
import { pressed } from "./parts/Hotkeys";
import { breaks } from "./parts/Settings";

afterEach(cleanup);

function show(name: string) {
  const host = mockHost(name);
  const send = vi.spyOn(host, "send");
  render(<App host={host} />);
  return send;
}

const button = (name: string | RegExp) => screen.findByRole("button", { name });

test.each([
  ["chooseOutput", "Where should your mic go?"],
  ["noCable", "No virtual cable found"],
  ["missing", "Your output is gone"],
  ["noPhone", "Pair your phone"],
  ["disconnected", "Disconnected"],
  ["searching", "Looking for your phone"],
  ["several", "Which phone?"],
  ["calling", "Calling your phone"],
  ["pairing", "Does your phone show this code?"],
  ["micFailed", "The phone can't open its microphone"],
  ["lost", "Lost the phone"],
  ["retrying", "Trying again"],
  ["forgotten", "Your phone no longer knows this PC"],
  ["failed", "Stopped"],
])("%s says what is going on", async (name, title) => {
  show(name);
  expect(await screen.findByRole("heading", { name: title })).toBeTruthy();
});

test.each([
  ["It matches", true],
  ["It doesn't", false],
])("pairing: '%s' answers %s", async (label, matches) => {
  const send = show("pairing");
  expect(await screen.findByText("418 203")).toBeTruthy();
  await userEvent.click(await button(label));
  expect(send).toHaveBeenCalledWith("answer_pairing", { matches });
});

test("the big button mutes and unmutes", async () => {
  const send = show("live");
  await userEvent.click(await button("Mute"));
  expect(send).toHaveBeenCalledWith("set_muted", { muted: true });
  await userEvent.click(await button("Unmute"));
  expect(send).toHaveBeenCalledWith("set_muted", { muted: false });
});

test("a preset is marked until something is fine-tuned", async () => {
  const send = show("live");
  expect((await button("Calls")).getAttribute("aria-pressed")).toBe("true");
  await userEvent.click(await button("Fine-tune"));
  await userEvent.click(screen.getByRole("switch", { name: /echo/ }));
  expect(send).toHaveBeenCalledWith("set_effect", {
    name: "echo",
    value: "off",
  });
  expect(screen.queryByRole("button", { pressed: true })).toBeNull();
  expect(screen.getByText("Your own settings.")).toBeTruthy();
});

test("raw turns the sliders off, not the echo switch", async () => {
  show("live");
  await userEvent.click(await button("Raw"));
  await userEvent.click(await button("Fine-tune"));
  for (const s of screen.getAllByRole("slider"))
    expect((s as HTMLInputElement).disabled).toBe(true);
  expect((screen.getByRole("switch") as HTMLButtonElement).disabled).toBe(
    false,
  );
});

test("devices with the same short name can be told apart", async () => {
  show("chooseOutput");
  expect((await button(/Realtek/)).textContent).toContain("Speakers");
});

test("a lost phone is not called connected", async () => {
  show("lost");
  await screen.findByText("Lost the phone");
  expect(screen.queryByText(/encrypted/)).toBeNull();
});

test("real speakers need a second yes", async () => {
  const send = show("chooseOutput");
  await userEvent.click(await button(/^Speakers/));
  expect(send).not.toHaveBeenCalledWith("choose_output", expect.anything());
  await userEvent.click(await button("Use it anyway"));
  expect(send).toHaveBeenCalledWith("choose_output", {
    id: "speakers",
    allowSpeakers: true,
  });
});

test("forgetting a phone needs a second yes", async () => {
  const send = show("live");
  await userEvent.click(await button("Settings"));
  await userEvent.click(await button("Forget Galaxy A54"));
  expect(send).not.toHaveBeenCalledWith("forget", expect.anything());
  await userEvent.click(await button("Yes, forget it"));
  expect(send).toHaveBeenCalledWith("forget", { id: "3F-A0-12-9C" });
});

test("a pairing code replaces whatever page was open", async () => {
  const host = mockHost("live");
  render(<App host={host} />);
  await userEvent.click(await button("Settings"));
  await act(async () => void (await host.send("pair")));
  expect(await screen.findByText("418 203")).toBeTruthy();
});

test("the level moves the dial without React rendering", async () => {
  let level: (n: number) => void = () => {};
  const host: Host = {
    ...mockHost("live"),
    onLevel: (cb) => {
      level = cb;
      return () => {};
    },
  };
  let renders = 0;
  const { container } = render(
    <Profiler id="app" onRender={() => renders++}>
      <App host={host} />
    </Profiler>,
  );
  const ring = await waitFor(() => {
    const el = container.querySelector<HTMLElement>(".ring");
    expect(el).toBeTruthy();
    return el!;
  });
  const before = renders;
  for (let i = 0; i < 200; i++) level(((i % 10) + 1) / 10);
  expect(ring.style.getPropertyValue("--level")).toBe("270deg");
  expect(renders).toBe(before);
});

test("the dial empties when silence is said once", async () => {
  let level: (n: number) => void = () => {};
  const host: Host = {
    ...mockHost("live"),
    onLevel: (cb) => {
      level = cb;
      return () => {};
    },
  };
  const { container } = render(<App host={host} />);
  const ring = await waitFor(() => {
    const el = container.querySelector<HTMLElement>(".ring");
    expect(el).toBeTruthy();
    return el!;
  });
  level(1);
  level(0);
  expect(ring.style.getPropertyValue("--level")).toBe("0deg");
});

test("animations can be turned off, and that is remembered", async () => {
  show("live");
  await userEvent.click(await button("Settings"));
  await userEvent.click(await button("Off"));
  expect(document.documentElement.style.getPropertyValue("--speed")).toBe("0");
  expect(motion()).toBe("off");
  await userEvent.click(await button("Slow"));
  expect(document.documentElement.style.getPropertyValue("--speed")).toBe("1.5");
});

test("things move until the person says otherwise", () => {
  localStorage.clear();
  vi.stubGlobal("matchMedia", () => ({ matches: true }));
  expect(motion()).toBe("normal");
  setMotion("fast");
  expect(motion()).toBe("fast");
  vi.unstubAllGlobals();
  localStorage.clear();
});

test("the panel is empty while hidden and back when shown", async () => {
  show("live");
  await button("Mute");
  const panel = document.querySelector<HTMLElement>(".panel")!;
  const hide = vi.spyOn(document, "hidden", "get").mockReturnValue(true);
  document.dispatchEvent(new Event("visibilitychange"));
  expect("away" in panel.dataset).toBe(true);
  hide.mockReturnValue(false);
  document.dispatchEvent(new Event("visibilitychange"));
  expect("away" in panel.dataset).toBe(false);
  hide.mockRestore();
});

test("picking another sound moves the sliders to its settings", async () => {
  show("live");
  await userEvent.click(await button("Fine-tune"));
  await userEvent.click(await button("Gaming"));
  const noise = await screen.findByRole<HTMLInputElement>("slider", {
    name: /Background noise/,
  });
  await waitFor(() => expect(noise.value).toBe("100"));
});

test("Escape hides a pop-up but not an ordinary window", async () => {
  const send = show("live");
  await button("Mute");
  await userEvent.keyboard("{Escape}");
  expect(send).not.toHaveBeenCalledWith("hide");
  await userEvent.click(await button("Settings"));
  await userEvent.click(await button("Pop-up"));
  expect(send).toHaveBeenCalledWith("set_window", { window: "popup" });
  expect(screen.queryByRole("button", { name: /^Close/ })).toBeNull();
  await userEvent.keyboard("{Escape}");
  expect(send).toHaveBeenCalledWith("hide");
});

test("the phone can be disconnected and connected again", async () => {
  const send = show("live");
  await userEvent.click(await button("Disconnect"));
  expect(send).toHaveBeenCalledWith("disconnect");
  await userEvent.click(await button("Connect"));
  expect(send).toHaveBeenCalledWith("connect");
  expect(await button("Mute")).toBeTruthy();
});

test.each(["searching", "calling", "lost", "retrying"])(
  "%s can be stopped",
  async (name) => {
    const send = show(name);
    await userEvent.click(await button("Stop looking"));
    expect(send).toHaveBeenCalledWith("disconnect");
  },
);

test("one of several phones can be picked", async () => {
  const send = show("several");
  await userEvent.click(await button(/Tab S9/));
  expect(send).toHaveBeenCalledWith("pick_phone", { id: "71-0B-E4-5D" });
});

test("a hotkey is recorded from the keys pressed", async () => {
  const send = show("live");
  await userEvent.click(await button("Settings"));
  await userEvent.click(await button("Set up hotkeys"));
  await userEvent.click(await button(/Change Ctrl\+Alt\+K/));
  await userEvent.keyboard("{Control>}{Shift>}[KeyJ]{/Shift}{/Control}");
  expect(send).toHaveBeenCalledWith("set_hotkey", {
    hotkey: { action: "connect", keys: "Ctrl+Shift+J", on: true },
  });
  // Escape leaves the keys as they were.
  await userEvent.click(await button(/Change Ctrl\+Alt\+M/));
  await userEvent.keyboard("{Escape}");
  expect(await button(/Change Ctrl\+Alt\+M/)).toBeTruthy();
});

test("a refused hotkey says why", async () => {
  const mock = mockHost("live");
  const host = {
    ...mock,
    send: ((c: never, a: never) =>
      c === "set_hotkey"
        ? Promise.reject("Ctrl+Alt+M is taken by another program")
        : mock.send(c, a)) as Host["send"],
  };
  render(<App host={host} />);
  await userEvent.click(await button("Settings"));
  await userEvent.click(await button("Set up hotkeys"));
  await userEvent.click(screen.getByRole("switch", { name: /Mute/ }));
  expect((await screen.findByRole("alert")).textContent).toContain("taken");
});

test("keys are named as the engine reads them", () => {
  const none = { ctrlKey: false, altKey: false, shiftKey: false, metaKey: false };
  expect(pressed({ ...none, code: "ControlLeft", ctrlKey: true })).toBeNull();
  expect(pressed({ ...none, code: "Digit1", ctrlKey: true })).toBe("Ctrl+1");
  expect(pressed({ ...none, code: "F9" })).toBe("F9");
  expect(pressed({ ...none, code: "KeyK", metaKey: true })).toBe("Super+K");
});

test("breaks in the sound name their cause", () => {
  expect(breaks({ network: 0, pc: 0, longestMs: 0 })).toMatch(/^No breaks/);
  const wifi = breaks({ network: 3, pc: 0, longestMs: 620 });
  expect(wifi).toMatch(/^3 times .*Wi-Fi.* 0\.6 s/);
  expect(wifi).not.toMatch(/PC/);
  expect(breaks({ network: 0, pc: 1, longestMs: 90 })).toMatch(/^Once this PC/);
});

test("the dial covers -60 dB to full scale", () => {
  expect(segments(0)).toBe(0);
  expect(segments(0.001)).toBe(0);
  expect(segments(0.1)).toBe(20);
  expect(segments(1)).toBe(30);
  expect(segments(4)).toBe(30);
});
