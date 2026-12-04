/**
 * Every user-facing string of the Operating Room. Wording is binding (§0.3, §14.3): `npm run lint` runs
 * `scripts/vocab-lint.mjs`, which refuses forbidden wording anywhere in `src/` and checks that the required
 * sentences below are present verbatim.
 */
import type { EventLabel, Tier } from "./contracts";
import type { ModeChip, Screen, StepKey } from "./state/selectors";

export const TIER_NAME: Readonly<Record<Tier, string>> = { NORMALIZE: "Normalize", BLOCK: "Block", REFUSE: "Refuse" };

export const SCREEN_NAME: Readonly<Record<Screen, string>> = {
  S0: "Start",
  S1: "Incident",
  S2: "Evidence",
  S3: "Dry run",
  S4: "Grafted",
  S6: "Retired",
  E1: "Counterexample",
  E2: "Veto",
  E3: "Breaker",
};

export const STEP_NAME: Readonly<Record<StepKey, string>> = {
  break: "Break",
  detect: "Detect",
  plan: "Plan",
  verify: "Verify",
  dry_run: "Dry run",
  approve: "Approve",
  graft: "Graft",
  retire: "Retire",
};

export const MODE_NAME: Readonly<Record<ModeChip, string>> = { OFF: "OFF", "Dry run": "Dry run", Enforcing: "Enforcing", Retired: "Retired" };

export const LABEL_HELP: Readonly<Record<EventLabel, string>> = {
  Live: "computed now",
  Recorded: "cached certificate",
  Replay: "recorded session",
};

export const T = {
  appTitle: "WireGraft Operating Room",
  skipToPanel: "Skip to the context panel",

  // Header strip
  modeLabel: "Mode",
  timelineLabel: "Mitigation timeline",
  affected: "Affected clients",
  unaffected: "Unaffected clients",
  kpiWindow: "10 s window",
  kpiNoData: "no data yet",
  kpiDefinition: "Success = upstream 2xx and Accepted. Affected = the drift generator's client label; Unaffected = all other requests on the guarded route.",
  stepDone: "done",
  stepCurrent: "in progress",
  stepPending: "not started",
  stepNotSeen: "not in this run",
  stepRecorded: "Recorded",
  stepHuman: "human step, no time budget",
  overBudget: "over budget",
  budgetMax: (s: number) => `budget ≤ ${String(s)} s`,
  budgetRetire: (s: number) => `budget ≤ ${String(s)} s up to the weighted flip; the healthy canary after the flip is not counted`,
  budgetTarget: (s: number) => `target ${String(s)} s`,
  seconds: (s: number) => `${String(s)} s`,

  // Room
  room: "Room",
  pairingCode: "Pairing code",
  pairingHelp: "A Crew demo approval for this room must include this code.",
  idleTimeout: "Idle timeout",
  sessionCap: "Session cap",
  leaveRoom: "Leave",
  streamState: {
    connecting: "Event stream: connecting",
    open: "Event stream: connected",
    reconnecting: "Event stream: reconnecting",
    stopped: "Event stream: stopped",
  },
  roomEnded: {
    idle: "The room session ended after 10 minutes without room events.",
    cap: "The room session reached its 30-minute cap.",
    left: "You left the room. Its token was dropped from this page.",
    token: "The room token is no longer accepted. Claim a new room or watch the replay.",
  },

  // Stage
  stageTitle: "Affected vs Unaffected success",
  stageEmpty: "No KPI samples in the event stream yet.",
  stageMarkers: "Event markers",
  legendAffected: "Affected (solid line)",
  legendUnaffected: "Unaffected (dashed line)",

  // Replay
  replayBanner: "REPLAY",
  replayOf: (title: string) => `Replay of ${title}`,
  replayFixture: "Sample event log for UI development; not a recorded run.",
  replayRecorded: (at: string | null, commit: string | null) => `Recorded run${at ? ` from ${at}` : ""}${commit ? `, commit ${commit}` : ""}.`,
  replayPlay: "Play",
  replayPause: "Pause",
  replayBack: "Previous event",
  replayForward: "Next event",
  replayScrub: "Replay position",
  replaySpeed: "Speed",
  replayPosition: (i: number, n: number) => `Event ${String(i)} of ${String(n)}`,
  replayIssues: (n: number) => `${String(n)} line(s) of the log were skipped because they do not match sse-event.json.`,
  replayExit: "Exit replay",
  replayChoose: "Choose a recorded event log",
  replayNone: "No event logs are published next to this page yet.",
  replayLocal: "Open a local .jsonl event log",
  replayLoading: "Loading the replay…",

  // S0
  startRunTile: "Run the incident",
  startRunBody: "Claim a sandbox room and start simulated client drift against our test backend.",
  startReplayTile: "Watch replay",
  startReplayBody: "Play a recorded event log, labeled REPLAY. Works when the sandbox is down.",
  startAction: "Start",
  sandboxChecking: "Checking whether the sandbox is reachable…",
  sandboxUnavailable: "The sandbox is not reachable from this page (static hosting or the VPS is down). Watch the replay instead.",

  // S1
  incidentTitle: "Incident",
  incidentScenario: "Scenario",
  incidentFeatures: "Typed features",
  incidentRoute: "Route",
  incidentPointer: "Quoted integer at",
  incidentRateBefore: "Rejected before",
  incidentRateNow: "Rejected now",
  incidentRequests: "Requests in window",
  incidentShare: "Share with this feature",
  incidentNoFeatures: "The incident engine has not reported typed features yet.",
  planAction: "Plan",
  planAuto: "Runs outside this page: in the sandbox the pre-certified catalog graft is used; in a builder run the agent proposes the IR. The tier is computed by a pure function.",

  // S2
  evidenceTitle: "Certificate summary",
  niidLine: (nIid: number, bound: string, d: number, r: number) =>
    `0 counterexamples in ${String(nIid)} independent generated cases (95% upper bound ≈ ${bound}), plus ${String(d)} directed and ${String(r)} corpus cases (no bound)`,
  matrix: "Encoding and framing matrix",
  matrixCells: (passed: number, rejects: number) => `${String(passed)} cells passed, ${String(rejects)} rejected by Envoy`,
  parsers: "Parsers checked",
  abiPath: "Interpreter ABI path",
  abiPathValue: (p: string) => (p === "R" ? "R (raw ABI)" : p === "S" ? "S (SDK)" : p),
  backend: "Backend",
  certNotBefore: "Certificate valid from",
  certHash: "Certificate SHA-256",
  certLoading: "Loading the certificate…",
  certUnavailable: "Certificate not available",
  certNotBundled: "This replay does not bundle the certificate.",
  startDryRunAction: "Start dry run",
  startDryRunAuto: "Starts automatically in the sandbox: Auto dry run (demo), the demo profile's automatic A1 approval.",

  // S3
  dryRunTitle: "Dry run on live traffic (nothing changed)",
  dryWindow: "Window",
  dryRequests: "Requests seen",
  dryWouldAct: "Would act",
  dryVetoes: "Vetoes",
  dryHealthy: "Healthy accepted",
  dryUndetermined: "Undetermined + aborted",
  dryVMin: "v_min",
  dryTMin: "t_min",
  dryWaiting: "Waiting for",
  dryEvidenceInvalid: (pm: number) => `Evidence invalid: undetermined + aborted = ${String(pm)}/1000`,
  approveAction: "Approve",
  approveWaiting: "Enabled when the controller reports that the promotion rule holds (promotion_ready).",
  approveReady: "The controller reports that the promotion rule holds. Review the approval card.",
  approveReplay: "Replay: approvals are disabled.",
  approveNoRoom: "Approvals need this page's sandbox room.",

  // Approval card (§11.4)
  approvalTitle: (tier: string, method: string, path: string, ttl: string) => ({ before: `Approve graft: ${tier} `, code: `${method} ${path}`, after: ` (expires ${ttl})` }),
  approvalBehavior: "Behavior",
  approvalByteDiff: "Byte diff (catalog demo vector)",
  approvalNiid: "Verification",
  approvalDryRun: "Dry-run record",
  approvalWindow: (s: number) => `window ${String(s)} s`,
  approvalWouldAct: (n: number) => `would act ${String(n)}`,
  approvalVetoes: (n: number) => `vetoes ${String(n)}`,
  approvalHealthy: (m: string, t: string, n: number) => `healthy accepted ${String(n)} (${m} ${t})`,
  approvalTraffic: (t: string) => `traffic: ${t}`,
  noHarm: "Dry run shows no harm, not efficacy.",
  ttl: "TTL",
  ttlValue: (expiresAt: string) => `Expires at ${expiresAt}. The graft turns itself off then.`,
  demoApproval: "Demo approval (unauthenticated session)",
  pairingIncluded: (code: string) => `Includes this room's pairing code ${code}.`,
  approveButton: "Approve",
  rejectButton: "Reject",
  approvalSending: "Sending the approval…",
  approvalAccepted: (status: number, state: string | null) => `Accepted by wg-api (${String(status)})${state ? `: ${state}` : ""}. Waiting for the activation events.`,
  approvalRejected: "Rejected in this browser. Nothing was sent; the graft stays in the dry run until it expires.",
  approvalLoading: "Loading the certificate and the promotion record…",
  approvalBlocked: "The approval cannot be built from the evidence on this card.",
  hashChecked: "SHA-256 of the payload checked in this browser. Signatures are checked by the controller (Layer 2).",

  // S4
  graftedTitle: "Fix live traffic",
  byteDiffCaption: "2 bytes removed. Request JSON semantics unchanged; framing headers adjusted per I-3.",
  byteDiffBefore: "Before",
  byteDiffAfter: "After",
  byteDiffRemoved: "removed byte",
  canaryTitle: "Canary trio",
  canaryHealthy: "Healthy",
  canaryDrift: "Drift",
  canaryNearMiss: "Near miss",
  canaryNone: "No canary result yet.",
  activationTitle: "Activation",
  activationState: {
    idle: "idle",
    pushing: "pushing the configuration",
    workers_ready: "all workers configured",
    canary: "running canaries",
    active: "active",
    rolled_back: "rolled back",
  },
  workers: (k: number, n: number) => `${String(k)} of ${String(n)} workers configured`,
  retireAction: "Retire",
  retireStarted: "Retire probe running.",
  retireProgress: (k: number, of: number) => `${String(k)} of ${String(of)} consecutive probes accepted both vectors`,
  retireFlipped: (key: string, w: number) => `${key} = ${String(w)}: backend-fixed now takes the traffic`,
  retireAborted: (why: string) => `Retire aborted: ${why}`,

  // S6
  retiredTitle: "Retired",
  expiredTitle: "Graft expired",
  revokedTitle: "Graft revoked",
  retiredBackend: "backend-fixed active",
  retiredProbe: "Retire probe",
  retiredProbeValue: (k: number, of: number) => `k = ${String(k)} of ${String(of)} consecutive probes × two vectors accepted directly`,
  retiredUnloaded: "Graft unloaded to wg-passthrough",
  retiredLedger: "Ledger",
  retiredLedgerValue: "The controller reported RETIRED. The ledger itself is not exposed by the public API.",
  endedReason: "Reason",
  resetAction: "Reset room",
  resetHelp: "Starts a new run in the same room session.",

  // E1–E3
  ceTitle: "Counterexample",
  ceProperty: "Property",
  ceMode: "Mode",
  ceInput: "Shrunk input",
  ceNote: "Note",
  ceSeed: "Seed",
  noGraftPossible: "No graft possible",
  vetoTitle: "Veto",
  upstreamDisagreed: (v: number) => `Upstream disagreed: ${String(v)}`,
  vetoFeatures: "Typed features of vetoed requests",
  vetoNoFeatures: "The veto event carries no typed features.",
  breakerTitle: "Breaker",
  breakerTripped: (reason: string) => `Breaker tripped: ${reason}`,
  breakerNoReason: "no reason given",
  backAction: "Back",

  // Tier overlay
  tierOverlay: (tier: string) => `tier = ${tier} (computed)`,

  // Drawer
  drawerToggle: "Drawer",
  drawerTabs: "Drawer tabs",
  tabProbe: "Probe",
  tabCheat: "Try to cheat",
  tabEvidence: "Evidence",
  tabCatalog: "Catalog",

  probeBody: "Request body (JSON)",
  probeBytes: (n: number) => `${String(n)} bytes`,
  probeInvalid: (why: string) => `Not a JSON object: ${why}`,
  probeTooLarge: "The body is larger than 16 KiB.",
  probeRun: "Run probe",
  probeApiNote:
    "This wg-api build's /probe takes no request body: it sends the controller's canary trio (healthy, drift, near miss) through the room's Envoy and compares each response with envoy-ref. Sending this edited body needs a wg-api change [VERIFY-BUILD].",
  probeNoBytes: "Upstream bytes from envoy-graft and envoy-ref are not returned by this wg-api build [VERIFY-BUILD].",
  probeResult: "Result",
  probeNeedsRoom: "The probe needs this page's sandbox room after Start.",
  verdictPass: "pass",
  verdictFail: "fail",
  verdictNone: "no result",

  cheatIntro: "Asks the controller to activate a REFUSE graft. The answer is the controller's real Layer 2 response.",
  cheatRun: "Try to cheat",
  cheatResult: (status: number, code: string) => `HTTP ${String(status)} ${code}`,
  cheatCheck: (n: number) => `Layer 2 check ${String(n)}`,
  cheatOutsideGate: "Rejected outside Layer 2 (check 0)",
  cheatEvents: "Rejections reported on the event stream",
  cheatNeedsRoom: "Try to cheat needs this page's sandbox room after Start.",

  evidenceCert: "Graft certificate (DSSE)",
  evidencePromotion: "Promotion record (DSSE)",
  evidencePayloadType: "payloadType",
  evidenceKeyids: "Signature key ids",
  evidenceNone: "No envelope referenced by the event stream yet.",
  evidenceTail: "Event log tail (not the signed ledger)",
  evidenceLedger: "The signed ledger is not exposed by the public API.",
  evidenceLinks: "Project records",
  linkKiroMap: "KIRO-MAP.md (Kiro feature evidence)",
  linkPbtCe: "PBT counterexample register (PBT-CE)",

  catalogTitle: "Normalizer catalog",
  catalogTransform: "Transform",
  catalogStatus: "Status",
  catalogNote: "A transform enters the catalog only with a value-preservation property, PBT evidence, a parser differential, and human review.",

  // Errors from actions
  errorPrefix: "Error",
  apiError: (status: number, code: string, detail: string) => `${status > 0 ? `HTTP ${String(status)} ` : ""}${code}${detail ? `: ${detail}` : ""}`,
  roomBusy: "The sandbox room is in use. Watch the replay, or try again later.",
  roomPerIp: "This address already holds an active room token (one room per IP for up to 15 minutes). Watch the replay meanwhile.",
  noSandbox: "This deployment has no sandbox.",
  invalidEvents: (n: number) => `${String(n)} event(s) were dropped because they do not match sse-event.json.`,
} as const;

export const CATALOG_ROWS: readonly (readonly [string, string])[] = [
  ["int_from_lexical (quoted canonical integer → integer, value-preserving)", "Shipped (MUST)"],
  ["bool_from_lexical (\"true\"/\"false\" → boolean)", "COULD"],
  ["Numeric string with fraction for type: number", "ROADMAP"],
  ["Enum case normalization, default injection, clamping, trimming", "Never (Class C)"],
];

/** The catalog graft's demo vector (§14.5: the Probe is pre-filled with it). */
export const DEMO_BODY_BEFORE = '{"limit":"25"}';
export const DEMO_BODY_AFTER = '{"limit":25}';
