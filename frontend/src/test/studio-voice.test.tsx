import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { StudioAsset, StudioOverview } from "../api/studio";
import { newComposition, type Composition } from "../studio/model";
import { PlanCard } from "../studio/PlanCard";
import type { Edit } from "../studio/useEdit";
import { VoicePanel } from "../studio/VoicePanel";

const settings = { target_ms: null, cut_silence: true, remove_fillers: true, auto_captions: true, language: "auto" } as const;
const overview = (over: Partial<StudioOverview> = {}): StudioOverview => ({
  storage_ready: true,
  settings,
  usage: { storage_bytes: 0, video_ms: 0, caption_ms: 0, exports: 0 },
  plan: null,
  terms: "t1",
  spent_minor: 0,
  voice: {
    provider: "gemini", paise_per_minute: 270, chars_per_minute: 600, max_chars: 5000,
    voices: [{ id: "Kore", about: "Firm" }, { id: "Puck", about: "Upbeat" }],
    styles: [{ id: "natural", name: "Natural" }, { id: "calm", name: "Calm" }],
  },
  limits: { file_bytes: 1, storage_bytes: 1, types: [] },
  ...over,
});
const payg = { kind: "payg", budget_minor: null, accepted_at: "2026-12-13T00:00:00Z", terms_current: true } as const;
const voice = (over: Partial<StudioAsset> = {}): StudioAsset => ({
  id: "v", filename: "Voice-over, Kore", kind: "audio", bytes: 10, status: "ready", url: "http://x/v.wav", thumb_url: null, duration_ms: 9000,
  width: null, height: null, fps: null, has_audio: true, peaks: [], has_transcript: false, ...over,
});

const sent = () => {
  const calls: { url: string; body: unknown }[] = [];
  vi.stubGlobal("fetch", (url: string, init?: RequestInit) => {
    if (init?.method) calls.push({ url: String(url), body: JSON.parse(String(init.body)) });
    return Promise.resolve(new Response(JSON.stringify({ run_id: "r" }), { status: 200, headers: { "content-type": "application/json" } }));
  });
  return calls;
};
afterEach(() => vi.unstubAllGlobals());

const wrap = (ui: React.ReactNode) => render(<QueryClientProvider client={new QueryClient()}>{ui}</QueryClientProvider>);

function Panel({ o, assets = [] }: { o: StudioOverview; assets?: StudioAsset[] }) {
  const [c, setC] = useState<Composition>({ ...newComposition("custom", settings), clips: [{ id: "a", asset: "f", in: 0, out: 5000 }] });
  return (
    <>
      <VoicePanel id="p" edit={{ c, change: setC, apply: setC, flush: () => Promise.resolve(1) } as unknown as Edit} assets={assets} runs={[]} o={o} />
      <p data-testid="saved">{JSON.stringify(c.voice ?? null)}</p>
    </>
  );
}

describe("the creator's plan", () => {
  it("chooses nothing for the creator and suggests no amount", async () => {
    const calls = sent();
    wrap(<PlanCard o={overview()} />);
    const save = screen.getByRole("button", { name: "Save my plan" });
    for (const r of screen.getAllByRole("radio")) expect(r).not.toBeChecked();
    expect(save).toBeDisabled();
    await userEvent.click(screen.getByRole("radio", { name: /Set my own budget/ }));
    const limit = screen.getByLabelText("Monthly limit in ₹");
    expect(limit).toHaveValue(null);
    await userEvent.click(screen.getByRole("checkbox", { name: /18 or older/ }));
    await userEvent.click(screen.getByRole("checkbox", { name: /I agree/ }));
    expect(save).toBeDisabled();
    await userEvent.type(limit, "750.50");
    await userEvent.click(save);
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(calls[0]).toMatchObject({ url: expect.stringMatching(/\/studio\/plan$/), body: { kind: "budget", budget_minor: 75_050, terms: "t1", adult: true } });
  });
  it("sends no limit for pay as you go", async () => {
    const calls = sent();
    wrap(<PlanCard o={overview()} />);
    await userEvent.click(screen.getByRole("radio", { name: /Pay as you go/ }));
    await userEvent.click(screen.getByRole("checkbox", { name: /18 or older/ }));
    expect(screen.getByRole("button", { name: "Save my plan" })).toBeDisabled();
    await userEvent.click(screen.getByRole("checkbox", { name: /I agree/ }));
    await userEvent.click(screen.getByRole("button", { name: "Save my plan" }));
    await waitFor(() => expect(calls[0]?.body).toEqual({ kind: "payg", budget_minor: null, terms: "t1", adult: true }));
  });
});

describe("the plan card and the voice in use", () => {
  it("says the practice voice is free and stays on this server", () => {
    wrap(<PlanCard o={overview({ voice: { ...overview().voice, provider: "practice", paise_per_minute: 0 } })} />);
    expect(screen.getByText(/Voice-overs are free for now/)).toBeVisible();
    expect(screen.getByText(/not sent to another company/)).toBeVisible();
    expect(screen.queryByText(/Google|Voice-overs are paid/)).toBeNull();
  });
  it("says the script goes to Google and costs money once Google makes the voice", () => {
    wrap(<PlanCard o={overview()} />);
    expect(screen.getByText(/script you type is sent to Google/)).toBeVisible();
    expect(screen.getByText(/Voice-overs are paid/)).toBeVisible();
    expect(screen.queryByText(/free for now/)).toBeNull();
  });
});

describe("the Voice tab", () => {
  it("asks for a plan before a script, and again when the terms changed", () => {
    sent();
    const { unmount } = wrap(<Panel o={overview()} />);
    expect(screen.queryByLabelText("Script")).toBeNull();
    expect(screen.getByText(/Choose how you pay/)).toBeVisible();
    unmount();
    wrap(<Panel o={overview({ plan: { ...payg, terms_current: false } })} />);
    expect(screen.getByText(/terms have changed/)).toBeVisible();
  });
  it("says who gets the script, shows the price, and sends only the script", async () => {
    const calls = sent();
    wrap(<Panel o={overview({ plan: payg })} />);
    expect(screen.getByText("Your script is sent to Google to make the voice. Your videos are not.")).toBeVisible();
    await userEvent.click(screen.getByLabelText("Script"));
    await userEvent.paste("a".repeat(600));
    expect(screen.getByText(/About ₹2\.70/)).toBeVisible();
    await userEvent.selectOptions(screen.getByLabelText("Style"), "calm");
    await userEvent.click(screen.getByRole("button", { name: "Create voice-over" }));
    await waitFor(() => expect(calls).toHaveLength(1));
    expect(calls[0].url).toMatch(/\/studio\/projects\/p\/voice$/);
    expect(calls[0].body).toEqual({ text: "a".repeat(600), voice: "Kore", style: "calm" });
  });
  it("survives a server that does not know voice-overs yet", () => {
    sent();
    wrap(<Panel o={{ ...overview(), voice: undefined } as unknown as StudioOverview} />);
    expect(screen.getByText("Loading.")).toBeVisible();
  });
  it("does not claim a Google voice when it is the practice one", () => {
    sent();
    wrap(<Panel o={overview({ plan: payg, voice: { ...overview().voice, provider: "practice", paise_per_minute: 0 } })} />);
    expect(screen.getByText(/robotic practice voice made on this server/)).toBeVisible();
    expect(screen.queryByText(/sent to Google/)).toBeNull();
  });
  it("puts a voice in the video, warns when it is too long, and takes it out again", async () => {
    sent();
    wrap(<Panel o={overview({ plan: payg })} assets={[voice()]} />);
    const use = screen.getByRole("button", { name: "Use in the video" });
    await userEvent.click(use);
    expect(screen.getByTestId("saved")).toHaveTextContent('{"asset":"v","keep":0}');
    expect(screen.getByRole("alert")).toHaveTextContent("4 seconds longer");
    await userEvent.click(screen.getByRole("button", { name: "In the video" }));
    expect(screen.getByTestId("saved")).toHaveTextContent("null");
  });
});
