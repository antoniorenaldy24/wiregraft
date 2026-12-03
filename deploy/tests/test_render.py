"""Unit tests for deploy/render_envoy.py and deploy/render_ecds.py (tasks.md #1, #4)."""
import json
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import render_ecds  # noqa: E402
import render_envoy  # noqa: E402

ROLES = ("live", "ref", "graft")


def code(text: str) -> str:
    """Drop whole-line comments so tokens in comments never satisfy a check."""
    return "\n".join(l for l in text.splitlines() if not l.lstrip().startswith("#"))


def route_blocks(text: str) -> dict:
    lines = text.splitlines()
    blocks = {}
    for i, line in enumerate(lines):
        m = re.match(r"^(\s*)- name: (guarded_\S+)\s*$", line)
        if not m:
            continue
        indent = len(m.group(1))
        j = i + 1
        while j < len(lines):
            l = lines[j]
            if l.strip() and (len(l) - len(l.lstrip())) <= indent and l.lstrip().startswith("- name:"):
                break
            if l.strip() and (len(l) - len(l.lstrip())) < indent:
                break
            j += 1
        blocks[m.group(2)] = "\n".join(lines[i:j])
    return blocks


def all_renders():
    for role in ROLES:
        for spike in (False, True):
            yield role, spike, code(render_envoy.render_role(role, spike=spike))


class FilterOrder(unittest.TestCase):
    def test_order_tap_graft_router(self):
        for role, spike, text in all_renders():
            names = re.findall(
                r"^\s+- name: (wg\.tap\.capture|wg\.graft\.slot1|envoy\.filters\.http\.router)\s*$",
                text, re.M)
            self.assertEqual(names, ["wg.tap.capture", "wg.graft.slot1", "envoy.filters.http.router"],
                             f"{role} spike={spike}")

    def test_tap_buffer(self):
        for role, spike, text in all_renders():
            self.assertEqual(re.findall(r"max_buffered_rx_bytes: (\d+)", text), ["262144"], f"{role}")

    def test_slot_and_tap_disabled_at_hcm(self):
        for role, spike, text in all_renders():
            self.assertRegex(text, r"- name: wg\.tap\.capture\n\s+disabled: true")
            self.assertRegex(text, r"- name: wg\.graft\.slot1\n\s+disabled: true")
            self.assertNotRegex(text, r"- name: envoy\.filters\.http\.router\n\s+disabled")

    def test_per_route_enable_on_guarded_routes(self):
        for role, spike, text in all_renders():
            for name, block in route_blocks(text).items():
                self.assertRegex(block, r"wg\.graft\.slot1:\n\s+\"@type\": \S+FilterConfig\n(?:\s+.*\n)*?\s+disabled: false", name)
                self.assertRegex(block, r"wg\.tap\.capture:\n\s+\"@type\": \S+FilterConfig\n(?:\s+.*\n)*?\s+disabled: false", name)


class EcdsAndTapOptions(unittest.TestCase):
    def test_default_is_option_g(self):
        text = code(render_envoy.render_role("live"))
        self.assertIn("ads_config:", text)
        self.assertIn("config_source: { ads: {}, resource_api_version: V3 }", text)
        self.assertNotIn("path_config_source", text)
        self.assertNotIn("watched_directory", text)
        self.assertIn("streaming_grpc", text)
        self.assertNotIn("file_per_tap", text)
        self.assertNotIn("backend_h2", text)

    def test_spike_is_option_f(self):
        text = code(render_envoy.render_role("graft", spike=True))
        self.assertIn("path_config_source:", text)
        self.assertIn("watched_directory:", text)
        self.assertNotIn("ads_config", text)
        self.assertNotIn("ads: {}", text)
        self.assertIn("file_per_tap", text)
        self.assertIn("path_prefix: /run/wg/tap/tap", text)
        self.assertNotIn("streaming_grpc", text)
        self.assertIn("backend_h2", text)
        self.assertIn('path: "/h2/api/v1/items"', text)

    def test_ecds_f_without_spike_keeps_grpc_tap(self):
        text = code(render_envoy.render_role("live", ecds="f"))
        self.assertIn("path_config_source:", text)
        self.assertNotIn("ads_config", text)
        self.assertIn("streaming_grpc", text)
        self.assertNotIn("file_per_tap", text)

    def test_spike_with_ecds_g(self):
        text = code(render_envoy.render_role("live", spike=True, ecds="g"))
        self.assertIn("ads_config:", text)
        self.assertIn("file_per_tap", text)

    def test_roles_differ_only_in_addresses(self):
        live = render_envoy.render_role("live")
        ref = render_envoy.render_role("ref")
        diff = [(a, b) for a, b in zip(live.splitlines(), ref.splitlines()) if a != b]
        self.assertTrue(diff)
        for a, b in diff:
            self.assertTrue("address:" in a or "address:" in b, (a, b))

    def test_spike_points_at_echo(self):
        text = code(render_envoy.render_role("graft", spike=True))
        self.assertIn("address: echo, port_value: 8081", text)
        self.assertIn("address: echo, port_value: 8082", text)

    def test_unresolved_placeholder_fails(self):
        with self.assertRaises(ValueError):
            render_envoy.render("a {{NOPE}}\n", render_envoy.make_flags(False, None), {})

    def test_no_leftover_directives(self):
        for role, spike, text in all_renders():
            self.assertNotIn("#@", text)
            self.assertNotIn("{{", text)


class GuardedRouteHardening(unittest.TestCase):
    """REQ-E-03."""

    def test_guarded_routes_exact_path_and_method(self):
        for role, spike, text in all_renders():
            blocks = route_blocks(text)
            self.assertIn("guarded_items_post", blocks)
            if spike:
                self.assertIn("guarded_items_post_h2", blocks)
            for name, block in blocks.items():
                self.assertRegex(block, r'\n\s+path: "/[^"]+"', name)
                self.assertNotRegex(block, r"\bprefix:", name)
                self.assertNotRegex(block, r"\bsafe_regex:", name)
                self.assertRegex(block, r'name: ":method", string_match: \{ exact: "POST" \}', name)
                self.assertRegex(block, r"timeout: \d+s", name)

    def test_listener_buffer_limit(self):
        for role, spike, text in all_renders():
            m = re.search(r"per_connection_buffer_limit_bytes: (\d+)", text)
            self.assertIsNotNone(m)
            self.assertGreaterEqual(int(m.group(1)), 262144)

    def test_path_normalization(self):
        for role, spike, text in all_renders():
            self.assertIn("normalize_path: true", text)
            self.assertIn("merge_slashes: true", text)
            self.assertIn("path_with_escaped_slashes_action: REJECT_REQUEST", text)

    def test_local_reply_tagging(self):
        for role, spike, text in all_renders():
            self.assertIn("x-wiregraft-local", text)

    def test_runtime_guard_not_false_and_admin_layer(self):
        for role, spike, text in all_renders():
            self.assertIn("filter_manager_forward_added_data_on_continue: true", text)
            self.assertIn("admin_layer: {}", text)


class EcdsFile(unittest.TestCase):
    def test_passthrough_resource_shape(self):
        doc = render_ecds.build("v1", "wg-passthrough")
        res = doc["resources"][0]
        self.assertEqual(res["name"], "wg.graft.slot1")
        self.assertTrue(res["typed_config"]["@type"].endswith("filters.http.wasm.v3.Wasm"))
        cfg = res["typed_config"]["config"]
        self.assertEqual(json.loads(cfg["configuration"]["value"]), {"mode": "OFF"})
        self.assertTrue(cfg["allow_on_headers_stop_iteration"])

    def test_probe_and_omit_flag(self):
        doc = render_ecds.build("v2", "go14-probe", "s5", "v1", allow_stop="omit")
        cfg = doc["resources"][0]["typed_config"]["config"]
        self.assertNotIn("allow_on_headers_stop_iteration", cfg)
        self.assertEqual(json.loads(cfg["configuration"]["value"]), {"mode": "s5", "tag": "v1"})

    def test_atomic_write_same_directory(self):
        with tempfile.TemporaryDirectory() as d:
            target = Path(d) / "wg.graft.slot1.yaml"
            render_ecds.write_atomic(target, "one")
            render_ecds.write_atomic(target, "two")
            self.assertEqual(target.read_text(), "two")
            self.assertEqual(sorted(os.listdir(d)), ["wg.graft.slot1.yaml"])


if __name__ == "__main__":
    unittest.main()
