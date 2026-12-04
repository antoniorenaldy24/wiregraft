#!/usr/bin/env node
// Vocabulary lint for UI strings (REQ-U-05.2, SSOT §0.3). Refuses forbidden public-claims wording in the UI
// sources and the static replay files, and checks that the required sentences exist in src/strings.ts.
//
// usage: node scripts/vocab-lint.mjs   (exit 1 on any finding)

import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const rules = JSON.parse(fs.readFileSync(path.join(root, "scripts", "vocabulary.json"), "utf8"));
const forbidden = rules.forbidden.map((r) => ({ re: new RegExp(r.pattern, "iu"), use: r.use, pattern: r.pattern }));

/** Files whose text reaches users: UI sources (not tests, not generated types), the page, static replays. */
function targets() {
  const out = [path.join(root, "index.html")];
  const walk = (dir, accept) => {
    if (!fs.existsSync(dir)) return;
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const p = path.join(dir, e.name);
      if (e.isDirectory()) {
        if (["generated", "test", "node_modules"].includes(e.name)) continue;
        walk(p, accept);
      } else if (accept(e.name)) out.push(p);
    }
  };
  walk(path.join(root, "src"), (n) => /\.(ts|tsx|css)$/.test(n) && !/\.test\.tsx?$/.test(n));
  walk(path.join(root, "public"), (n) => /\.(json|jsonl|html|txt|md)$/.test(n));
  return out;
}

let findings = 0;
for (const file of targets()) {
  const lines = fs.readFileSync(file, "utf8").split(/\r?\n/);
  lines.forEach((line, i) => {
    for (const f of forbidden) {
      const m = f.re.exec(line);
      if (m) {
        findings += 1;
        console.error(`${path.relative(root, file)}:${i + 1}: forbidden wording "${m[0]}" (use: ${f.use})`);
      }
    }
  });
}

const strings = fs.readFileSync(path.join(root, "src", "strings.ts"), "utf8");
for (const req of rules.required) {
  if (!strings.includes(req)) {
    findings += 1;
    console.error(`src/strings.ts: required wording missing: "${req}"`);
  }
}

console.log(findings ? `vocab-lint: ${findings} finding(s)` : "vocab-lint: ok");
process.exit(findings ? 1 : 0);
