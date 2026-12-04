import { describe, expect, it } from "vitest";

import { CATALOG_ROWS, LABEL_HELP, MODE_NAME, SCREEN_NAME, STEP_NAME, T, TIER_NAME } from "./strings";
import { forbiddenIn } from "./test/vocab";

/** Every string the UI can show, with functions called on sample arguments. */
function allStrings(): string[] {
  const out: string[] = [];
  const visit = (v: unknown) => {
    if (typeof v === "string") out.push(v);
    else if (typeof v === "function") {
      const r: unknown = (v as (...a: unknown[]) => unknown)("Normalize", "POST", "/api/v1/items", "24h", 3, 4);
      const r2: unknown = (v as (...a: unknown[]) => unknown)(3, 4, 5, 6);
      visit(r);
      visit(r2);
    } else if (v && typeof v === "object") Object.values(v).forEach(visit);
  };
  visit(T);
  visit([CATALOG_ROWS, LABEL_HELP, MODE_NAME, SCREEN_NAME, STEP_NAME, TIER_NAME]);
  return out;
}

describe("UI vocabulary (§0.3)", () => {
  it("no UI string uses forbidden wording", () => {
    for (const s of allStrings()) expect(forbiddenIn(s), s).toEqual([]);
  });

  it("the required sentences are exact", () => {
    expect(T.dryRunTitle).toBe("Dry run on live traffic (nothing changed)");
    expect(T.graftedTitle).toBe("Fix live traffic");
    expect(T.byteDiffCaption).toBe("2 bytes removed. Request JSON semantics unchanged; framing headers adjusted per I-3.");
    expect(T.noHarm).toBe("Dry run shows no harm, not efficacy.");
    expect(T.demoApproval).toBe("Demo approval (unauthenticated session)");
    expect(T.tierOverlay(TIER_NAME.NORMALIZE)).toBe("tier = Normalize (computed)");
    expect(T.upstreamDisagreed(2)).toBe("Upstream disagreed: 2");
    const t = T.approvalTitle("Normalize", "POST", "/api/v1/items", "24h");
    expect(`${t.before}${t.code}${t.after}`).toBe("Approve graft: Normalize POST /api/v1/items (expires 24h)");
  });

  it("the N_iid line states the bound only for the i.i.d. cases", () => {
    expect(T.niidLine(10000, "3/10000", 412, 57)).toBe(
      "0 counterexamples in 10000 independent generated cases (95% upper bound ≈ 3/10000), plus 412 directed and 57 corpus cases (no bound)",
    );
  });

  it("the lint patterns catch the wording they target", () => {
    for (const bad of ["formal proof", "zero regression guaranteed", "matches stock Envoy", "success %", "5xx → 0%", "live outage", "2 bytes removed. Nothing else changed.", "4-eyes approval", "the AI fixed it", "zero changes"]) {
      expect(forbiddenIn(bad), bad).not.toEqual([]);
    }
  });
});
