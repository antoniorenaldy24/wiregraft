#!/usr/bin/env node
// Writes public/replay/sample-sandbox-run.jsonl: a HAND-WRITTEN sample event log for UI development and
// tests. It follows the event shapes wg-controller emits (crates/wg-controller/src/controller.rs) for one
// sandbox room run, but it is not a recorded run: its hashes are placeholders and its KPI numbers are
// invented. The replay manifest marks it `"source": "fixture"` and the UI says so on screen.
//
// Recorded runs are published with `npm run replay:publish` instead.

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const ROOM = "room-1:7f3a9c21";
const GRAFT = "graft-20261203-001";
const CERT = "1111111111111111111111111111111111111111111111111111111111111111";
const PROMO = "2222222222222222222222222222222222222222222222222222222222222222";
const T0 = Date.parse("2026-12-03T10:15:00Z");

const events = [];
const at = (s) => new Date(T0 + s * 1000).toISOString().replace(".000Z", "Z");
const kpi = (a, an, u, un) => ({ affected: { success: a, n: an }, unaffected: { success: u, n: un } });
function ev(s, type, fields = {}) {
  events.push({ seq: events.length, ts: at(s), room_session: ROOM, type, ...fields, label: fields.label ?? "Live" });
}

ev(0, "incident", { detail: { scenario: "simulated client drift against our test backend" }, kpi: kpi(0.31, 96, 0.99, 216) });
ev(0, "certified", { graft_id: GRAFT, tier: "NORMALIZE", detail: { cert_sha256: CERT }, label: "Recorded" });
ev(0, "approved", { graft_id: GRAFT, mode: "OBSERVE", detail: { phase: "ENTER_OBSERVE", class: "auto_demo" } });
ev(0, "activation", { graft_id: GRAFT, mode: "OBSERVE", activation: { state: "pushing", k: 0, n: 2 } });
events.push({
  seq: events.length,
  ts: at(1),
  room_session: null,
  type: "incident",
  detail: { route_id: "items_post", rate_before_per_mille: 10, rate_now_per_mille: 690, requests: 312, feature: { quoted_int_at: "/limit" }, share_per_mille: 940 },
  label: "Live",
});
ev(1, "activation", { graft_id: GRAFT, mode: "OBSERVE", activation: { state: "workers_ready", k: 2, n: 2 } });
ev(1, "canary", { graft_id: GRAFT, mode: "OBSERVE", breaker: { state: "armed", last_canary: "pass" }, detail: { healthy: true, drift: true, near_miss: true } });
ev(1, "activation", { graft_id: GRAFT, mode: "OBSERVE", activation: { state: "active", k: 2, n: 2 } });
for (let w = 2; w <= 20; w += 2) {
  const seen = w * 16;
  const wouldAct = Math.round(seen * 0.3);
  const waiting = [];
  if (w < 20) waiting.push(`window ${w} s < T_min 20 s`);
  if (wouldAct < 30) waiting.push(`would_act_decided ${wouldAct} < V_min 30`);
  ev(w + 1, "observe_tick", {
    graft_id: GRAFT,
    mode: "OBSERVE",
    window_s: w,
    requests_seen: seen,
    would_act: wouldAct,
    vetoes: 0,
    accepted_not_acted: seen - wouldAct - 1,
    undetermined: 1,
    aborted: 0,
    v_min: 30,
    t_min: 20,
    ttl_remaining_s: 86400 - w,
    kpi: kpi(0.3 + (w % 4) * 0.005, 96, 0.99, 216),
    ...(waiting.length ? { detail: { waiting_for: waiting } } : {}),
  });
}
ev(22, "promotion_ready", { graft_id: GRAFT, mode: "OBSERVE", detail: { promotion_record_sha256: PROMO, note: "The dry run shows no harm; it does not show efficacy." } });
ev(30, "approved", { graft_id: GRAFT, mode: "ENFORCE", detail: { phase: "PROMOTE_ENFORCE", class: "sandbox_demo" } });
ev(30, "activation", { graft_id: GRAFT, mode: "ENFORCE", activation: { state: "pushing", k: 0, n: 2 } });
ev(31, "activation", { graft_id: GRAFT, mode: "ENFORCE", activation: { state: "workers_ready", k: 2, n: 2 } });
ev(31, "canary", { graft_id: GRAFT, mode: "ENFORCE", breaker: { state: "armed", last_canary: "pass" }, detail: { healthy: true, drift: true, near_miss: true }, kpi: kpi(0.42, 97, 0.99, 214) });
ev(31, "activation", { graft_id: GRAFT, mode: "ENFORCE", activation: { state: "active", k: 2, n: 2 } });
ev(35, "cheat_rejected", { detail: { status: 403, code: "TIER_MISMATCH", check: 2 } });
ev(36, "canary", { graft_id: GRAFT, mode: "ENFORCE", breaker: { state: "armed", last_canary: "pass" }, detail: { healthy: true, drift: true, near_miss: true }, kpi: kpi(0.97, 95, 0.99, 217) });
ev(41, "canary", { graft_id: GRAFT, mode: "ENFORCE", breaker: { state: "armed", last_canary: "pass" }, detail: { healthy: true, drift: true, near_miss: true }, kpi: kpi(0.99, 96, 0.99, 216) });
ev(45, "retire_progress", { graft_id: GRAFT, detail: { k: 0, of: 3 } });
ev(46, "retire_progress", { graft_id: GRAFT, detail: { k: 1, of: 3, probe: "accepted" } });
ev(47, "retire_progress", { graft_id: GRAFT, detail: { k: 2, of: 3, probe: "accepted" } });
ev(48, "retire_progress", { graft_id: GRAFT, detail: { k: 3, of: 3, probe: "accepted" } });
ev(48, "retire_progress", { graft_id: GRAFT, detail: { flipped: "wg.retire.items_post.backend_fixed", weight: 100 } });
ev(51, "canary", { graft_id: GRAFT, mode: "ENFORCE", breaker: { state: "armed", last_canary: "pass" }, detail: { healthy: true, drift: true, near_miss: true }, kpi: kpi(0.99, 96, 0.99, 215) });
ev(58, "ungraft", { graft_id: GRAFT, mode: "OFF", detail: { reason: "retire: upstream fixed" } });
ev(58, "retired", { graft_id: GRAFT, mode: "OFF", detail: { reason: "upstream_fixed" } });

const out = path.join(root, "public", "replay", "sample-sandbox-run.jsonl");
fs.mkdirSync(path.dirname(out), { recursive: true });
fs.writeFileSync(out, events.map((e) => JSON.stringify(e)).join("\n") + "\n");
console.log(`wrote ${path.relative(root, out)} (${events.length} events)`);
