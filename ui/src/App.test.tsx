/// <reference types="node" />
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import axe from "axe-core";
import { afterEach, describe, expect, it, vi } from "vitest";

import { App } from "./App";
import { parseApproval, type SseEvent } from "./contracts";
import { IDLE_MS } from "./room/session";
import { T } from "./strings";
import { FakeWgApi } from "./test/fakeWgApi";
import { certEnvelope, ev, GRAFT_ID, PAIRING, promotionEnvelope, promotionRecord, ROOM_TOKEN, sampleEvents } from "./test/fixtures";
import { forbiddenIn } from "./test/vocab";

afterEach(() => {
  vi.useRealTimers();
});

function renderApp(fake = new FakeWgApi(), now?: () => number) {
  const user = userEvent.setup();
  const utils = render(<App deps={{ fetchImpl: fake.fetch, assetBase: "/", ...(now ? { now } : {}) }} />);
  return { fake, user, ...utils };
}

const currentScreen = () => document.querySelector(".app")?.getAttribute("data-screen");
const primaryObjects = () => document.querySelectorAll("[data-primary-object]").length;
const pageText = () => document.body.textContent;

/** The token must not appear in any text or attribute of the page. */
function tokenNowhereInDom() {
  expect(pageText()).not.toContain(ROOM_TOKEN);
  for (const el of document.querySelectorAll("*")) {
    for (const a of el.attributes) expect(a.value).not.toContain(ROOM_TOKEN);
  }
}

async function a11y(container: HTMLElement) {
  const r = await axe.run(container, { runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa"] }, rules: { "color-contrast": { enabled: false } } });
  expect(r.violations.map((v) => `${v.id}: ${v.nodes.map((n) => n.target.join(" ")).join(" | ")}`)).toEqual([]);
}

function liveRun() {
  const cert = certEnvelope();
  const promo = promotionEnvelope(promotionRecord(cert.sha256));
  const run = sampleEvents({ cert: cert.sha256, promo: promo.sha256 });
  const fake = new FakeWgApi();
  fake.routes.set(`GET /api/v1/certs/${cert.sha256}`, () => ({ status: 200, body: cert.envelope }));
  fake.routes.set(`GET /api/v1/certs/${promo.sha256}`, () => ({ status: 200, body: promo.envelope }));
  fake.routes.set(`GET /api/v1/grafts/${GRAFT_ID}`, () => ({
    status: 200,
    body: {
      graft_id: GRAFT_ID,
      state: "observing",
      mode: "OBSERVE",
      tier: "NORMALIZE",
      cert_sha256: cert.sha256,
      expires_at: "2026-12-04T09:00:00Z",
      behavior_sentence: 'On POST "/api/v1/items" for media types ["application/json"], this graft will NORMALIZE by deleting the quotes around values, in order: [int_from_lexical at "/limit"].',
      label: "Recorded",
    },
  }));
  const at = (pred: (e: SseEvent) => boolean) => run.findIndex(pred);
  return { fake, run, cert, promo, at };
}

describe("S0 Start", () => {
  it("shows the two tiles and disables Run when the sandbox is unreachable", async () => {
    const fake = new FakeWgApi();
    fake.healthy = false;
    const { container } = renderApp(fake);
    expect(screen.getByRole("heading", { name: T.startRunTile })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: T.startReplayTile })).toBeInTheDocument();
    await screen.findByText(T.sandboxUnavailable);
    expect(screen.getByRole("button", { name: T.startAction })).toBeDisabled();
    await screen.findByRole("button", { name: /Watch replay: Sample sandbox run/ });
    expect(primaryObjects()).toBeLessThanOrEqual(5);
    await a11y(container);
  });
});

describe("live sandbox run", () => {
  it("claims a room, renders only from events, approves with the pairing code and retires", async () => {
    const { fake, run, cert, promo, at } = liveRun();
    const { user, container } = renderApp(fake);
    const start = await screen.findByRole("button", { name: T.startAction });
    await waitFor(() => {
      expect(start).toBeEnabled();
    });
    await user.click(start);
    await screen.findByText(PAIRING);
    await waitFor(() => {
      expect(fake.last("POST", "/api/v1/sandbox/room-1/break")).toBeDefined();
    });
    expect(fake.last("GET", "/api/v1/events")?.headers.authorization).toBe(`Bearer ${ROOM_TOKEN}`);
    // Nothing changes until the stream says so.
    expect(currentScreen()).toBe("S0");

    const promoIdx = at((e) => e.type === "promotion_ready");
    act(() => {
      fake.emit(run.slice(0, promoIdx));
    });
    await waitFor(() => {
      expect(currentScreen()).toBe("S3");
    });
    expect(screen.getByRole("heading", { name: T.dryRunTitle })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: T.approveAction })).toBeDisabled();
    expect(screen.getByText(T.approveWaiting)).toBeInTheDocument();

    act(() => {
      fake.emit([run[promoIdx]!]);
    });
    const approve = screen.getByRole("button", { name: T.approveAction });
    await waitFor(() => {
      expect(approve).toBeEnabled();
    });
    expect(primaryObjects()).toBeLessThanOrEqual(5);
    tokenNowhereInDom();
    await user.click(approve);

    const card = await screen.findByTestId("approval-card");
    await within(card).findByText(/0 counterexamples in 10000 independent generated cases/);
    expect(within(card).getByRole("heading", { level: 2 })).toHaveTextContent("Approve graft: Normalize POST /api/v1/items (expires 24h)");
    expect(within(card).getByText(T.noHarm)).toBeInTheDocument();
    expect(within(card).getByText(T.demoApproval)).toBeInTheDocument();
    expect(within(card).getByText(T.byteDiffCaption)).toBeInTheDocument();
    expect(within(card).getByText(T.ttlValue("2026-12-04T09:00:00Z"))).toBeInTheDocument();
    await within(card).findByText(/int_from_lexical at "\/limit"/);
    expect(within(card).getByText(T.approvalWouldAct(96))).toBeInTheDocument();
    expect(within(card).getByText(T.pairingIncluded(PAIRING))).toBeInTheDocument();
    expect(primaryObjects()).toBeLessThanOrEqual(5);
    await a11y(container);

    const cardApprove = within(card).getByRole("button", { name: T.approveButton });
    await waitFor(() => {
      expect(cardApprove).toBeEnabled();
    });
    await user.click(cardApprove);
    await waitFor(() => {
      expect(fake.last("POST", "/api/v1/approvals")).toBeDefined();
    });
    const req = fake.last("POST", "/api/v1/approvals");
    const body = JSON.parse(req?.body ?? "null") as Record<string, unknown>;
    expect(parseApproval(body).ok).toBe(true);
    expect(body).toMatchObject({
      phase: "PROMOTE_ENFORCE",
      cert_sha256: cert.sha256,
      plugin_config_sha256: (JSON.parse(Buffer.from(cert.envelope.payload, "base64").toString()) as { plugin_config_sha256: { ENFORCE: string } }).plugin_config_sha256.ENFORCE,
      promotion_record_sha256: promo.sha256,
      approver_class: "sandbox_demo",
      pairing_code: PAIRING,
      catalog_only: true,
    });
    expect(req?.headers["x-wg-demo-session"]).toBe(body.approver_id);
    await screen.findByText(/Accepted by wg-api \(202\)/);

    const retireIdx = at((e) => e.type === "retire_progress");
    act(() => {
      fake.emit(run.slice(promoIdx + 1, retireIdx));
    });
    await waitFor(() => {
      expect(currentScreen()).toBe("S4");
    });
    expect(screen.getByRole("heading", { name: T.graftedTitle })).toBeInTheDocument();
    expect(screen.getByText(T.byteDiffCaption)).toBeInTheDocument();
    expect(screen.getByTestId("mode-chip")).toHaveTextContent("Enforcing");
    expect(screen.getByTestId("kpi-affected")).toHaveTextContent("99% success");
    expect(screen.getByTestId("kpi-affected")).toHaveTextContent("n = 96 · 10 s window");
    expect(screen.getByTestId("kpi-unaffected")).toHaveTextContent("n = 216");
    await user.click(screen.getByRole("button", { name: T.retireAction }));
    await waitFor(() => {
      expect(fake.last("POST", "/api/v1/sandbox/room-1/retire")).toBeDefined();
    });

    act(() => {
      fake.emit(run.slice(retireIdx));
    });
    await waitFor(() => {
      expect(currentScreen()).toBe("S6");
    });
    expect(screen.getByTestId("mode-chip")).toHaveTextContent("Retired");
    expect(screen.getByText(T.retireFlipped("wg.retire.items_post.backend_fixed", 100))).toBeInTheDocument();
    expect(screen.getByText(T.retiredProbeValue(3, 3))).toBeInTheDocument();
    expect(forbiddenIn(pageText())).toEqual([]);
    tokenNowhereInDom();
    await a11y(container);

    await user.click(screen.getByRole("button", { name: T.resetAction }));
    expect(currentScreen()).toBe("S0");
    // Same room session: the pairing code stays, Start runs the incident again.
    expect(screen.getByText(PAIRING)).toBeInTheDocument();
  });

  it("Try to cheat shows the real 403 and check number; Probe validates its body", async () => {
    const { fake, run } = liveRun();
    const { user } = renderApp(fake);
    const start = await screen.findByRole("button", { name: T.startAction });
    await waitFor(() => {
      expect(start).toBeEnabled();
    });
    await user.click(start);
    await screen.findByText(PAIRING);
    act(() => {
      fake.emit(run.slice(0, 8));
    });
    await waitFor(() => {
      expect(currentScreen()).toBe("S3");
    });

    await user.click(screen.getByRole("button", { name: /^Drawer:/ }));
    const probeTab = screen.getByRole("tab", { name: T.tabProbe });
    expect(probeTab).toHaveAttribute("aria-selected", "true");
    const body = screen.getByLabelText(T.probeBody);
    expect(body).toHaveValue('{"limit":"25"}');
    await user.clear(body);
    await user.type(body, "[[1]]");
    expect(screen.getByRole("button", { name: T.probeRun })).toBeDisabled();
    expect(body).toHaveAttribute("aria-invalid", "true");
    await user.clear(body);
    await user.type(body, '{{"limit":"25"}');
    const run1 = screen.getByRole("button", { name: T.probeRun });
    expect(run1).toBeEnabled();
    await user.click(run1);
    const verdicts = await screen.findAllByText(T.verdictPass);
    expect(verdicts.length).toBeGreaterThanOrEqual(3);
    expect(fake.last("POST", "/api/v1/sandbox/room-1/probe")?.body).toBeNull();

    probeTab.focus();
    await user.keyboard("{ArrowRight}");
    const cheatTab = screen.getByRole("tab", { name: T.tabCheat });
    expect(cheatTab).toHaveFocus();
    expect(cheatTab).toHaveAttribute("aria-selected", "true");
    await user.click(screen.getByRole("button", { name: T.cheatRun }));
    const result = await screen.findByTestId("cheat-result");
    expect(result).toHaveTextContent("HTTP 403 TIER_MISMATCH");
    expect(result).toHaveTextContent("Layer 2 check 2");
    expect(within(result).getByText("Live")).toBeInTheDocument();
  });

  it("ends the room after 10 minutes without room events and drops the token", async () => {
    vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
    let clock = Date.parse("2026-12-03T10:00:00Z");
    const { fake } = liveRun();
    const { user } = renderApp(fake, () => clock);
    const start = await screen.findByRole("button", { name: T.startAction });
    await waitFor(() => {
      expect(start).toBeEnabled();
    });
    await user.click(start);
    await screen.findByText(PAIRING);
    clock += IDLE_MS + 1_000;
    act(() => {
      vi.advanceTimersByTime(1_000);
    });
    await screen.findByText(T.roomEnded.idle);
    expect(screen.queryByText(PAIRING)).not.toBeInTheDocument();
    await waitFor(() => {
      expect(fake.openStreams).toBe(0);
    });
  });

  it("explains a busy sandbox instead of failing silently", async () => {
    const fake = new FakeWgApi();
    fake.routes.set("POST /api/v1/sandbox/rooms", () => ({ status: 409, body: { error: "ROOM_BUSY", status: 409, check: 0, detail: "room-1:abcd is active" } }));
    const { user } = renderApp(fake);
    const start = await screen.findByRole("button", { name: T.startAction });
    await waitFor(() => {
      expect(start).toBeEnabled();
    });
    await user.click(start);
    await screen.findByText(T.roomBusy);
    expect(fake.last("GET", "/api/v1/events")).toBeUndefined();
  });
});

describe("replay", () => {
  it("plays the static log labeled REPLAY through the same states, with scrubbing", async () => {
    const { user, container } = renderApp();
    await user.click(await screen.findByRole("button", { name: /Watch replay: Sample sandbox run/ }));
    await screen.findByTestId("replay-banner");
    expect(pageText()).toContain(T.replayFixture);
    const slider = screen.getByRole("slider", { name: T.replayScrub });
    const max = Number(slider.getAttribute("max"));
    const seen: string[] = [];
    for (let p = 0; p <= max; p += 1) {
      fireEvent.change(slider, { target: { value: String(p) } });
      const s = currentScreen() ?? "";
      if (seen[seen.length - 1] !== s) seen.push(s);
      expect(primaryObjects(), `position ${String(p)}`).toBeLessThanOrEqual(5);
      expect(forbiddenIn(pageText()), `position ${String(p)}`).toEqual([]);
      for (const b of document.querySelectorAll("[data-label]")) expect(b.getAttribute("data-label")).toBe("Replay");
      if (s === "S3" && screen.queryByRole("button", { name: T.approveAction })) {
        expect(screen.getByRole("button", { name: T.approveAction })).toBeDisabled();
      }
    }
    expect(seen).toEqual(["S0", "S1", "S2", "S3", "S4", "S6"]);
    expect(screen.getByText(T.retiredProbeValue(3, 3))).toBeInTheDocument();
    await a11y(container);

    // Scrub back: the same fold, from the start.
    fireEvent.change(slider, { target: { value: "2" } });
    expect(currentScreen()).toBe("S2");
    await within(document.getElementById("context-panel")!).findByText(new RegExp(T.certNotBundled.replace(/[.()]/g, "\\$&")));
    await user.click(screen.getByRole("button", { name: /Next event/ }));
    expect(slider).toHaveValue("3");

    await user.click(screen.getByRole("button", { name: T.replayExit }));
    expect(screen.queryByTestId("replay-banner")).not.toBeInTheDocument();
    expect(currentScreen()).toBe("S0");
  });

  it("shows E1, E2 and E3 from a local log, each with Back", async () => {
    const { user } = renderApp();
    const lines = [
      ev("incident", { seq: 1, detail: { scenario: "simulated client drift against our test backend" } }),
      ev("counterexample", { seq: 2, detail: { invariant: "I-2B", mode: "ENFORCE", seed: 7, counterexample: { shrunk_input: '{"limit":"01"}', len: 14, note: "leading zero" } } }),
      ev("certified", { seq: 3, graft_id: GRAFT_ID, tier: "NORMALIZE", detail: { cert_sha256: "a".repeat(64) } }),
      ev("observe_tick", { seq: 4, graft_id: GRAFT_ID, mode: "OBSERVE", window_s: 5, vetoes: 2 }),
      ev("veto", { seq: 5, graft_id: GRAFT_ID, mode: "OBSERVE", vetoes: 2, detail: { wording: "Upstream disagreed", vetoes: 2, quoted_int_at: "/limit" } }),
      ev("breaker_trip", { seq: 6, graft_id: GRAFT_ID, breaker: { state: "tripped", last_canary: "fail", reason: "healthy canary failed" } }),
    ];
    const file = new File([lines.map((l) => JSON.stringify(l)).join("\n")], "errors.jsonl", { type: "application/x-ndjson" });
    await user.upload(screen.getByLabelText(T.replayLocal), file);
    const slider = await screen.findByRole("slider", { name: T.replayScrub });

    fireEvent.change(slider, { target: { value: "2" } });
    expect(currentScreen()).toBe("E1");
    expect(screen.getByRole("heading", { name: new RegExp(T.noGraftPossible) })).toBeInTheDocument();
    expect(screen.getByText('{"limit":"01"}')).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: T.backAction }));
    expect(currentScreen()).toBe("S1");

    fireEvent.change(slider, { target: { value: "5" } });
    expect(currentScreen()).toBe("E2");
    expect(screen.getByRole("heading", { name: /Upstream disagreed: 2/ })).toBeInTheDocument();
    expect(screen.getByText("/limit")).toBeInTheDocument();

    fireEvent.change(slider, { target: { value: "6" } });
    expect(currentScreen()).toBe("E3");
    expect(screen.getByRole("heading", { name: /Breaker tripped: healthy canary failed/ })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: T.backAction }));
    expect(currentScreen()).toBe("S3");
    expect(screen.getByRole("button", { name: T.approveAction })).toBeDisabled();
  });
});

describe("V3 layout", () => {
  it("switches Ceramic and Obsidian in React memory only", async () => {
    const setItem = vi.spyOn(Storage.prototype, "setItem");
    const { user, container } = renderApp();
    const app = document.querySelector(".app")!;
    expect(app).toHaveAttribute("data-theme", "ceramic");
    expect(document.documentElement).toHaveAttribute("data-theme", "ceramic");
    await user.click(screen.getByRole("button", { name: T.themeObsidian }));
    expect(app).toHaveAttribute("data-theme", "obsidian");
    expect(document.documentElement).toHaveAttribute("data-theme", "obsidian");
    expect(screen.getByRole("button", { name: T.themeObsidianLong })).toHaveAttribute("aria-pressed", "true");
    await user.click(screen.getByRole("button", { name: T.themeCeramicLong }));
    expect(app).toHaveAttribute("data-theme", "ceramic");
    expect(screen.getByRole("button", { name: T.themeCeramic })).toHaveAttribute("aria-pressed", "true");
    expect(setItem).not.toHaveBeenCalled();
    await a11y(container);
  });

  it("highlights the Envoy cartridge per state and shows the cohort change from the events", async () => {
    const { user } = renderApp();
    await user.click(await screen.findByRole("button", { name: /Watch replay: Sample sandbox run/ }));
    const slider = await screen.findByRole("slider", { name: T.replayScrub });
    const max = Number(slider.getAttribute("max"));
    const seen: Record<string, string[]> = {};
    for (let p = 0; p <= max; p += 1) {
      fireEvent.change(slider, { target: { value: String(p) } });
      const s = currentScreen() ?? "";
      const status = document.querySelector(".cartridge")?.getAttribute("data-status") ?? "";
      const list = (seen[s] ??= []);
      if (!list.includes(status)) list.push(status);
    }
    expect(seen).toEqual({ S0: ["idle"], S1: ["blocked"], S2: ["blocked"], S3: ["observe"], S4: ["passed"], S6: ["retired"] });
    expect(screen.getByTestId("kpi-affected")).toHaveTextContent("99% success");
    expect(screen.getByText(T.kpiChange("31%", "99%"))).toBeInTheDocument();
  });

  it("opens the drawer at Evidence from the deck and from the event tape, with focus on the tab", async () => {
    const { user } = renderApp();
    await user.click(await screen.findByRole("button", { name: /Watch replay: Sample sandbox run/ }));
    const slider = await screen.findByRole("slider", { name: T.replayScrub });
    fireEvent.change(slider, { target: { value: slider.getAttribute("max")! } });
    expect(currentScreen()).toBe("S6");
    const toggle = screen.getByRole("button", { name: /^Drawer:/ });
    await user.click(screen.getByRole("button", { name: T.openEvidence }));
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const tab = screen.getByRole("tab", { name: T.tabEvidence });
    expect(tab).toHaveAttribute("aria-selected", "true");
    await waitFor(() => {
      expect(tab).toHaveFocus();
    });
    await user.keyboard("{Escape}");
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(toggle).toHaveFocus();
    await user.click(screen.getAllByRole("button", { name: /^#\d+ Retired/ })[0]!);
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    await waitFor(() => {
      expect(screen.getByRole("tab", { name: T.tabEvidence })).toHaveFocus();
    });
  });

  it("Challenge Layer 2 shows the controller's real 403 in the deck and flips the cartridge to blocked until Back", async () => {
    const { fake, run, at } = liveRun();
    const { user, container } = renderApp(fake);
    const start = await screen.findByRole("button", { name: T.startAction });
    await waitFor(() => {
      expect(start).toBeEnabled();
    });
    await user.click(start);
    await screen.findByText(PAIRING);
    act(() => {
      fake.emit(run.slice(0, at((e) => e.type === "retire_progress")));
    });
    await waitFor(() => {
      expect(currentScreen()).toBe("S4");
    });
    const cartridge = () => document.querySelector(".cartridge");
    expect(cartridge()).toHaveAttribute("data-status", "passed");

    await user.click(screen.getByRole("button", { name: T.challengeLayer2 }));
    await screen.findByRole("heading", { name: T.layer2Title });
    expect(fake.last("POST", "/api/v1/sandbox/room-1/cheat")).toBeDefined();
    expect(cartridge()).toHaveAttribute("data-status", "blocked");
    expect(screen.getByTestId("envoy-banner")).toHaveTextContent("HTTP 403 TIER_MISMATCH (Layer 2 check 2)");
    expect(screen.getByRole("button", { name: T.challengeRejected(403) })).toBeInTheDocument();
    // The state itself did not change: the graft still enforces.
    expect(currentScreen()).toBe("S4");
    expect(screen.getByTestId("mode-chip")).toHaveTextContent("Enforcing");
    expect(primaryObjects()).toBeLessThanOrEqual(5);
    expect(forbiddenIn(pageText())).toEqual([]);
    await a11y(container);

    await user.click(screen.getByRole("button", { name: T.backTo("S4") }));
    expect(screen.getByRole("heading", { name: T.graftedTitle })).toBeInTheDocument();
    expect(cartridge()).toHaveAttribute("data-status", "passed");
  });
});

describe("drawer keyboard", () => {
  it("opens from its button, moves between tabs with arrows, Home and End, and closes with Escape", async () => {
    const { user } = renderApp();
    const toggle = screen.getByRole("button", { name: /^Drawer:/ });
    toggle.focus();
    await user.keyboard("{Enter}");
    expect(toggle).toHaveAttribute("aria-expanded", "true");
    const probe = screen.getByRole("tab", { name: T.tabProbe });
    probe.focus();
    await user.keyboard("{End}");
    expect(screen.getByRole("tab", { name: T.tabCatalog })).toHaveFocus();
    expect(screen.getByRole("table", { name: T.catalogTitle })).toBeInTheDocument();
    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: T.tabProbe })).toHaveFocus();
    await user.keyboard("{ArrowLeft}{ArrowLeft}");
    expect(screen.getByRole("tab", { name: T.tabEvidence })).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{Escape}");
    expect(toggle).toHaveAttribute("aria-expanded", "false");
    expect(toggle).toHaveFocus();
  });
});
