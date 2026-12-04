"""Demo backends (deploy/demo/backend): buggy rejects a quoted integer, fixed accepts both forms (§12.2).

Runs with ``python -m pytest deploy/tests`` or ``python -m unittest discover deploy/tests``.
"""
import http.client
import json
import sys
import threading
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "deploy" / "demo" / "backend"))

import items  # noqa: E402
import server  # noqa: E402
import traffic  # noqa: E402

SPEC = ROOT / "ops" / "openapi" / "sandbox-items.json"
JSON = "application/json"


def backend(mode):
    return items.Backend(items.load_spec(str(SPEC)), mode)


def post(b, doc, content_type=JSON, encoding=None):
    raw = doc if isinstance(doc, bytes) else json.dumps(doc).encode()
    return b.handle(content_type, encoding, raw)


class Contract(unittest.TestCase):
    def test_schema_comes_from_the_contract(self):
        s = items.load_spec(str(SPEC))
        self.assertEqual(sorted(s.required), ["limit", "name"])
        self.assertFalse(s.additional)
        self.assertEqual(s.props["limit"].int_bounds(), (1, 100))
        self.assertEqual(s.props["nested"].props["qty"].int_bounds(), (0, 1000))
        self.assertEqual(s.props["count"].int_bounds(), (0, 2**63 - 1))


class Buggy(unittest.TestCase):
    def setUp(self):
        self.b = backend("buggy")

    def test_integer_is_accepted_with_the_contract_status(self):
        status, body = post(self.b, {"name": "widget", "limit": 25})
        self.assertEqual(status, 201)
        self.assertEqual(body["limit"], 25)
        self.assertTrue(body["id"].startswith("buggy-"))
        self.assertRegex(body["created_at"], r"^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ$")

    def test_quoted_integer_is_rejected(self):
        self.assertEqual(post(self.b, {"name": "widget", "limit": "25"}), (422, {"error": "schema"}))

    def test_other_schema_violations(self):
        for doc in [
            {"name": "widget"},
            {"name": "widget", "limit": 0},
            {"name": "widget", "limit": 101},
            {"name": "widget", "limit": 25.0},
            {"name": "widget", "limit": True},
            {"name": "", "limit": 25},
            {"name": "x" * 21, "limit": 25},
            {"name": "widget", "limit": 25, "extra": 1},
            {"name": "widget", "limit": 25, "tags": ["a", "b", "c", "d"]},
            {"name": "widget", "limit": 25, "tags": ["123456789"]},
            {"name": "widget", "limit": 25, "nested": {"qty": 1001}},
            {"name": "widget", "limit": 25, "nested": {"other": 1}},
            {"name": "widget", "limit": 25, "count": -1},
            ["not", "an", "object"],
        ]:
            self.assertEqual(post(self.b, doc)[0], 422, doc)

    def test_framing_and_media_errors(self):
        self.assertEqual(post(self.b, b"{\"name\":", JSON)[0], 400)
        self.assertEqual(post(self.b, b"\xff", JSON)[0], 400)
        self.assertEqual(post(self.b, b"{\"name\":\"a\",\"limit\":NaN}", JSON)[0], 400)
        self.assertEqual(post(self.b, {"name": "a\u0000b", "limit": 25})[0], 400)
        self.assertEqual(post(self.b, ("[" * 101 + "]" * 101).encode())[0], 400)
        self.assertEqual(post(self.b, {"name": "w", "limit": 25}, "text/plain")[0], 415)
        self.assertEqual(post(self.b, {"name": "w", "limit": 25}, encoding="gzip")[0], 415)
        self.assertEqual(post(self.b, {"name": "w", "limit": 25}, "application/json; charset=utf-8")[0], 201)
        self.assertEqual(post(self.b, b" " * (items.MAX_BODY + 1))[0], 413)


class Fixed(unittest.TestCase):
    def setUp(self):
        self.b = backend("fixed")

    def test_both_forms_are_accepted(self):
        for limit in (25, "25"):
            status, body = post(self.b, {"name": "widget", "limit": limit})
            self.assertEqual(status, 201, limit)
            self.assertEqual(body["limit"], 25)

    def test_quoted_integers_in_every_integer_field(self):
        status, body = post(self.b, {"name": "w", "limit": "1", "count": "0", "nested": {"qty": "1000"}})
        self.assertEqual(status, 201)
        self.assertEqual((body["limit"], body["count"], body["nested"]["qty"]), (1, 0, 1000))

    def test_non_canonical_strings_stay_rejected(self):
        # The graft's int_from_lexical regex is ^(0|-?[1-9][0-9]*)$; everything else is left alone.
        for s in ["025", "+25", " 25", "25 ", "25.0", "2.5e1", "1e2", "0x19", "", "-", "--1", "２５", "25a", "25\n", "-0"]:
            self.assertEqual(post(self.b, {"name": "widget", "limit": s})[0], 422, repr(s))

    def test_range_still_applies_after_the_conversion(self):
        for s in ["0", "-1", "101", "2147483648", "9007199254740992"]:
            self.assertEqual(post(self.b, {"name": "widget", "limit": s})[0], 422, s)

    def test_strings_are_never_converted_for_string_fields(self):
        status, body = post(self.b, {"name": "25", "limit": 25})
        self.assertEqual((status, body["name"]), (201, "25"))


class Http(unittest.TestCase):
    """The real server on an ephemeral port: keep-alive, chunked bodies, health check."""

    @classmethod
    def setUpClass(cls):
        b = backend("buggy")
        cls.srv = server.ThreadingHTTPServer(("127.0.0.1", 0), server.make_handler(b, threading.Lock()))
        cls.srv.daemon_threads = True
        cls.port = cls.srv.server_address[1]
        threading.Thread(target=cls.srv.serve_forever, daemon=True).start()

    @classmethod
    def tearDownClass(cls):
        cls.srv.shutdown()
        cls.srv.server_close()

    def conn(self):
        return http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)

    def test_keep_alive_and_statuses(self):
        c = self.conn()
        for limit, want in ((25, 201), ("25", 422), (25, 201)):
            c.request("POST", "/api/v1/items", body=json.dumps({"name": "w", "limit": limit}), headers={"content-type": JSON})
            r = c.getresponse()
            data = json.loads(r.read())
            self.assertEqual(r.status, want, data)
            self.assertEqual(r.getheader("content-type"), JSON)
        c.close()

    def test_chunked_request_body(self):
        c = self.conn()
        c.putrequest("POST", "/api/v1/items")
        c.putheader("content-type", JSON)
        c.putheader("transfer-encoding", "chunked")
        c.endheaders()
        payload = json.dumps({"name": "w", "limit": 7}).encode()
        for part in (payload[:5], payload[5:]):
            c.send(b"%x\r\n%s\r\n" % (len(part), part))
        c.send(b"0\r\n\r\n")
        r = c.getresponse()
        self.assertEqual(r.status, 201)
        self.assertEqual(json.loads(r.read())["limit"], 7)
        c.close()

    def test_health_and_unknown_paths(self):
        for method, path, want in (("GET", "/healthz", 200), ("GET", "/api/v1/items", 405), ("POST", "/nope", 404)):
            c = self.conn()
            c.request(method, path, body=b"" if method == "POST" else None)
            r = c.getresponse()
            r.read()
            self.assertEqual(r.status, want, path)
            c.close()


class DriftGenerator(unittest.TestCase):
    def test_affected_requests_quote_the_limit_and_the_others_do_not(self):
        import random

        rng = random.Random(1)
        b = backend("buggy")
        for _ in range(200):
            a = json.loads(traffic.body(rng, True))
            u = json.loads(traffic.body(rng, False))
            self.assertIsInstance(a["limit"], str)
            self.assertIsInstance(u["limit"], int)
            self.assertEqual(post(b, a)[0], 422)
            self.assertEqual(post(b, u)[0], 201)
            self.assertEqual(post(backend("fixed"), a)[0], 201)

    def test_user_agents_match_the_kpi_virtual_cluster(self):
        tmpl = (ROOT / "deploy" / "envoy.yaml.tmpl").read_text(encoding="utf-8")
        self.assertIn('{ name: user-agent, string_match: { prefix: "app/4.2" } }', tmpl)
        self.assertTrue(traffic.AFFECTED_UA.startswith("app/4.2"))
        self.assertFalse(traffic.UNAFFECTED_UA.startswith("app/4.2"))


if __name__ == "__main__":
    unittest.main()
