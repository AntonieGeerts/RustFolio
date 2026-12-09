//! `WP_Session_Tokens` / `WP_User_Meta_Session_Tokens` and the session helpers in
//! user.php (`wp_get_session_token`, `wp_get_all_sessions`, `wp_destroy_current_session`,
//! `wp_destroy_other_sessions`, `wp_destroy_all_sessions`).
//!
//! Sessions are stored in the `session_tokens` user meta as a PHP-serialized array keyed by
//! `hash( 'sha256', $token )`; each session is an array with `expiration`, `ip`, `ua`,
//! `login` (plus anything added by the `attach_session_information` filter).
//!
//! Alternative storage backends: register a [`SessionStoreFactory`] under a class name in
//! the [`SessionManagers`] registry and return that name from the `session_token_manager`
//! filter (exactly like WordPress' filter returning a class name).

use crate::cookies::wp_parse_auth_cookie;
use crate::crypto::sha256_hex;
use crate::users::{
    delete_user_meta, delete_user_meta_for_all_users, get_user_meta_single, update_user_meta,
};
use indexmap::IndexMap;
use rf_core::hooks::{apply_filters, has_filter};
use rf_core::php::{to_php_string, truthy, value_intval};
use rf_core::{Ctx, Map, RfResult, Value, json};
use std::collections::HashMap;
use std::sync::Arc;

/// Storage backend for session tokens (the abstract methods of `WP_Session_Tokens`).
/// Sessions are keyed by verifier (`sha256( token )`).
pub trait SessionStore {
    /// `get_sessions()` — all *valid* sessions.
    fn get_sessions(&self, ctx: &Ctx) -> RfResult<IndexMap<String, Value>>;
    /// `get_session( $verifier )`.
    fn get_session(&self, ctx: &Ctx, verifier: &str) -> RfResult<Option<Value>> {
        Ok(self.get_sessions(ctx)?.shift_remove(verifier))
    }
    /// `update_session( $verifier, $session )` — `None` (or a falsy session) removes it.
    fn update_session(&self, ctx: &Ctx, verifier: &str, session: Option<Value>) -> RfResult<()>;
    /// `destroy_other_sessions( $verifier )`.
    fn destroy_other_sessions(&self, ctx: &Ctx, verifier: &str) -> RfResult<()>;
    /// `destroy_all_sessions()`.
    fn destroy_all_sessions(&self, ctx: &Ctx) -> RfResult<()>;
}

/// Creates a store for a user id.
pub type SessionStoreFactory = Arc<dyn Fn(u64) -> Box<dyn SessionStore> + Send + Sync>;
/// `drop_sessions()` for a backend (destroy all sessions for all users).
pub type SessionDropFn = Arc<dyn Fn(&Ctx) -> RfResult<()> + Send + Sync>;

/// Boot registry of session managers by class name (besides the built-in
/// `WP_User_Meta_Session_Tokens`).
#[derive(Default)]
pub struct SessionManagers {
    pub managers: HashMap<String, (SessionStoreFactory, SessionDropFn)>,
}

/// The default manager class name.
pub const DEFAULT_SESSION_MANAGER: &str = "WP_User_Meta_Session_Tokens";

fn manager_name(ctx: &Ctx) -> String {
    if !has_filter(ctx, "session_token_manager") {
        return DEFAULT_SESSION_MANAGER.to_string();
    }
    to_php_string(&apply_filters(
        ctx,
        "session_token_manager",
        json!(DEFAULT_SESSION_MANAGER),
        &[],
    ))
}

/// `is_still_valid( $session )`: `$session['expiration'] >= time()`.
fn is_still_valid(ctx: &Ctx, session: &Value) -> bool {
    match session.get("expiration") {
        Some(e) if !e.is_null() => value_intval(e) >= ctx.time(),
        _ => false,
    }
}

/// `WP_User_Meta_Session_Tokens`.
pub struct UserMetaSessionTokens {
    pub user_id: u64,
}

impl UserMetaSessionTokens {
    fn update_sessions(&self, ctx: &Ctx, sessions: IndexMap<String, Value>) -> RfResult<()> {
        if !sessions.is_empty() {
            let m: Map<String, Value> = sessions.into_iter().collect();
            update_user_meta(ctx, self.user_id, "session_tokens", &Value::Object(m))?;
        } else {
            delete_user_meta(ctx, self.user_id, "session_tokens")?;
        }
        Ok(())
    }

    /// `WP_User_Meta_Session_Tokens::drop_sessions()`.
    pub fn drop_sessions(ctx: &Ctx) -> RfResult<()> {
        delete_user_meta_for_all_users(ctx, "session_tokens")?;
        Ok(())
    }
}

impl SessionStore for UserMetaSessionTokens {
    fn get_sessions(&self, ctx: &Ctx) -> RfResult<IndexMap<String, Value>> {
        let raw = get_user_meta_single(ctx, self.user_id, "session_tokens")?;
        let entries: Vec<(String, Value)> = match raw {
            Some(Value::Object(m)) => m.into_iter().collect(),
            Some(Value::Array(a)) => a
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => return Ok(IndexMap::new()),
        };
        Ok(entries
            .into_iter()
            .map(|(k, v)| {
                // prepare_session(): legacy int sessions become ['expiration' => int].
                let v = if v.is_i64() || v.is_u64() {
                    json!({ "expiration": v })
                } else {
                    v
                };
                (k, v)
            })
            .filter(|(_, v)| is_still_valid(ctx, v))
            .collect())
    }

    fn update_session(&self, ctx: &Ctx, verifier: &str, session: Option<Value>) -> RfResult<()> {
        let mut sessions = self.get_sessions(ctx)?;
        match session {
            Some(s) if truthy(&s) => {
                sessions.insert(verifier.to_string(), s);
            }
            _ => {
                sessions.shift_remove(verifier);
            }
        }
        self.update_sessions(ctx, sessions)
    }

    fn destroy_other_sessions(&self, ctx: &Ctx, verifier: &str) -> RfResult<()> {
        let session = self.get_session(ctx, verifier)?.unwrap_or(Value::Null);
        let mut m = IndexMap::new();
        m.insert(verifier.to_string(), session);
        self.update_sessions(ctx, m)
    }

    fn destroy_all_sessions(&self, ctx: &Ctx) -> RfResult<()> {
        self.update_sessions(ctx, IndexMap::new())
    }
}

/// `WP_Session_Tokens` — the token manager for one user.
pub struct SessionTokens {
    pub user_id: u64,
    store: Box<dyn SessionStore>,
}

impl SessionTokens {
    /// `WP_Session_Tokens::get_instance( $user_id )` (honours `session_token_manager`).
    pub fn get_instance(ctx: &Ctx, user_id: u64) -> SessionTokens {
        let name = manager_name(ctx);
        if name != DEFAULT_SESSION_MANAGER {
            if let Some((factory, _)) = ctx
                .reg::<SessionManagers>()
                .and_then(|r| r.managers.get(&name))
            {
                return SessionTokens {
                    user_id,
                    store: factory(user_id),
                };
            }
            tracing::warn!(
                "session_token_manager '{name}' is not registered; using {DEFAULT_SESSION_MANAGER}"
            );
        }
        SessionTokens {
            user_id,
            store: Box::new(UserMetaSessionTokens { user_id }),
        }
    }

    /// A manager over an explicit store.
    pub fn with_store(user_id: u64, store: Box<dyn SessionStore>) -> SessionTokens {
        SessionTokens { user_id, store }
    }

    /// `hash_token( $token )` — sha256 hex.
    pub fn hash_token(token: &str) -> String {
        sha256_hex(token)
    }

    /// `get( $token )`.
    pub fn get(&self, ctx: &Ctx, token: &str) -> RfResult<Option<Value>> {
        self.store.get_session(ctx, &Self::hash_token(token))
    }

    /// `verify( $token )`.
    pub fn verify(&self, ctx: &Ctx, token: &str) -> RfResult<bool> {
        Ok(self
            .store
            .get_session(ctx, &Self::hash_token(token))?
            .is_some_and(|s| truthy(&s)))
    }

    /// `create( $expiration )`: stores a new session (with `attach_session_information`,
    /// `expiration`, `ip`, `ua`, `login`) and returns the 43-char token.
    pub fn create(&self, ctx: &Ctx, expiration: i64) -> RfResult<String> {
        let mut session = if has_filter(ctx, "attach_session_information") {
            apply_filters(
                ctx,
                "attach_session_information",
                json!([]),
                &[json!(self.user_id)],
            )
        } else {
            json!([])
        };
        if !session.is_object() {
            let mut m = Map::new();
            if let Value::Array(a) = session {
                for (i, v) in a.into_iter().enumerate() {
                    m.insert(i.to_string(), v);
                }
            }
            session = Value::Object(m);
        }
        let m = session.as_object_mut().expect("object");
        m.insert("expiration".into(), json!(expiration));
        if !ctx.req.remote_addr.is_empty() {
            m.insert("ip".into(), json!(ctx.req.remote_addr));
        }
        let ua = ctx.req.user_agent();
        if !ua.is_empty() {
            m.insert("ua".into(), json!(ua));
        }
        m.insert("login".into(), json!(ctx.time()));
        let token = crate::password::wp_generate_password(ctx, 43, false, false);
        self.update(ctx, &token, session)?;
        Ok(token)
    }

    /// `update( $token, $session )`.
    pub fn update(&self, ctx: &Ctx, token: &str, session: Value) -> RfResult<()> {
        self.store
            .update_session(ctx, &Self::hash_token(token), Some(session))
    }

    /// `destroy( $token )`.
    pub fn destroy(&self, ctx: &Ctx, token: &str) -> RfResult<()> {
        self.store
            .update_session(ctx, &Self::hash_token(token), None)
    }

    /// `destroy_others( $token_to_keep )`.
    pub fn destroy_others(&self, ctx: &Ctx, token_to_keep: &str) -> RfResult<()> {
        let verifier = Self::hash_token(token_to_keep);
        if self
            .store
            .get_session(ctx, &verifier)?
            .is_some_and(|s| truthy(&s))
        {
            self.store.destroy_other_sessions(ctx, &verifier)
        } else {
            self.store.destroy_all_sessions(ctx)
        }
    }

    /// `destroy_all()`.
    pub fn destroy_all(&self, ctx: &Ctx) -> RfResult<()> {
        self.store.destroy_all_sessions(ctx)
    }

    /// `get_all()` — all valid sessions (values only).
    pub fn get_all(&self, ctx: &Ctx) -> RfResult<Vec<Value>> {
        Ok(self.store.get_sessions(ctx)?.into_values().collect())
    }

    /// `WP_Session_Tokens::destroy_all_for_all_users()`.
    pub fn destroy_all_for_all_users(ctx: &Ctx) -> RfResult<()> {
        let name = manager_name(ctx);
        if name != DEFAULT_SESSION_MANAGER
            && let Some((_, drop)) = ctx
                .reg::<SessionManagers>()
                .and_then(|r| r.managers.get(&name))
            {
                return drop(ctx);
            }
        UserMetaSessionTokens::drop_sessions(ctx)
    }
}

/// `wp_get_session_token()` — the token from the logged-in cookie ('' if none).
pub fn wp_get_session_token(ctx: &Ctx) -> String {
    wp_parse_auth_cookie(ctx, "", "logged_in")
        .map(|c| c.token)
        .filter(|t| t != "0")
        .unwrap_or_default()
}

/// `wp_get_all_sessions()` for the current user.
pub fn wp_get_all_sessions(ctx: &Ctx) -> RfResult<Vec<Value>> {
    SessionTokens::get_instance(ctx, ctx.current_user_id()).get_all(ctx)
}

/// `wp_destroy_current_session()`.
pub fn wp_destroy_current_session(ctx: &Ctx) -> RfResult<()> {
    let token = wp_get_session_token(ctx);
    if !token.is_empty() {
        SessionTokens::get_instance(ctx, ctx.current_user_id()).destroy(ctx, &token)?;
    }
    Ok(())
}

/// `wp_destroy_other_sessions()`.
pub fn wp_destroy_other_sessions(ctx: &Ctx) -> RfResult<()> {
    let token = wp_get_session_token(ctx);
    if !token.is_empty() {
        SessionTokens::get_instance(ctx, ctx.current_user_id()).destroy_others(ctx, &token)?;
    }
    Ok(())
}

/// `wp_destroy_all_sessions()`.
pub fn wp_destroy_all_sessions(ctx: &Ctx) -> RfResult<()> {
    SessionTokens::get_instance(ctx, ctx.current_user_id()).destroy_all(ctx)
}
