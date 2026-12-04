/**
 * Evidence documents named by the event stream. The view (state, tier, promotion readiness) comes only
 * from events; events name the graft certificate (`certified.detail.cert_sha256`) and the promotion record
 * (`promotion_ready.detail.promotion_record_sha256`) by hash, and this hook fetches those exact documents to
 * show their content and to bind the approval to them.
 *
 * Live: `GET /api/v1/certs/{sha256}` and `GET /api/v1/grafts/{graft_id}`. Replay: `replay/certs/<sha256>.json`
 * next to the bundle, when the replay publisher bundled it.
 */
import { useEffect, useMemo, useRef, useState } from "react";

import type { GraftView, WgApiClient } from "../api/client";
import { decodeGraftCert, decodePromotionRecord, type DecodedEnvelope, type DecodeResult } from "../api/dsse";
import type { GraftEvidence, PromotionRecord } from "../contracts";
import type { RoomView } from "../state/view";
import { T } from "../strings";
import { IDLE, LOADING, type Loadable } from "./loadable";

export interface Evidence {
  readonly cert: Loadable<DecodedEnvelope<GraftEvidence>>;
  readonly promotion: Loadable<DecodedEnvelope<PromotionRecord>>;
  readonly graft: Loadable<GraftView>;
}

type Fetched = { readonly ok: true; readonly value: unknown } | { readonly ok: false; readonly reason: string };
type Fetcher = (sha: string) => Promise<Fetched>;

function useEnvelope<P>(sha: string | null, fetcher: Fetcher, decode: (env: unknown, sha: string) => Promise<DecodeResult<P>>): Loadable<DecodedEnvelope<P>> {
  const [state, setState] = useState<{ sha: string; fetcher: Fetcher | null; value: Loadable<DecodedEnvelope<P>> }>({ sha: "", fetcher: null, value: IDLE });
  const cache = useRef(new WeakMap<Fetcher, Map<string, Loadable<DecodedEnvelope<P>>>>());

  useEffect(() => {
    if (sha === null) return;
    let byFetcher = cache.current.get(fetcher);
    if (!byFetcher) {
      byFetcher = new Map();
      cache.current.set(fetcher, byFetcher);
    }
    const store = byFetcher;
    const hit = store.get(sha);
    if (hit) {
      setState({ sha, fetcher, value: hit });
      return;
    }
    const alive: { current: boolean } = { current: true };
    setState({ sha, fetcher, value: LOADING });
    void (async () => {
      const r = await fetcher(sha);
      let value: Loadable<DecodedEnvelope<P>>;
      if (r.ok) {
        const d = await decode(r.value, sha);
        value = d.ok ? { state: "ok", value: d.value } : { state: "error", reason: d.reason };
      } else {
        value = { state: "error", reason: r.reason };
      }
      if (value.state === "ok") store.set(sha, value);
      if (alive.current) setState({ sha, fetcher, value });
    })();
    return () => {
      alive.current = false;
    };
  }, [sha, fetcher, decode]);

  if (sha === null) return IDLE;
  return state.sha === sha && state.fetcher === fetcher ? state.value : LOADING;
}

function useGraftView(graftId: string | null, api: WgApiClient): Loadable<GraftView> {
  const [state, setState] = useState<{ id: string; value: Loadable<GraftView> }>({ id: "", value: IDLE });
  useEffect(() => {
    if (graftId === null) return;
    const alive: { current: boolean } = { current: true };
    setState({ id: graftId, value: LOADING });
    void api.getGraft(graftId).then((r) => {
      if (alive.current) {
        setState({ id: graftId, value: r.ok ? { state: "ok", value: r.value } : { state: "error", reason: T.apiError(r.error.status, r.error.code, r.error.detail) } });
      }
    });
    return () => {
      alive.current = false;
    };
  }, [graftId, api]);
  if (graftId === null) return IDLE;
  return state.id === graftId ? state.value : LOADING;
}

export function useEvidence(view: RoomView, replaying: boolean, api: WgApiClient, assetBase: string, fetchImpl?: typeof fetch): Evidence {
  const fetcher = useMemo<Fetcher>(() => {
    if (!replaying) {
      return async (sha) => {
        const r = await api.getEnvelope(sha);
        return r.ok ? { ok: true, value: r.value } : { ok: false, reason: T.apiError(r.error.status, r.error.code, r.error.detail) };
      };
    }
    const doFetch = fetchImpl ?? fetch;
    return async (sha) => {
      try {
        const res = await doFetch(`${assetBase}replay/certs/${sha}.json`, { cache: "no-store", credentials: "omit" });
        if (!res.ok) return { ok: false, reason: T.certNotBundled };
        return { ok: true, value: JSON.parse(await res.text()) as unknown };
      } catch {
        return { ok: false, reason: T.certNotBundled };
      }
    };
  }, [replaying, api, assetBase, fetchImpl]);

  const cert = useEnvelope(view.cert?.sha256 ?? null, fetcher, decodeGraftCert);
  const promotion = useEnvelope(view.promotion?.sha256 ?? null, fetcher, decodePromotionRecord);
  const graft = useGraftView(replaying ? null : view.graftId, api);
  return { cert, promotion, graft };
}
