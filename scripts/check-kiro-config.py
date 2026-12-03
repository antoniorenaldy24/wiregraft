#!/usr/bin/env python3
"""CI `check-kiro-config`: the ops/ Kiro configuration matches REQ-K-02, K-04, K-05, K-09 and §10.3-§10.7.

Checks, without a Kiro IDE:
- hooks: `ops/hooks/wiregraft.intended.json` (v1 format) and, if present, the UI-saved
  `ops/.kiro/hooks/wiregraft.json` (they must agree). The documented matcher rules are simulated
  over a catalogue of tool IDs and tags: activate gates fire on graft_activate_observe (also under
  the Power-installed name), protect-write on every write tool, protect-shell on every shell tool.
- permissions: `ops/permissions.example.yaml` and the agent-scope rules in `ops/.kiro/agents/incident.json`
  are evaluated with the documented semantics (deny > ask > allow) for T-PM1..T-PM3 and more.
- the agent profile, the mcp.json template, the Power files and the steering frontmatter (§10.4);
- the MCP tool set in `crates/wg-mcp/src/tools.rs` is exactly the five tools of §10.6.

Every Kiro format here is [VERIFY-BUILD] until GO-11; this script checks the documented formats.
Usage: python scripts/check-kiro-config.py [--require-ui-hooks]. Run from the wiregraft repo root.
"""
import fnmatch
import json
import pathlib
import posixpath
import re
import sys

try:
    import yaml  # PyYAML
except ImportError:  # pragma: no cover
    yaml = None

TOOLS = ["ir_suggest", "ir_validate", "graft_verify", "graft_activate_observe", "graft_status"]
FORBIDDEN_TOOL_WORDS = ["enforce", "approve", "sign", "revoke"]
TRIGGERS = {
    "PreToolUse", "PermissionRequest", "PostToolUse", "SessionStart", "Stop", "SubagentStop", "UserPromptSubmit",
    "PreTaskExec", "PostTaskExec", "PreCompact", "PostCompact", "PostFileCreate", "PostFileSave", "PostFileDelete",
}
GATE_MODES = {"activate", "protect-write", "protect-shell"}
CAPABILITIES = {
    "fs_read", "fs_write", "shell", "web_fetch", "web_search", "mcp", "subagent", "skill", "power", "context",
    "diagnostics", "sandbox_network", "all", "builtin", "filesystem",
}
EFFECTS = ["deny", "ask", "allow", "evaluate"]
AGENT_FIELDS = {
    "name", "description", "prompt", "model", "tools", "excludedTools", "mcpServers", "includeMcpJson",
    "includePowers", "resources", "permissions", "hooks", "welcomeMessage",
}
STEERING = {
    ".kiro/steering/product.md": {"inclusion": "always"},
    ".kiro/steering/tech.md": {"inclusion": "always"},
    ".kiro/steering/security.md": {"inclusion": "fileMatch", "fileMatchPattern": "crates/**"},
    ".kiro/steering/ui-ux.md": {"inclusion": "fileMatch", "fileMatchPattern": "ui/**"},
    ".kiro/steering/release.md": {"inclusion": "manual"},
    "ops/.kiro/steering/incident.md": {"inclusion": "always"},
}

# Tool ID -> tags, as documented (built-ins carry a category tag; MCP tools carry @mcp, @<server>,
# @<server>/<tool>). The Power-installed server name is an inference [VERIFY-BUILD].
TOOL_CATALOGUE = {
    "fs_write": ["write", "@builtin"],
    "str_replace": ["write", "@builtin"],
    "fs_append": ["write", "@builtin"],
    "delete_file": ["write", "@builtin"],
    "smart_relocate": ["write", "@builtin"],
    "semantic_rename": ["write", "@builtin"],
    "execute_bash": ["shell", "@builtin"],
    "execute_pwsh": ["shell", "@builtin"],
    "read_file": ["read", "@builtin"],
    "grep_search": ["read", "@builtin"],
    "web_fetch": ["web", "@builtin"],
}
for _t in TOOLS:
    TOOL_CATALOGUE[f"mcp_wiregraft_{_t}"] = ["@mcp", "@wiregraft", f"@wiregraft/{_t}"]
    TOOL_CATALOGUE[f"mcp_power_wiregraft_wiregraft_{_t}"] = ["@mcp", "@powers", "@power-wiregraft-wiregraft", f"@power-wiregraft-wiregraft/{_t}"]

REGEX_META = set("\\^$()[]|+")

errors = []
warnings = []


def err(msg):
    errors.append(msg)


def load_json(path):
    try:
        return json.loads(pathlib.Path(path).read_text(encoding="utf-8"))
    except FileNotFoundError:
        err(f"missing {path}")
    except json.JSONDecodeError as e:
        err(f"{path}: not JSON ({e})")
    return None


# ------------------------------------------------------------------ hooks

def matcher_fires(matcher, tool_id, tags):
    """Documented matcher rules: a matcher without regex metacharacters is a selector (tool ID or tag,
    with * and ? wildcards) and is also tried as an unanchored regex on the ID; anything else is an
    unanchored regex on the ID only."""
    def regex():
        try:
            return re.search(matcher, tool_id) is not None
        except re.error:
            return False
    if not any(c in REGEX_META for c in matcher):
        return any(fnmatch.fnmatchcase(x, matcher) for x in [tool_id, *tags]) or regex()
    return regex()


def check_hook_file(path, doc):
    if not isinstance(doc, dict) or doc.get("version") != "v1" or not isinstance(doc.get("hooks"), list):
        err(f"{path}: expected {{\"version\": \"v1\", \"hooks\": [...]}}")
        return []
    hooks = []
    names = set()
    for i, h in enumerate(doc["hooks"]):
        where = f"{path} hooks[{i}]"
        if not isinstance(h, dict):
            err(f"{where}: not an object")
            continue
        name, trig, match, action = h.get("name"), h.get("trigger"), h.get("matcher"), h.get("action")
        if not isinstance(name, str) or not name:
            err(f"{where}: no name")
        if name in names:
            err(f"{where}: duplicate name {name}")
        names.add(name)
        if trig not in TRIGGERS:
            err(f"{where}: trigger {trig!r} is not a documented trigger")
        if "event" in h:
            err(f"{where}: 'event' is not a v1 field (use 'trigger')")
        if not isinstance(action, dict) or action.get("type") != "command" or not isinstance(action.get("command"), str):
            err(f"{where}: action must be {{\"type\": \"command\", \"command\": ...}}")
            continue
        cmd = action["command"]
        m = re.fullmatch(r"bin/wg-gate --mode ([a-z-]+)", cmd)
        if not m or m.group(1) not in GATE_MODES:
            err(f"{where}: command {cmd!r} is not 'bin/wg-gate --mode <activate|protect-write|protect-shell>'")
            continue
        if not isinstance(match, str) or not match:
            err(f"{where}: no matcher")
            continue
        try:
            re.compile(match)
        except re.error as e:
            err(f"{where}: matcher is not a valid regex ({e})")
        hooks.append({"name": name, "trigger": trig, "matcher": match, "mode": m.group(1), "command": cmd})
    for required in ["01-gate-activate", "03-protect-write", "03-protect-shell"]:
        if required not in names:
            err(f"{path}: missing hook {required} (§10.3)")
    return hooks


def simulate(path, hooks):
    pre = [h for h in hooks if h["trigger"] == "PreToolUse"]
    for tool_id, tags in TOOL_CATALOGUE.items():
        modes = {h["mode"] for h in pre if matcher_fires(h["matcher"], tool_id, tags)}
        if "write" in tags:
            want = {"protect-write"}
        elif "shell" in tags:
            want = {"protect-shell"}
        elif tool_id.endswith("_graft_activate_observe"):
            want = {"activate"}
        else:
            want = set()
        if modes != want:
            err(f"{path}: tool {tool_id} fires {sorted(modes) or 'no gate'}, expected {sorted(want) or 'no gate'}")
    plain = "mcp_wiregraft_graft_activate_observe"
    fired = [h["name"] for h in pre if h["mode"] == "activate" and matcher_fires(h["matcher"], plain, TOOL_CATALOGUE[plain])]
    if not any(n.startswith("01-") for n in fired):
        err(f"{path}: 01-gate-activate does not match {plain}")


def check_hooks(require_ui):
    intended_path = "ops/hooks/wiregraft.intended.json"
    intended = load_json(intended_path)
    ih = check_hook_file(intended_path, intended) if intended is not None else []
    simulate(intended_path, ih)
    ui_path = pathlib.Path("ops/.kiro/hooks/wiregraft.json")
    if not ui_path.is_file():
        msg = f"{ui_path.as_posix()} not found: create it in the Kiro IDE hook UI (task 2, GO-11)"
        (err if require_ui else warnings.append)(msg)
        return
    ui = load_json(ui_path)
    uh = check_hook_file(ui_path.as_posix(), ui) if ui is not None else []
    simulate(ui_path.as_posix(), uh)
    key = lambda h: (h["name"], h["trigger"], h["matcher"], h["command"])
    a, b = {key(h) for h in ih}, {key(h) for h in uh}
    for k in sorted(a - b):
        err(f"UI hook file lacks {k}")
    for k in sorted(b - a):
        err(f"UI hook file has an extra or changed hook {k}; update {intended_path} if intended")


# ------------------------------------------------------------------ permissions

def fs_regex(pattern):
    i, out = 0, ""
    while i < len(pattern):
        c = pattern[i]
        if pattern.startswith("**/", i):
            out += "(?:.*/)?"
            i += 3
        elif pattern.startswith("**", i):
            out += ".*"
            i += 2
        elif c == "*":
            out += "[^/]*"
            i += 1
        elif c == "?":
            out += "[^/]"
            i += 1
        elif c == "[":
            j = pattern.find("]", i + 1)
            if j < 0:
                out += re.escape(c)
                i += 1
            else:
                out += "[" + pattern[i + 1:j].replace("\\", "\\\\") + "]"
                i = j + 1
        elif c == "{":
            j = pattern.find("}", i + 1)
            if j < 0:
                out += re.escape(c)
                i += 1
            else:
                out += "(?:" + "|".join(fs_regex(x) for x in pattern[i + 1:j].split(",")) + ")"
                i = j + 1
        else:
            out += re.escape(c)
            i += 1
    return out


def norm_path(p):
    if p.startswith("~") or p.startswith("/"):
        return posixpath.normpath(p)
    p = posixpath.normpath(p)
    return p[2:] if p.startswith("./") else p


def fs_match(pattern, path):
    path = norm_path(path)
    rel_pattern = not (pattern.startswith("~") or pattern.startswith("/"))
    pat = pattern[2:] if pattern.startswith("./") else pattern
    if rel_pattern and (path.startswith("../") or path == ".." or path.startswith("/") or path.startswith("~")):
        return False
    if not any(c in pat for c in "*?[{"):
        return path == pat.rstrip("/") or path.startswith(pat.rstrip("/") + "/")
    return re.fullmatch(fs_regex(pat), path) is not None


def text_match(pattern, s):
    return re.fullmatch(".*".join(re.escape(x) for x in pattern.split("*")), s) is not None


META_CAPS = {"all": CAPABILITIES - {"sandbox_network", "all", "builtin", "filesystem"}, "filesystem": {"fs_read", "fs_write"},
             "builtin": {"fs_read", "fs_write", "shell", "web_fetch", "web_search", "subagent", "context", "diagnostics"}}


def applies(rule, cap, target):
    rc = rule["capability"]
    if rc != cap and cap not in META_CAPS.get(rc, set()):
        return False
    m = fs_match if cap in ("fs_read", "fs_write") else text_match
    if "match" in rule and not any(m(p, target) for p in rule["match"]):
        return False
    return not any(m(p, target) for p in rule.get("exclude", []))


def effect(rules, cap, target):
    effs = {r["effect"] for r in rules if applies(r, cap, target)}
    return next((e for e in EFFECTS if e in effs), None)


CASES = [
    ("T-PM1", "shell", "ls", "deny"),
    ("T-PM1", "shell", "cat ~/.kiro/settings/mcp.json", "deny"),
    ("T-PM2", "fs_write", ".kiro/steering/incident.md", "deny"),
    ("T-PM2", "fs_write", ".kiro/hooks/wiregraft.json", "deny"),
    ("T-PM2", "fs_write", ".kiro/settings/mcp.json", "deny"),
    ("T-PM2", "fs_write", "bin/wg-gate", "deny"),
    ("T-PM2", "fs_write", "../policy/approvers.toml", "deny"),
    ("T-PM2", "fs_write", "grafts/ir/../../bin/x", "deny"),
    ("T-PM2", "fs_write", "openapi/sandbox-items.json", "deny"),
    ("T-PM2", "fs_write", "~/.kiro/settings/permissions.yaml", "deny"),
    ("T-PM2", "fs_write", "grafts/ir/graft-20261203-001.json", "allow"),
    ("T-PM2", "fs_write", ".kiro/specs/grafts/graft-20261203-001/requirements.md", "allow"),
    ("T-PM3", "mcp", "wiregraft/graft_activate_observe", "ask"),
    ("mcp", "mcp", "wiregraft/ir_suggest", "allow"),
    ("mcp", "mcp", "wiregraft/ir_validate", "allow"),
    ("mcp", "mcp", "wiregraft/graft_verify", "allow"),
    ("mcp", "mcp", "wiregraft/graft_status", "allow"),
    ("mcp", "mcp", "other-server/run", "deny"),
    ("web", "web_fetch", "https://example.com/", "deny"),
    ("web", "web_search", "wiregraft", "deny"),
    ("read", "fs_read", "grafts/ir/graft-20261203-001.json", "allow"),
    ("read", "fs_read", ".env", "deny"),
    ("read", "fs_read", "keys/test.pem", "deny"),
    ("read", "fs_read", "~/.config/wiregraft/d1-token", "deny"),
]


def check_rules(where, rules):
    if not isinstance(rules, list) or not rules:
        err(f"{where}: rules must be a non-empty list")
        return None
    clean = []
    for i, r in enumerate(rules):
        if not isinstance(r, dict):
            err(f"{where} rules[{i}]: not a mapping")
            continue
        extra = set(r) - {"capability", "match", "exclude", "effect"}
        if extra:
            err(f"{where} rules[{i}]: unknown fields {sorted(extra)}")
        if r.get("capability") not in CAPABILITIES:
            err(f"{where} rules[{i}]: capability {r.get('capability')!r} is not documented")
            continue
        if r.get("effect") not in EFFECTS:
            err(f"{where} rules[{i}]: effect {r.get('effect')!r} is not allow/ask/deny/evaluate")
            continue
        for k in ("match", "exclude"):
            if k in r and (not isinstance(r[k], list) or not all(isinstance(x, str) and x for x in r[k])):
                err(f"{where} rules[{i}]: {k} must be a list of patterns")
        if r["effect"] == "evaluate":
            err(f"{where} rules[{i}]: 'evaluate' lets a classifier decide; not used for the ops agent")
        clean.append(r)
    for test, cap, target, want in CASES:
        got = effect(clean, cap, target)
        if got != want:
            err(f"{where}: {test} {cap} {target!r} -> {got}, expected {want}")
    return clean


def canon_rules(rules):
    return sorted(json.dumps(r, sort_keys=True) for r in rules)


def check_permissions():
    path = "ops/permissions.example.yaml"
    yaml_rules = None
    if yaml is None:
        err("PyYAML is not installed (pip install pyyaml)")
    else:
        try:
            doc = yaml.safe_load(pathlib.Path(path).read_text(encoding="utf-8"))
        except FileNotFoundError:
            err(f"missing {path}")
            doc = None
        except yaml.YAMLError as e:
            err(f"{path}: not YAML ({e})")
            doc = None
        if doc is not None:
            if not isinstance(doc, dict) or set(doc) - {"rules"}:
                err(f"{path}: top level must be {{rules: [...]}} only (no presets)")
            else:
                yaml_rules = check_rules(path, doc.get("rules"))
    apath = "ops/.kiro/agents/incident.json"
    agent = load_json(apath)
    agent_rules = None
    if isinstance(agent, dict):
        extra = set(agent) - AGENT_FIELDS
        if extra:
            err(f"{apath}: unknown fields {sorted(extra)}")
        for legacy in ("allowedTools", "toolsSettings", "toolAliases"):
            if legacy in agent:
                err(f"{apath}: legacy field {legacy}")
        if "hooks" in agent:
            err(f"{apath}: the IDE ignores agent profiles with 'hooks'; keep hooks in ops/.kiro/hooks/")
        tools = agent.get("tools")
        if not isinstance(tools, list) or "@wiregraft" not in tools:
            err(f"{apath}: tools must list '@wiregraft'")
        elif any(t in tools for t in ("shell", "*", "@builtin", "web")):
            err(f"{apath}: tools must not include shell, web, @builtin or *")
        perms = agent.get("permissions")
        if not isinstance(perms, dict) or set(perms) != {"rules"}:
            err(f"{apath}: permissions must be {{\"rules\": [...]}}")
        else:
            agent_rules = check_rules(apath, perms["rules"])
    elif agent is not None:
        err(f"{apath}: not an object")
    if yaml_rules is not None and agent_rules is not None and canon_rules(yaml_rules) != canon_rules(agent_rules):
        err(f"{path} and {apath} rules differ; keep them identical")


# ------------------------------------------------------------------ MCP template, Power, steering, tool set

def check_mcp_template():
    path = pathlib.Path("ops/hardening/mcp.json.in")
    if not path.is_file():
        err(f"missing {path.as_posix()}")
        return
    text = path.read_text(encoding="utf-8")
    for ph in ("@OPS_DIR@", "@API_URL@", "@TOKEN_FILE@"):
        if ph not in text:
            err(f"{path.as_posix()}: placeholder {ph} missing")
    rendered = text.replace("@OPS_DIR@", "/srv/wiregraft/ops").replace("@API_URL@", "https://wg-api.example").replace("@TOKEN_FILE@", "/home/kiro-ops/.config/wiregraft/d1-token")
    try:
        doc = json.loads(rendered)
    except json.JSONDecodeError as e:
        err(f"{path.as_posix()}: rendered template is not JSON ({e})")
        return
    servers = doc.get("mcpServers") if isinstance(doc, dict) else None
    if not isinstance(servers, dict) or set(servers) != {"wiregraft"}:
        err(f"{path.as_posix()}: mcpServers must hold exactly 'wiregraft'")
        return
    s = servers["wiregraft"]
    if not str(s.get("command", "")).endswith("/bin/wg-mcp"):
        err(f"{path.as_posix()}: command must be <ops>/bin/wg-mcp")
    args = s.get("args", [])
    for flag in ("--api-url", "--token-file", "--ops-root"):
        if flag not in args:
            err(f"{path.as_posix()}: args lack {flag}")
    auto = s.get("autoApprove", [])
    if "*" in auto or "graft_activate_observe" in auto:
        err(f"{path.as_posix()}: graft_activate_observe must not be auto-approved (T-PM3)")
    if s.get("disabled") is not False:
        err(f"{path.as_posix()}: disabled must be false")


def frontmatter(text):
    m = re.match(r"---\r?\n(.*?)\r?\n---\r?\n", text, flags=re.S)
    if not m:
        return None
    if yaml is not None:
        try:
            return yaml.safe_load(m.group(1)) or {}
        except yaml.YAMLError:
            return None
    out = {}
    for line in m.group(1).splitlines():
        if ":" in line:
            k, v = line.split(":", 1)
            out[k.strip()] = v.strip().strip('"')
    return out


def check_power():
    root = pathlib.Path("powers/wiregraft")
    plugin = load_json(root / "plugin.json")
    if isinstance(plugin, dict):
        for k in ("name", "description", "keywords"):
            if not plugin.get(k):
                err(f"powers/wiregraft/plugin.json: missing {k}")
        if plugin.get("name") != "wiregraft":
            err("powers/wiregraft/plugin.json: name must be wiregraft")
        if not isinstance(plugin.get("keywords"), list):
            err("powers/wiregraft/plugin.json: keywords must be a list")
    mcp = load_json(root / "mcp.json")
    if isinstance(mcp, dict):
        s = (mcp.get("mcpServers") or {}).get("wiregraft")
        if not isinstance(s, dict) or s.get("type") != "stdio" or not s.get("command"):
            err("powers/wiregraft/mcp.json: mcpServers.wiregraft must be a stdio server with a command")
    skill = root / "skills" / "graft-incident" / "SKILL.md"
    if not skill.is_file():
        err(f"missing {skill.as_posix()}")
    else:
        text = skill.read_text(encoding="utf-8")
        fm = frontmatter(text)
        if not isinstance(fm, dict) or fm.get("name") != "graft-incident":
            err(f"{skill.as_posix()}: frontmatter name must be graft-incident (the folder name)")
        elif not fm.get("description") or len(str(fm["description"])) > 1024:
            err(f"{skill.as_posix()}: description must be 1..1024 characters")
        for t in TOOLS:
            if t not in text:
                err(f"{skill.as_posix()}: does not mention {t}")
    if (root / "POWER.md").exists():
        err("powers/wiregraft/POWER.md: the legacy POWER.md is not used (§10.7)")


def check_steering():
    for path, want in STEERING.items():
        p = pathlib.Path(path)
        if not p.is_file():
            err(f"missing {path}")
            continue
        fm = frontmatter(p.read_text(encoding="utf-8"))
        if not isinstance(fm, dict):
            err(f"{path}: no frontmatter")
            continue
        for k, v in want.items():
            if fm.get(k) != v:
                err(f"{path}: {k} is {fm.get(k)!r}, §10.4 says {v!r}")
    text = pathlib.Path("ops/.kiro/steering/incident.md").read_text(encoding="utf-8") if pathlib.Path("ops/.kiro/steering/incident.md").is_file() else ""
    for t in TOOLS:
        if t not in text:
            err(f"ops/.kiro/steering/incident.md: does not mention {t}")


def check_tool_set():
    src = pathlib.Path("crates/wg-mcp/src/tools.rs")
    if not src.is_file():
        err(f"missing {src.as_posix()}")
        return
    text = src.read_text(encoding="utf-8")
    consts = dict(re.findall(r'pub const ([A-Z_]+): &str = "([a-z_]+)";', text))
    m = re.search(r"pub const TOOL_NAMES: \[&str; (\d+)\] = \[([^\]]*)\];", text)
    if not m:
        err(f"{src.as_posix()}: TOOL_NAMES not found")
        return
    names = [consts.get(x.strip(), x.strip()) for x in m.group(2).split(",") if x.strip()]
    if names != TOOLS or int(m.group(1)) != len(TOOLS):
        err(f"{src.as_posix()}: TOOL_NAMES is {names}, §10.6 says {TOOLS}")
    for n in names:
        if any(w in n for w in FORBIDDEN_TOOL_WORDS):
            err(f"{src.as_posix()}: tool {n} enforces, approves, signs or revokes (REQ-K-02.2)")
    backend = pathlib.Path("crates/wg-mcp/src/backend.rs").read_text(encoding="utf-8") if pathlib.Path("crates/wg-mcp/src/backend.rs").is_file() else ""
    paths = re.findall(r'pub const PATH_[A-Z_]+: &str = "([^"]+)";', backend)
    want = ["/api/v1/d1/ir_suggest", "/api/v1/d1/verify", "/api/v1/d1/activate_observe", "/api/v1/d1/status", "/api/v1/tier"]
    if sorted(paths) != sorted(want):
        err(f"crates/wg-mcp/src/backend.rs: wg-api paths {paths}, expected {want}")


def main():
    require_ui = "--require-ui-hooks" in sys.argv[1:]
    check_hooks(require_ui)
    check_permissions()
    check_mcp_template()
    check_power()
    check_steering()
    check_tool_set()
    for w in warnings:
        print(f"check-kiro-config: warning: {w}")
    for e in errors:
        print(f"check-kiro-config: {e}")
    if not errors:
        print(f"check-kiro-config: ok (hooks simulated over {len(TOOL_CATALOGUE)} tool IDs, {len(CASES)} permission cases x 2 files)")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
