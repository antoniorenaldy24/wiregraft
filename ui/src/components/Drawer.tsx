/**
 * Drawer (§14.5): Probe, Try to cheat, Evidence, Catalog. Keyboard operable (§14.8): the toggle is a
 * button, the tabs follow the WAI-ARIA tabs pattern (arrow keys, Home, End), Escape closes the drawer.
 */
import { useCallback, useEffect, useId, useRef, useState, type KeyboardEvent } from "react";

import type { DecodedEnvelope } from "../api/dsse";
import type { Loadable } from "../app/loadable";
import type { Evidence } from "../app/useEvidence";
import type { OperatingRoom } from "../app/useOperatingRoom";
import { CATALOG_ROWS, DEMO_BODY_BEFORE, T } from "../strings";
import { clip, liveRoom, Notice, ResultBadge, shortHash, Verdict } from "./common";

const REPO = (import.meta.env.VITE_WG_REPO_URL as string | undefined) ?? "https://github.com/antoniorenaldy24/wiregraft";
const REPO_URL = /^https:\/\/[A-Za-z0-9.-]+\/[A-Za-z0-9._/-]+$/.test(REPO) ? REPO.replace(/\/+$/, "") : "https://github.com/antoniorenaldy24/wiregraft";

export const MAX_PROBE_BYTES = 16 * 1024;

export type DrawerTab = "probe" | "cheat" | "evidence" | "catalog";
type TabKey = DrawerTab;

/** Drawer state, owned by the page so other regions (deck keys, event tape) can open it at a tab. */
export interface DrawerControl {
  readonly open: boolean;
  readonly tab: DrawerTab;
  /** Increments on every `show`, so the drawer moves focus to the requested tab once. */
  readonly focusSeq: number;
  readonly setOpen: (open: boolean) => void;
  readonly setTab: (tab: DrawerTab) => void;
  readonly show: (tab: DrawerTab) => void;
}

export function useDrawer(): DrawerControl {
  const [open, setOpen] = useState(false);
  const [tab, setTab] = useState<DrawerTab>("probe");
  const [focusSeq, setFocusSeq] = useState(0);
  const show = useCallback((t: DrawerTab) => {
    setTab(t);
    setOpen(true);
    setFocusSeq((n) => n + 1);
  }, []);
  return { open, tab, focusSeq, setOpen, setTab, show };
}

const TABS: readonly { key: TabKey; label: string }[] = [
  { key: "probe", label: T.tabProbe },
  { key: "cheat", label: T.tabCheat },
  { key: "evidence", label: T.tabEvidence },
  { key: "catalog", label: T.tabCatalog },
];

/** Validate the Probe editor: a JSON object of at most 16 KiB. */
export function checkProbeBody(text: string): { readonly ok: true; readonly bytes: number } | { readonly ok: false; readonly bytes: number; readonly reason: string } {
  const bytes = new TextEncoder().encode(text).length;
  if (bytes > MAX_PROBE_BYTES) return { ok: false, bytes, reason: T.probeTooLarge };
  try {
    const v: unknown = JSON.parse(text);
    if (typeof v !== "object" || v === null || Array.isArray(v)) return { ok: false, bytes, reason: T.probeInvalid("the top level must be an object") };
    return { ok: true, bytes };
  } catch (e) {
    return { ok: false, bytes, reason: T.probeInvalid(e instanceof SyntaxError ? e.message.slice(0, 200) : "parse error") };
  }
}

function ProbeTab({ or }: { readonly or: OperatingRoom }) {
  const [body, setBody] = useState(DEMO_BODY_BEFORE);
  const check = checkProbeBody(body);
  const p = or.probe;
  const enabled = liveRoom(or) && check.ok && p.status !== "pending";
  return (
    <>
      <label htmlFor="probe-body" className="field-label">
        {T.probeBody}
      </label>
      <textarea
        id="probe-body"
        className="code-input"
        value={body}
        rows={4}
        spellCheck={false}
        maxLength={MAX_PROBE_BYTES}
        aria-invalid={!check.ok}
        aria-describedby="probe-check probe-note"
        onChange={(e) => {
          setBody(e.target.value);
        }}
      />
      <p id="probe-check" className={check.ok ? "hint" : "hint hint--error"} aria-live="polite">
        {check.ok ? T.probeBytes(check.bytes) : `${T.probeBytes(check.bytes)} · ${check.reason}`}
      </p>
      <p id="probe-note" className="hint">
        {T.probeApiNote}
      </p>
      <button type="button" onClick={or.actions.probe} disabled={!enabled}>
        {T.probeRun}
      </button>
      {!liveRoom(or) ? <p className="hint">{T.probeNeedsRoom}</p> : null}
      {p.status === "error" ? <Notice kind="error">{T.apiError(p.error.status, p.error.code, p.error.detail)}</Notice> : null}
      {p.status === "ok" ? (
        <section className="result" aria-label={T.probeResult}>
          <ResultBadge label="Live" replaying={false} />
          <ul className="verdicts">
            <li>
              {T.canaryHealthy}: <Verdict value={p.value.healthy} />
            </li>
            <li>
              {T.canaryDrift}: <Verdict value={p.value.drift} />
            </li>
            <li>
              {T.canaryNearMiss}: <Verdict value={p.value.nearMiss} />
            </li>
          </ul>
          <p className="hint">{`${p.value.graftId ?? "–"} · ${p.value.mode ?? "–"}`}</p>
          <p className="hint">{T.probeNoBytes}</p>
        </section>
      ) : null}
    </>
  );
}

function CheatTab({ or }: { readonly or: OperatingRoom }) {
  const c = or.cheat;
  const events = or.page.view.cheats;
  return (
    <>
      <p>{T.cheatIntro}</p>
      <button type="button" onClick={or.actions.cheat} disabled={!liveRoom(or) || c.status === "pending"}>
        {T.cheatRun}
      </button>
      {!liveRoom(or) ? <p className="hint">{T.cheatNeedsRoom}</p> : null}
      {c.status === "error" ? <Notice kind="error">{T.apiError(c.error.status, c.error.code, c.error.detail)}</Notice> : null}
      {c.status === "ok" ? (
        <section className="result" aria-label={T.cheatRun} data-testid="cheat-result">
          <ResultBadge label="Live" replaying={false} />
          <p className="cheat-status">
            <span aria-hidden="true">⛔</span> {T.cheatResult(c.value.status, c.value.code)}
          </p>
          <p>{c.value.check > 0 ? T.cheatCheck(c.value.check) : T.cheatOutsideGate}</p>
          {c.value.detail ? <p className="hint">{c.value.detail}</p> : null}
        </section>
      ) : null}
      {events.length > 0 ? (
        <>
          <h3 className="sub">{T.cheatEvents}</h3>
          <ul className="plain-list">
            {events.map((e) => (
              <li key={e.at.seq}>
                <ResultBadge label={e.at.label} replaying={or.replaying} /> {e.at.ts} · {e.status !== null ? T.cheatResult(e.status, e.code ?? "–") : "–"} · {e.check !== null && e.check > 0 ? T.cheatCheck(e.check) : T.cheatOutsideGate}
              </li>
            ))}
          </ul>
        </>
      ) : null}
    </>
  );
}

function EnvelopeView<P>({ title, env, replaying, label }: { readonly title: string; readonly env: Loadable<DecodedEnvelope<P>>; readonly replaying: boolean; readonly label: OperatingRoom["page"]["view"]["lastLabel"] }) {
  return (
    <section className="envelope" aria-label={title}>
      <h3 className="sub">{title}</h3>
      {env.state === "idle" ? <p className="hint">{T.evidenceNone}</p> : null}
      {env.state === "loading" ? <p className="hint">{T.certLoading}</p> : null}
      {env.state === "error" ? <Notice kind="warn">{env.reason}</Notice> : null}
      {env.state === "ok" ? (
        <>
          <ResultBadge label={label} replaying={replaying} />
          <p className="hint">
            {T.evidencePayloadType}: <code>{env.value.payloadType}</code> · SHA-256 <code>{shortHash(env.value.sha256)}</code> · {T.evidenceKeyids}: {env.value.keyids.join(", ")}
          </p>
          <pre className="code-block" tabIndex={0}>
            {clip(JSON.stringify(env.value.payload, null, 2))}
          </pre>
          <p className="hint">{T.hashChecked}</p>
        </>
      ) : null}
    </section>
  );
}

function EvidenceTab({ or, evidence }: { readonly or: OperatingRoom; readonly evidence: Evidence }) {
  const v = or.page.view;
  return (
    <>
      <EnvelopeView title={T.evidenceCert} env={evidence.cert} replaying={or.replaying} label={v.cert?.at.label ?? null} />
      <EnvelopeView title={T.evidencePromotion} env={evidence.promotion} replaying={or.replaying} label={v.promotion?.at.label ?? null} />
      <h3 className="sub">{T.evidenceTail}</h3>
      <p className="hint">{T.evidenceLedger}</p>
      {v.tail.length > 0 ? (
        <table className="tail">
          <thead>
            <tr>
              <th scope="col">seq</th>
              <th scope="col">ts</th>
              <th scope="col">type</th>
              <th scope="col">label</th>
            </tr>
          </thead>
          <tbody>
            {v.tail
              .slice(-15)
              .reverse()
              .map((e) => (
                <tr key={e.seq}>
                  <td>{e.seq}</td>
                  <td>{e.ts}</td>
                  <td>{e.type}</td>
                  <td>{or.replaying ? `Replay (${e.label})` : e.label}</td>
                </tr>
              ))}
          </tbody>
        </table>
      ) : (
        <p className="hint">{T.evidenceNone}</p>
      )}
      <h3 className="sub">{T.evidenceLinks}</h3>
      <ul className="plain-list">
        <li>
          <a href={`${REPO_URL}/blob/main/KIRO-MAP.md`} target="_blank" rel="noopener noreferrer">
            {T.linkKiroMap}
          </a>
        </li>
        <li>
          <a href={`${REPO_URL}/blob/main/docs/PBT-COUNTEREXAMPLES.md`} target="_blank" rel="noopener noreferrer">
            {T.linkPbtCe}
          </a>
        </li>
      </ul>
    </>
  );
}

function CatalogTab() {
  return (
    <>
      <table className="catalog">
        <caption>{T.catalogTitle}</caption>
        <thead>
          <tr>
            <th scope="col">{T.catalogTransform}</th>
            <th scope="col">{T.catalogStatus}</th>
          </tr>
        </thead>
        <tbody>
          {CATALOG_ROWS.map(([t, s]) => (
            <tr key={t}>
              <td>{t}</td>
              <td>{s}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <p className="hint">{T.catalogNote}</p>
    </>
  );
}

export function Drawer({ or, evidence, control }: { readonly or: OperatingRoom; readonly evidence: Evidence; readonly control: DrawerControl }) {
  const { open, tab, setOpen, setTab, focusSeq } = control;
  const toggleRef = useRef<HTMLButtonElement>(null);
  const tabRefs = useRef<Partial<Record<TabKey, HTMLButtonElement | null>>>({});
  const focused = useRef(0);
  const base = useId();

  // Opened from another region: move focus to the requested tab once (focus also scrolls it into view).
  useEffect(() => {
    if (focusSeq === focused.current) return;
    focused.current = focusSeq;
    tabRefs.current[tab]?.focus();
  }, [focusSeq, tab]);

  const onTabKey = (e: KeyboardEvent<HTMLButtonElement>) => {
    const i = TABS.findIndex((t) => t.key === tab);
    let next = i;
    if (e.key === "ArrowRight") next = (i + 1) % TABS.length;
    else if (e.key === "ArrowLeft") next = (i - 1 + TABS.length) % TABS.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = TABS.length - 1;
    else return;
    e.preventDefault();
    const key = TABS[next]?.key ?? "probe";
    setTab(key);
    tabRefs.current[key]?.focus();
  };

  const onDrawerKey = (e: KeyboardEvent<HTMLDivElement>) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      setOpen(false);
      toggleRef.current?.focus();
    }
  };

  return (
    <section className={open ? "card drawer drawer--open" : "card drawer"} data-primary-object="drawer" aria-labelledby={`${base}-toggle`}>
      <button
        ref={toggleRef}
        id={`${base}-toggle`}
        type="button"
        className="drawer-toggle"
        aria-expanded={open}
        aria-controls={`${base}-body`}
        onClick={() => {
          setOpen(!open);
        }}
      >
        <span aria-hidden="true">{open ? "▾" : "▸"}</span> {T.drawerToggle}: {TABS.map((t) => t.label).join(" · ")}
      </button>
      {/* The Escape handler closes the drawer from any control inside it; the controls themselves are focusable. */}
      {/* eslint-disable-next-line jsx-a11y/no-static-element-interactions */}
      <div id={`${base}-body`} className="drawer-body" hidden={!open} onKeyDown={onDrawerKey}>
        <div role="tablist" aria-label={T.drawerTabs} className="tabs">
          {TABS.map((t) => (
            <button
              key={t.key}
              ref={(el) => {
                tabRefs.current[t.key] = el;
              }}
              id={`${base}-tab-${t.key}`}
              type="button"
              role="tab"
              aria-selected={tab === t.key}
              aria-controls={`${base}-panel-${t.key}`}
              tabIndex={tab === t.key ? 0 : -1}
              onClick={() => {
                setTab(t.key);
              }}
              onKeyDown={onTabKey}
            >
              {t.label}
            </button>
          ))}
        </div>
        {TABS.map((t) => (
          <div key={t.key} id={`${base}-panel-${t.key}`} role="tabpanel" aria-labelledby={`${base}-tab-${t.key}`} hidden={tab !== t.key} tabIndex={0} className="tabpanel">
            {t.key === "probe" ? <ProbeTab or={or} /> : t.key === "cheat" ? <CheatTab or={or} /> : t.key === "evidence" ? <EvidenceTab or={or} evidence={evidence} /> : <CatalogTab />}
          </div>
        ))}
      </div>
    </section>
  );
}
