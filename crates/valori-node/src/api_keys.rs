// Copyright (c) 2025 Varshith Gudur. Dual-licensed under MIT OR Apache-2.0.
//! Per-tenant API key management for Phase 3.5.
//!
//! Keys are stored hashed (BLAKE3, applied to a high-entropy random token)
//! in a JSON file.  The raw token is shown exactly once at creation time.
//! Three scope tiers: `read_only` < `read_write` < `admin`.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::RwLock;
use std::time::{SystemTime, UNIX_EPOCH};

// ── Scope ────────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApiScope {
    ReadOnly,
    ReadWrite,
    Admin,
}

impl ApiScope {
    /// Returns `true` when this scope is at least as permissive as `required`.
    pub fn satisfies(&self, required: &ApiScope) -> bool {
        match required {
            ApiScope::ReadOnly => true,
            ApiScope::ReadWrite => matches!(self, ApiScope::ReadWrite | ApiScope::Admin),
            ApiScope::Admin => matches!(self, ApiScope::Admin),
        }
    }
}

impl std::fmt::Display for ApiScope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiScope::ReadOnly => write!(f, "read_only"),
            ApiScope::ReadWrite => write!(f, "read_write"),
            ApiScope::Admin => write!(f, "admin"),
        }
    }
}

// ── Stored record ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiKeyRecord {
    pub id: String,
    pub scope: ApiScope,
    /// Deprecated single-collection convenience field — kept so the
    /// pre-existing create-key request/response shape (and any already
    /// on-disk `keys.json`) keeps working unchanged. Always kept in sync
    /// with `collections` at construction time (WP2 B2/B6): `Some(c)` here
    /// means `collections == [c]`; `None` here means `collections` is
    /// empty. Enforcement code (`permits_collection`) reads `collections`,
    /// never this field directly.
    pub collection: Option<String>,
    /// WP2 B2/B6: the authoritative, forward-compatible collection scope.
    /// Empty = unrestricted (the key can reach any collection its scope
    /// tier otherwise permits). One or more entries = the key may only
    /// reach exactly those collections — this is what makes "a
    /// customer-support application has `products` and `customer_data`
    /// but not `financial_records`" representable today without a future
    /// schema change: the data model already supports N collections, WP2
    /// just doesn't expose a multi-collection creation API yet (deferred
    /// to the application-runtime phase named in the brief as out of
    /// scope here).
    #[serde(default)]
    pub collections: Vec<String>,
    pub description: Option<String>,
    pub created_at: u64,
    /// Unix epoch seconds after which this key is invalid. `None` preserves
    /// existing long-lived keys.
    #[serde(default)]
    pub expires_at: Option<u64>,
    /// Optional exact `"METHOD /path"` capability fence. `None` means the key
    /// can use every route permitted by its scope.
    #[serde(default)]
    pub restricted_to_route: Option<String>,
    /// Optional exact project-id fence. When set, requests authenticated by
    /// this key must present the same `x-valori-project-id` header.
    #[serde(default)]
    pub restricted_to_project_id: Option<String>,
    /// BLAKE3 of the raw token string (`"vk_<64 hex>"`).
    pub token_hash: [u8; 32],
    /// First 8 characters of the raw token, for operator identification.
    pub prefix: String,
}

// ── API response types ────────────────────────────────────────────────────────

/// Returned only at key creation — contains the plain-text token.
#[derive(Serialize)]
pub struct ApiKeyCreated {
    pub id: String,
    /// Full plain-text token — shown exactly once; not stored.
    pub token: String,
    pub scope: ApiScope,
    pub collection: Option<String>,
    /// WP2 B2/B6: the authoritative collection scope — see
    /// `ApiKeyRecord::collections`'s doc comment.
    pub collections: Vec<String>,
    pub description: Option<String>,
    pub created_at: u64,
    pub expires_at: Option<u64>,
    pub restricted_to_route: Option<String>,
    pub restricted_to_project_id: Option<String>,
}

/// Safe representation for listing — token hash and raw bytes never exposed.
#[derive(Serialize)]
pub struct ApiKeyMasked {
    pub id: String,
    pub scope: ApiScope,
    pub collection: Option<String>,
    /// WP2 B2/B6: see `ApiKeyRecord::collections`'s doc comment.
    pub collections: Vec<String>,
    pub description: Option<String>,
    pub created_at: u64,
    pub expires_at: Option<u64>,
    pub restricted_to_route: Option<String>,
    pub restricted_to_project_id: Option<String>,
    pub expired: bool,
    /// First 8 chars of the token (e.g. `"vk_a3f2b1"`) for operator recognition.
    pub prefix: String,
}

impl From<&ApiKeyRecord> for ApiKeyMasked {
    fn from(r: &ApiKeyRecord) -> Self {
        ApiKeyMasked {
            id: r.id.clone(),
            scope: r.scope.clone(),
            collection: r.collection.clone(),
            collections: r.collections.clone(),
            description: r.description.clone(),
            created_at: r.created_at,
            expires_at: r.expires_at,
            restricted_to_route: r.restricted_to_route.clone(),
            restricted_to_project_id: r.restricted_to_project_id.clone(),
            expired: r.is_expired(now_secs()),
            prefix: r.prefix.clone(),
        }
    }
}

impl ApiKeyRecord {
    pub fn is_expired(&self, now: u64) -> bool {
        self.expires_at.is_some_and(|expires_at| now >= expires_at)
    }

    pub fn permits_route(&self, method: &axum::http::Method, path: &str) -> bool {
        match self.restricted_to_route.as_deref() {
            Some(route) => route == format!("{} {}", method.as_str(), path),
            None => true,
        }
    }

    pub fn permits_project(&self, project_id_header: Option<&str>) -> bool {
        match self.restricted_to_project_id.as_deref() {
            Some(project_id) => project_id_header == Some(project_id),
            None => true,
        }
    }

    /// WP2 B4: `true` when this key has no collection restriction at all
    /// (`collections` empty). Project-wide operations (snapshot, export,
    /// WAL/timeline, verify, admin) require this — a collection-scoped
    /// key must never reach them, regardless of its scope tier, because
    /// every one of those operations exposes or touches every collection
    /// in the project, not just the key's authorized set.
    pub fn is_unrestricted_to_collections(&self) -> bool {
        self.collections.is_empty()
    }

    /// WP2 B4/B5: `true` when this key may operate on collection `name`.
    /// An unrestricted key (`collections` empty) permits anything; a
    /// restricted key permits only an exact, case-sensitive match against
    /// one of its `collections` entries. Collection names are compared as
    /// opaque strings supplied by the caller at key-creation time — this
    /// function makes no assumption about how many entries `collections`
    /// holds, so it already supports the future multi-collection case
    /// (B6) without any change here.
    pub fn permits_collection(&self, name: &str) -> bool {
        self.is_unrestricted_to_collections() || self.collections.iter().any(|c| c == name)
    }
}

// ── Authorization context (WP2 B3) ──────────────────────────────────────────

/// The authenticated identity for one request, inserted into axum request
/// extensions by `auth_guard_v2`/`cluster_auth_guard` BEFORE the handler
/// runs, and read back out by any handler that needs to authorize a
/// collection- or project-scoped operation (`Extension<AuthContext>`).
///
/// Centralizing this here (reused by both routers, both middleware
/// functions, and every handler that needs it) is what B3 asks for
/// instead of a parallel authentication system: it carries exactly the
/// already-verified identity the middleware established, never a
/// client-supplied project id or collection name taken on faith.
#[derive(Debug, Clone)]
pub enum AuthContext {
    /// Authenticated via a scoped API key — collection/project restrictions
    /// from the key record apply.
    ApiKey(std::sync::Arc<ApiKeyRecord>),
    /// Authenticated via the legacy static `VALORI_AUTH_TOKEN` — treated as
    /// fully unrestricted (this token's whole reason to exist predates
    /// per-collection scoping; narrowing it now would silently break every
    /// existing deployment that relies on it for full access).
    LegacyToken,
    /// No authentication configured at all (`VALORI_AUTH_TOKEN` unset and
    /// no keys exist) — the explicit, documented local-dev/embedded
    /// posture (`docs/THREAT_MODEL.md`). Also fully unrestricted: B3
    /// requires preserving this case exactly as-is.
    Unauthenticated,
}

impl AuthContext {
    /// Authorize this request against collection `name`. `Ok(())` lets the
    /// caller proceed; `Err(StatusCode::FORBIDDEN)` means the authenticated
    /// identity is not permitted to touch this specific collection. Never
    /// returns `NOT_FOUND` or any other code that would let an unauthorized
    /// caller distinguish "collection doesn't exist" from "collection
    /// exists but you can't see it" (B5: "unauthorized resource discovery
    /// through error responses").
    pub fn authorize_collection(&self, name: &str) -> Result<(), axum::http::StatusCode> {
        match self {
            AuthContext::ApiKey(record) if !record.permits_collection(name) => {
                Err(axum::http::StatusCode::FORBIDDEN)
            }
            _ => Ok(()),
        }
    }

    /// Authorize a request that omitted its `collection` parameter
    /// entirely (targeting the legacy, possibly-unnamed default
    /// namespace). B5: a collection-scoped key has no implicit default to
    /// fall back to — it must always name an explicit, permitted
    /// collection. Equivalent to `authorize_project_wide`, exposed under
    /// its own name so call sites read as "the caller didn't name a
    /// collection," not "this is an admin endpoint."
    pub fn authorize_collection_omitted(&self) -> Result<(), axum::http::StatusCode> {
        self.authorize_project_wide()
    }

    /// Authorize a project-wide operation (snapshot save/restore, project
    /// export/import, WAL/timeline access spanning every collection, state
    /// verification, other admin operations) — these touch or expose every
    /// collection in the project, so a collection-scoped key must never
    /// reach them even if its scope tier is `Admin` (B4).
    pub fn authorize_project_wide(&self) -> Result<(), axum::http::StatusCode> {
        match self {
            AuthContext::ApiKey(record) if !record.is_unrestricted_to_collections() => {
                Err(axum::http::StatusCode::FORBIDDEN)
            }
            _ => Ok(()),
        }
    }

    /// Convenience wrapper over `authorize_collection`/`authorize_collection_omitted`
    /// for the common "the request carries an `Option<&str>` collection
    /// field" shape — every non-shared vector/graph-rag handler uses this
    /// exact pattern.
    pub fn authorize_collection_opt(
        &self,
        collection: Option<&str>,
    ) -> Result<(), axum::http::StatusCode> {
        match collection {
            Some(name) => self.authorize_collection(name),
            None => self.authorize_collection_omitted(),
        }
    }

    /// Verify this identity may delegate `requested_collections` to a NEW
    /// key it is about to create — a credential must never be able to mint
    /// another one with broader reach than itself. `requested_collections`
    /// is the new key's resolved scope (empty = the new key would be
    /// unrestricted).
    ///
    /// `/v1/keys` already requires Admin scope at the route level
    /// (`required_scope`), so every caller that reaches this point can
    /// already create *some* key — but without this check, a
    /// collection-scoped Admin key (e.g. `collections: ["products"]`) could
    /// mint a brand-new key with `collections: []` (fully unrestricted) or
    /// naming a collection outside its own set, escalating beyond the
    /// boundary it was itself confined to. `LegacyToken`/`Unauthenticated`
    /// and an unrestricted `ApiKey` may grant anything (both are already
    /// themselves unrestricted, so there is nothing to escalate past); a
    /// restricted `ApiKey` may only grant a non-empty subset of its own
    /// `collections` — never an unrestricted key, and never a name it does
    /// not itself hold.
    pub fn authorize_delegation(
        &self,
        requested_collections: &[String],
    ) -> Result<(), axum::http::StatusCode> {
        match self {
            AuthContext::ApiKey(record) if !record.is_unrestricted_to_collections() => {
                if requested_collections.is_empty() {
                    return Err(axum::http::StatusCode::FORBIDDEN);
                }
                if requested_collections
                    .iter()
                    .all(|name| record.collections.contains(name))
                {
                    Ok(())
                } else {
                    Err(axum::http::StatusCode::FORBIDDEN)
                }
            }
            _ => Ok(()),
        }
    }
}

/// Resolve a key-creation request's `collection`/`collections` inputs into
/// one authoritative list, exactly as `KeyStore::create` stores it — pulled
/// out as its own function so a caller (e.g. `create_key_handler`) can
/// compute the SAME effective scope `create()` is about to store, in order
/// to authorize it (via `AuthContext::authorize_delegation`) before ever
/// calling `create()`.
pub fn effective_collections(
    collection: &Option<String>,
    collections: &Option<Vec<String>>,
) -> Vec<String> {
    match collections {
        Some(list) if !list.is_empty() => list.clone(),
        _ => collection.clone().into_iter().collect(),
    }
}

// ── Key store ─────────────────────────────────────────────────────────────────

pub struct KeyStore {
    /// Primary index: token_hash → record.
    by_hash: RwLock<HashMap<[u8; 32], ApiKeyRecord>>,
    /// Secondary index: id → token_hash (for O(1) revoke).
    id_to_hash: RwLock<HashMap<String, [u8; 32]>>,
    path: Option<PathBuf>,
}

impl KeyStore {
    pub fn new(path: Option<PathBuf>) -> Self {
        let ks = KeyStore {
            by_hash: RwLock::new(HashMap::new()),
            id_to_hash: RwLock::new(HashMap::new()),
            path,
        };
        ks.load();
        ks
    }

    pub fn is_empty(&self) -> bool {
        self.by_hash.read().unwrap().is_empty()
    }

    /// Look up a presented bearer token. Returns `None` if not found or expired.
    pub fn lookup(&self, raw_token: &str) -> Option<ApiKeyRecord> {
        let hash = hash_token(raw_token);
        let record = self.by_hash.read().unwrap().get(&hash).cloned()?;
        if record.is_expired(now_secs()) {
            None
        } else {
            Some(record)
        }
    }

    /// Create a new key and persist.
    ///
    /// WP2 B2/B6: `collections` (plural) is the authoritative, forward-
    /// compatible scope — when given and non-empty, it wins. `collection`
    /// (singular) is the pre-existing convenience field; when `collections`
    /// is absent/empty it is used instead (as a one-element list), so
    /// every caller that only ever passed the singular field keeps working
    /// unchanged. `collection`'s own stored value is always derived from
    /// whichever input won, as the first entry (or `None` if unrestricted),
    /// purely for the deprecated single-value display field — enforcement
    /// never reads it.
    pub fn create(
        &self,
        scope: ApiScope,
        collection: Option<String>,
        collections: Option<Vec<String>>,
        description: Option<String>,
        ttl_seconds: Option<u64>,
        restricted_to_route: Option<String>,
        restricted_to_project_id: Option<String>,
    ) -> ApiKeyCreated {
        let raw = generate_token();
        let hash = hash_token(&raw);
        let id = simple_id();
        let prefix = raw.chars().take(8).collect::<String>();
        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let expires_at = ttl_seconds.map(|ttl| created_at.saturating_add(ttl));
        let collections = effective_collections(&collection, &collections);
        let collection = collections.first().cloned();

        let record = ApiKeyRecord {
            id: id.clone(),
            scope: scope.clone(),
            collection: collection.clone(),
            collections: collections.clone(),
            description: description.clone(),
            created_at,
            expires_at,
            restricted_to_route: restricted_to_route.clone(),
            restricted_to_project_id: restricted_to_project_id.clone(),
            token_hash: hash,
            prefix: prefix.clone(),
        };

        {
            let mut bh = self.by_hash.write().unwrap();
            let mut ih = self.id_to_hash.write().unwrap();
            bh.insert(hash, record);
            ih.insert(id.clone(), hash);
        }
        self.save();

        ApiKeyCreated {
            id,
            token: raw,
            scope,
            collection,
            collections,
            description,
            created_at,
            expires_at,
            restricted_to_route,
            restricted_to_project_id,
        }
    }

    /// Revoke a key by ID.  Returns `true` if found and removed.
    pub fn revoke(&self, id: &str) -> bool {
        let mut ih = self.id_to_hash.write().unwrap();
        if let Some(hash) = ih.remove(id) {
            self.by_hash.write().unwrap().remove(&hash);
            drop(ih);
            self.save();
            true
        } else {
            false
        }
    }

    /// Snapshot of all keys for listing.
    pub fn list(&self) -> Vec<ApiKeyMasked> {
        let bh = self.by_hash.read().unwrap();
        let mut keys: Vec<ApiKeyMasked> = bh.values().map(ApiKeyMasked::from).collect();
        keys.sort_by_key(|k| k.created_at);
        keys
    }

    fn load(&self) {
        let Some(ref path) = self.path else { return };
        let Ok(data) = std::fs::read(path) else {
            return;
        };
        let Ok(records) = serde_json::from_slice::<Vec<ApiKeyRecord>>(&data) else {
            return;
        };
        let mut bh = self.by_hash.write().unwrap();
        let mut ih = self.id_to_hash.write().unwrap();
        for r in records {
            ih.insert(r.id.clone(), r.token_hash);
            bh.insert(r.token_hash, r);
        }
    }

    fn save(&self) {
        let Some(ref path) = self.path else { return };
        let bh = self.by_hash.read().unwrap();
        let records: Vec<&ApiKeyRecord> = bh.values().collect();
        let json = match serde_json::to_vec_pretty(&records) {
            Ok(j) => j,
            Err(e) => {
                tracing::error!("key store serialize failed: {e}");
                return;
            }
        };
        // M-5: Atomic write (temp + rename) so a crash mid-write never corrupts the file.
        // Set 0600 permissions so other users on the system cannot read token hashes.
        let tmp = path.with_extension("tmp");
        if let Err(e) = std::fs::write(&tmp, &json) {
            tracing::error!("key store write failed: {e}");
            return;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        }
        if let Err(e) = std::fs::rename(&tmp, path) {
            tracing::error!("key store atomic rename failed: {e}");
        }
    }
}

// ── Scope classification (used by auth middleware) ─────────────────────────────

/// Determine the minimum scope required for a request based on method + path.
pub fn required_scope(method: &axum::http::Method, path: &str) -> ApiScope {
    // Admin-only: key management, snapshot operations, storage operations,
    // and replication endpoints (H-4: replication streams expose ALL namespaces).
    if path.starts_with("/v1/keys")
        || path.starts_with("/internal/")
        || path.starts_with("/v1/snapshot")
        || path.starts_with("/v1/storage")
        || path.starts_with("/v1/replication")
    {
        return ApiScope::Admin;
    }
    // Phase API-2 (§17, audit row 34): changing cluster membership or forcing
    // a Raft snapshot reconfigures the deployment. Prefix-derivation used to
    // land these on `read_write`, so any writer key could add or evict a node.
    // The read-only `/v1/cluster/*` endpoints are handled by the GET rule below.
    if path == "/v1/cluster/add-node"
        || path == "/v1/cluster/remove-node"
        || path == "/v1/cluster/snapshot"
    {
        return ApiScope::Admin;
    }
    // Read-only POSTs (search endpoints use POST for the query body).
    //
    // Phase API-2 (§17, audit row 35): `/v1/search/multi` and `/v1/graphrag`
    // are pure reads that happen to carry their query in a body. They did not
    // literally end in `/search`, so prefix-derivation demanded `read_write`
    // and a read-only key could not run a cross-collection or GraphRAG query.
    if path == "/search"
        || path.ends_with("/search")
        || path == "/v1/search/multi"
        || path == "/v1/graphrag"
        || path.starts_with("/v1/memory/search")
        || path.starts_with("/v1/proof")
        || path == "/timeline"
        || path == "/v1/timeline"
        || path == "/health"
        || path == "/metrics"
        || path == "/version"
    {
        return ApiScope::ReadOnly;
    }
    // GET is always read-only.
    if method == axum::http::Method::GET {
        return ApiScope::ReadOnly;
    }
    // All other POST/DELETE/PUT are write operations.
    ApiScope::ReadWrite
}

// ── Auth state (passed into middleware via closure) ────────────────────────────

pub struct AuthState {
    pub key_store: std::sync::Arc<KeyStore>,
    pub legacy_token: Option<String>,
}

impl AuthState {
    pub fn has_any_auth(&self) -> bool {
        self.legacy_token.is_some() || !self.key_store.is_empty()
    }
}

// ── Token utilities ───────────────────────────────────────────────────────────

fn bytes_to_hex(b: &[u8]) -> String {
    b.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn hash_token(token: &str) -> [u8; 32] {
    *blake3::hash(token.as_bytes()).as_bytes()
}

fn generate_token() -> String {
    let raw = os_random_32();
    format!("vk_{}", bytes_to_hex(&raw))
}

fn simple_id() -> String {
    // Deterministic unique ID: BLAKE3 of token + time.
    let t = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .subsec_nanos();
    let seed = os_random_32();
    let h = blake3::hash(&[&seed[..], &t.to_le_bytes()[..]].concat());
    format!("key_{}", &bytes_to_hex(h.as_bytes())[..16])
}

fn os_random_32() -> [u8; 32] {
    let mut buf = [0u8; 32];
    // getrandom uses the OS CSPRNG on all platforms (urandom, BCryptGenRandom,
    // getentropy, …). No fallback to time+pid (H-3).
    getrandom::getrandom(&mut buf).expect("OS CSPRNG unavailable — cannot generate secure token");
    buf
}
