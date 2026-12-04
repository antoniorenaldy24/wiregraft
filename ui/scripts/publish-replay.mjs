#!/usr/bin/env node
// Publish a recorded event log as a static replay (REQ-U-09, task 10). The log is copied next to the bundle
// (public/replay/), listed first in public/replay/index.json, and served by any static host, so the replay
// works when the VPS is down.
//
// usage:
//   npm run replay:publish -- <events.jsonl> --title "<title>" [--recorded-at <utc>] [--commit <sha>]
//                             [--name <file.jsonl>] [--cert <envelope.json>]... [--out <dir>]
//
// Every line must validate against schemas/sse-event.json and `seq` must increase strictly; any failure
// publishes nothing. `--cert` takes graft-cert or promotion-record DSSE envelopes (as served by
// GET /api/v1/certs/{sha256}); each is validated, its payload hashed, and stored as certs/<sha256>.json.

import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

import Ajv2020 from "ajv/dist/2020.js";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const schemaDir = path.resolve(root, "..", "schemas");
let outDir = path.join(root, "public", "replay");
const ID = "https://wiregraft.dev/schemas/";
const FILE = /^[A-Za-z0-9][A-Za-z0-9._-]{0,120}\.jsonl$/;

function fail(msg) {
  console.error(`replay:publish: ${msg}`);
  process.exit(1);
}

function args(argv) {
  const out = { log: null, title: null, recordedAt: null, commit: null, name: null, certs: [] };
  for (let i = 0; i < argv.length; i += 1) {
    const a = argv[i];
    const next = () => {
      const v = argv[i + 1];
      if (v === undefined) fail(`${a} needs a value`);
      i += 1;
      return v;
    };
    if (a === "--title") out.title = next();
    else if (a === "--recorded-at") out.recordedAt = next();
    else if (a === "--commit") out.commit = next();
    else if (a === "--name") out.name = next();
    else if (a === "--cert") out.certs.push(next());
    else if (a === "--out") outDir = path.resolve(next());
    else if (a.startsWith("--")) fail(`unknown option ${a}`);
    else if (out.log === null) out.log = a;
    else fail(`unexpected argument ${a}`);
  }
  if (!out.log) fail("give the event log (.jsonl) to publish");
  if (!out.title || out.title.length > 200) fail("--title is required (at most 200 characters)");
  return out;
}

function ajv() {
  const a = new Ajv2020({ strictSchema: true, strictTypes: false, strictRequired: false, allErrors: false });
  a.addFormat("date-time", /^\d{4}-\d{2}-\d{2}[Tt]\d{2}:\d{2}:\d{2}(\.\d+)?([Zz]|[+-]\d{2}:\d{2})$/);
  for (const n of ["graft-ir.v2.json", "sse-event.json", "approval.json", "graft-cert.json", "promotion-record.json"]) {
    a.addSchema(JSON.parse(fs.readFileSync(path.join(schemaDir, n), "utf8")));
  }
  return a;
}

function main() {
  const o = args(process.argv.slice(2));
  const v = ajv();
  const event = v.getSchema(`${ID}sse-event.json`);
  const text = fs.readFileSync(o.log, "utf8");
  const lines = text.split(/\r?\n/).filter((l) => l.trim() !== "");
  if (lines.length === 0) fail("the log is empty");
  let last = -1;
  lines.forEach((line, i) => {
    let e;
    try {
      e = JSON.parse(line);
    } catch {
      fail(`line ${i + 1}: not JSON`);
    }
    if (!event(e)) fail(`line ${i + 1}: does not match sse-event.json: ${v.errorsText(event.errors)}`);
    if (e.seq <= last) fail(`line ${i + 1}: seq ${e.seq} does not increase`);
    if (/room_token|authorization|bearer /i.test(line)) fail(`line ${i + 1}: looks like it carries a credential; refusing to publish`);
    last = e.seq;
  });

  const certsOut = path.join(outDir, "certs");
  const certFiles = [];
  for (const c of o.certs) {
    const env = JSON.parse(fs.readFileSync(c, "utf8"));
    const kind = env.payloadType === "application/vnd.wiregraft.promotion-record.v1+json" ? "promotion-record" : "graft-cert";
    const envCheck = v.getSchema(`${ID}${kind}.json`);
    if (!envCheck(env)) fail(`${c}: does not match ${kind}.json: ${v.errorsText(envCheck.errors)}`);
    const bytes = Buffer.from(env.payload, "base64");
    const payloadCheck = v.getSchema(`${ID}${kind}.json#/$defs/${kind === "graft-cert" ? "GraftEvidence" : "PromotionRecord"}`);
    if (!payloadCheck(JSON.parse(bytes.toString("utf8")))) fail(`${c}: payload does not match ${kind}.json#/$defs: ${v.errorsText(payloadCheck.errors)}`);
    const sha = crypto.createHash("sha256").update(bytes).digest("hex");
    certFiles.push([sha, JSON.stringify(env, null, 2) + "\n"]);
  }

  const name = o.name ?? path.basename(o.log);
  if (!FILE.test(name)) fail(`file name ${name} must match ${FILE}`);
  fs.mkdirSync(outDir, { recursive: true });
  fs.writeFileSync(path.join(outDir, name), lines.join("\n") + "\n");
  if (certFiles.length) fs.mkdirSync(certsOut, { recursive: true });
  for (const [sha, body] of certFiles) fs.writeFileSync(path.join(certsOut, `${sha}.json`), body);

  const indexPath = path.join(outDir, "index.json");
  const index = fs.existsSync(indexPath) ? JSON.parse(fs.readFileSync(indexPath, "utf8")) : { version: 1, logs: [] };
  const entry = { file: name, title: o.title, source: "recorded", recorded_at: o.recordedAt, commit: o.commit };
  index.logs = [entry, ...index.logs.filter((l) => l.file !== name)];
  fs.writeFileSync(indexPath, JSON.stringify(index, null, 2) + "\n");
  console.log(`published replay/${name} (${lines.length} events, ${certFiles.length} envelope(s)); run npm run build to bundle it`);
}

main();
