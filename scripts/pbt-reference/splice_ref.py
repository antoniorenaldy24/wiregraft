"""Reference model of the quote-splice planner (REQ-B-01, REQ-B-04, REQ-B-05, REQ-TK-03; design §5.3).

Written from the spec as a recursive-descent parser over the body bytes, independent of the Rust
byte state machine. `plan(body, targets, max_spans)` returns one of:

    {"outcome": "splice", "spans": [[open, close], ...]}   quote offsets to delete, ascending
    {"outcome": "nomatch"}                                 valid JSON, nothing eligible
    {"outcome": "dup"}                                     a declared key repeats in one object
    {"outcome": "spanlimit"}                               more eligible tokens than max_spans
    {"outcome": "depth"}                                   the first error is nesting deeper than 64
    {"outcome": "syntax"}                                  any other error (UTF-8, grammar, trailing data)

A target is {"pointer": "/a/b", "op": "int", "min": int, "max": int, "int64_exact": bool} or
{"pointer": ..., "op": "bool"}. Rules:
- The body must be strict RFC 8259 JSON in strict UTF-8. The first error in byte order decides
  between "depth" and "syntax".
- A declared pointer is followed through objects only. An array on the path breaks it.
- Keys are compared after escape decoding. A key longer than 64 decoded bytes, or one with a
  lone surrogate escape, matches nothing.
- If a key on a declared path (any depth of the pointer) repeats in one object, the outcome is "dup".
- A string value at a declared pointer is eligible when its raw bytes have no backslash and match
  `^(0|-?[1-9][0-9]*)$` (int), the value fits in u64 magnitude and lies within
  [max(min, -(2^53-1)), min(max, 2^53-1)] (or the i64 range with int64_exact). For bool, the raw
  bytes must be exactly `true` or `false`.
"""
import re

D_MAX = 64
KEY_MAX = 64
MAX_SAFE = 2 ** 53 - 1
I64_MIN, I64_MAX = -(2 ** 63), 2 ** 63 - 1
U64_MAX = 2 ** 64 - 1
INT_RE = re.compile(rb"(0|-?[1-9][0-9]*)")
WS = b" \t\n\r"


class Stop(Exception):
    """The parser needs a byte past the first invalid UTF-8 byte (or past the end)."""


class Fail(Exception):
    def __init__(self, kind):
        super().__init__(kind)
        self.kind = kind


def utf8_error_pos(body):
    """Index of the byte at which a streaming UTF-8 validator rejects the input, or None.
    A truncated sequence at the very end returns len(body)."""
    try:
        body.decode("utf-8")
        return None
    except UnicodeDecodeError as e:
        if "unexpected end" in e.reason:
            return len(body)
        if "continuation" in e.reason:
            return e.end
        return e.start


def decode_pointer(p):
    tokens = []
    for raw in p[1:].split("/"):
        tokens.append(raw.replace("~1", "/").replace("~0", "~").encode("utf-8"))
    return tokens


def decode_key(raw):
    """Decoded key bytes, or None if a lone surrogate escape appears."""
    units = []  # ("b", bytes) or ("u", code unit)
    i = 0
    simple = {b'"': b'"', b"\\": b"\\", b"/": b"/", b"b": b"\x08", b"f": b"\x0c", b"n": b"\n", b"r": b"\r", b"t": b"\t"}
    while i < len(raw):
        c = raw[i:i + 1]
        if c == b"\\":
            e = raw[i + 1:i + 2]
            if e == b"u":
                units.append(("u", int(raw[i + 2:i + 6], 16)))
                i += 6
            else:
                units.append(("b", simple[e]))
                i += 2
        else:
            units.append(("b", c))
            i += 1
    out = b""
    j = 0
    while j < len(units):
        kind, val = units[j]
        if kind == "b":
            out += val
            j += 1
            continue
        if 0xD800 <= val <= 0xDBFF:
            nxt = units[j + 1] if j + 1 < len(units) else None
            if nxt and nxt[0] == "u" and 0xDC00 <= nxt[1] <= 0xDFFF:
                out += chr(0x10000 + (val - 0xD800) * 0x400 + (nxt[1] - 0xDC00)).encode("utf-8")
                j += 2
                continue
            return None
        if 0xDC00 <= val <= 0xDFFF:
            return None
        out += chr(val).encode("utf-8")
        j += 1
    return out


class Planner:
    def __init__(self, body, limit, targets, max_spans):
        self.b = body
        self.limit = limit  # bytes at or after this index are not available
        self.pos = 0
        self.targets = [(decode_pointer(t["pointer"]), t) for t in targets]
        self.max_spans = max_spans
        self.dup = False
        self.spans = []

    # -------------------------------------------------- bytes
    def peek(self):
        if self.pos >= self.limit:
            if self.limit < len(self.b):
                raise Stop()
            return None
        return self.b[self.pos:self.pos + 1]

    def take(self):
        c = self.peek()
        if c is None:
            raise Fail("syntax")
        self.pos += 1
        return c

    def ws(self):
        while True:
            c = self.peek()
            if c is None or c not in WS:
                return
            self.pos += 1

    # -------------------------------------------------- grammar
    def document(self):
        self.ws()
        self.value(0, on_path=set(), at_key=None)
        self.ws()
        if self.peek() is not None:
            raise Fail("syntax")

    def value(self, depth, on_path, at_key):
        """`on_path`: targets this value lies on (its key matched token depth-1). `at_key`: depth of
        the object holding this member, or None for array items and the top level."""
        c = self.peek()
        if c == b"{":
            self.obj(depth, on_path if at_key is not None or depth == 0 else set())
        elif c == b"[":
            self.arr(depth)
        elif c == b'"':
            start = self.pos
            raw = self.string()
            if at_key is not None:
                final = [j for j in sorted(on_path) if len(self.targets[j][0]) == at_key]
                if final:
                    self.candidate(final[0], raw, start, self.pos - 1)
        elif c is not None and (c == b"-" or c.isdigit()):
            self.number()
        elif c in (b"t", b"f", b"n"):
            word = {b"t": b"true", b"f": b"false", b"n": b"null"}[c]
            for w in word:
                if self.take() != bytes([w]):
                    raise Fail("syntax")
        else:
            raise Fail("syntax")

    def obj(self, depth, on_path):
        d = depth + 1
        if d > D_MAX:
            raise Fail("depth")
        self.pos += 1
        # Targets still open below this object: on the path, and deeper than `depth`.
        prefix = {j for j in (on_path if depth > 0 else range(len(self.targets))) if len(self.targets[j][0]) > depth}
        seen = set()
        self.ws()
        if self.peek() == b"}":
            self.pos += 1
            return
        while True:
            self.ws()
            if self.peek() != b'"':
                self.take()
                raise Fail("syntax")
            raw = self.string()
            key = decode_key(raw)
            matched = set()
            if key is not None and len(key) <= KEY_MAX:
                for j in prefix:
                    toks = self.targets[j][0]
                    if d <= len(toks) and toks[d - 1] == key:
                        if j in seen:
                            self.dup = True
                        seen.add(j)
                        matched.add(j)
            self.ws()
            if self.take() != b":":
                raise Fail("syntax")
            self.ws()
            self.value(d, on_path=matched, at_key=d)
            self.ws()
            c = self.take()
            if c == b"}":
                return
            if c != b",":
                raise Fail("syntax")

    def arr(self, depth):
        if depth + 1 > D_MAX:
            raise Fail("depth")
        self.pos += 1
        self.ws()
        if self.peek() == b"]":
            self.pos += 1
            return
        while True:
            self.ws()
            self.value(depth + 1, on_path=set(), at_key=None)
            self.ws()
            c = self.take()
            if c == b"]":
                return
            if c != b",":
                raise Fail("syntax")

    def string(self):
        """Consume a string; return its raw content bytes (between the quotes)."""
        self.pos += 1
        start = self.pos
        while True:
            c = self.take()
            if c == b'"':
                return self.b[start:self.pos - 1]
            if c == b"\\":
                e = self.take()
                if e == b"u":
                    for _ in range(4):
                        if self.take() not in b"0123456789abcdefABCDEF":
                            raise Fail("syntax")
                elif e not in b'"\\/bfnrt':
                    raise Fail("syntax")
            elif c[0] < 0x20:
                raise Fail("syntax")

    def number(self):
        if self.peek() == b"-":
            self.pos += 1
        c = self.take()
        if c == b"0":
            pass
        elif c.isdigit():
            while (self.peek() or b"").isdigit() and self.peek():
                self.pos += 1
        else:
            raise Fail("syntax")
        if self.peek() == b".":
            self.pos += 1
            if not self.take().isdigit():
                raise Fail("syntax")
            while (self.peek() or b"").isdigit() and self.peek():
                self.pos += 1
        if self.peek() in (b"e", b"E"):
            self.pos += 1
            c = self.take()
            if c in (b"+", b"-"):
                c = self.take()
            if not c.isdigit():
                raise Fail("syntax")
            while (self.peek() or b"").isdigit() and self.peek():
                self.pos += 1

    # -------------------------------------------------- eligibility
    def candidate(self, j, raw, open_q, close_q):
        t = self.targets[j][1]
        if b"\\" in raw:
            return
        if t["op"] == "bool":
            ok = raw in (b"true", b"false")
        else:
            ok = False
            if INT_RE.fullmatch(raw):
                v = int(raw)
                if abs(v) <= U64_MAX:
                    lo, hi = (I64_MIN, I64_MAX) if t.get("int64_exact") else (-MAX_SAFE, MAX_SAFE)
                    lo, hi = max(t.get("min", I64_MIN), lo), min(t.get("max", I64_MAX), hi)
                    ok = lo <= v <= hi
        if ok:
            self.spans.append([open_q, close_q])


def plan(body, targets, max_spans):
    p_u = utf8_error_pos(body)
    limit = len(body) if p_u is None else p_u
    p = Planner(body, limit, targets, max_spans)
    try:
        p.document()
    except Stop:
        return {"outcome": "syntax"}
    except Fail as f:
        if p_u is not None and p_u == len(body) and f.kind == "syntax":
            return {"outcome": "syntax"}
        return {"outcome": f.kind}
    if p_u is not None:
        return {"outcome": "syntax"}
    if p.dup:
        return {"outcome": "dup"}
    if len(p.spans) > max_spans:
        return {"outcome": "spanlimit"}
    if not p.spans:
        return {"outcome": "nomatch"}
    return {"outcome": "splice", "spans": p.spans}
