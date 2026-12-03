//! Shared domain types: modes, identities, routes.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Mode {
    #[serde(rename = "OFF")]
    Off,
    #[serde(rename = "OBSERVE")]
    Observe,
    #[serde(rename = "ENFORCE")]
    Enforce,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Off, Mode::Observe, Mode::Enforce];

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Off => "OFF",
            Mode::Observe => "OBSERVE",
            Mode::Enforce => "ENFORCE",
        }
    }
}

/// Who is acting. Set by `wg-api` from the authenticated caller (D1 token, room token) or by the keyed
/// registry after a signature check. Never taken from a request body (§4.4 rule 3).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Identity {
    pub kind: IdentityKind,
    pub id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdentityKind {
    /// A D1 agent token (by token id, never the token itself).
    D1,
    /// A sandbox room session (`room-<n>:<hex>`).
    Room,
    /// An unauthenticated demo dashboard session (sandbox_demo approvals).
    DemoSession,
    /// A keyed approver from `policy/approvers.toml`, after its signature verified.
    Keyed,
    /// The demo profile's automatic A1.
    AutoDemo,
    /// The controller itself (timers, breaker, revocation watcher).
    Controller,
}

impl Identity {
    pub fn new(kind: IdentityKind, id: &str) -> Identity {
        Identity { kind, id: id.to_string() }
    }

    pub fn auto_demo() -> Identity {
        Identity::new(IdentityKind::AutoDemo, AUTO_DEMO_APPROVER_ID)
    }

    pub fn controller() -> Identity {
        Identity::new(IdentityKind::Controller, "wg-controller")
    }

    pub fn label(&self) -> String {
        let k = match self.kind {
            IdentityKind::D1 => "d1",
            IdentityKind::Room => "room",
            IdentityKind::DemoSession => "demo",
            IdentityKind::Keyed => "keyed",
            IdentityKind::AutoDemo => "auto",
            IdentityKind::Controller => "controller",
        };
        format!("{k}:{}", self.id)
    }
}

/// `approver_id` of the demo profile's automatic A1 approvals.
pub const AUTO_DEMO_APPROVER_ID: &str = "auto_demo:demo";

/// One route of the route table. Only `guardable` routes (filter slot and tap configured before the
/// incident) can carry a graft.
#[derive(Debug, Clone)]
pub struct RouteEntry {
    /// Stable enum value for typed features and runtime keys (`items_post`).
    pub route_id: String,
    pub method: String,
    pub path: String,
    pub guardable: bool,
    pub slot_id: String,
    /// The route schema from the OpenAPI spec (refuses unsupported keywords).
    pub schema: wg_verifier::schema::RouteSchema,
    pub openapi_spec_sha256: String,
    /// A valid request body, the base for canary and retire vectors.
    pub sample_body: serde_json::Value,
    /// Further endpoints in scope for the retire probe (method, path). The route itself is always included.
    pub extra_endpoints: Vec<(String, String)>,
}

impl RouteEntry {
    pub fn matches(&self, method: &str, path: &str) -> bool {
        self.method == method && self.path == path
    }

    /// The pointers the spec declares as integers: the only pointers typed features may name (§9.3).
    pub fn integer_pointers(&self) -> Vec<String> {
        fn esc(t: &str) -> String {
            t.replace('~', "~0").replace('/', "~1")
        }
        fn walk(n: &wg_verifier::schema::Node, prefix: &str, out: &mut Vec<String>, depth: u32) {
            if depth > 8 {
                return;
            }
            for (k, c) in &n.props {
                let p = format!("{prefix}/{}", esc(k));
                if c.ty == wg_verifier::schema::Ty::Integer {
                    out.push(p.clone());
                }
                if c.ty == wg_verifier::schema::Ty::Object {
                    walk(c, &p, out, depth + 1);
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.schema.request, "", &mut out, 1);
        out
    }
}
