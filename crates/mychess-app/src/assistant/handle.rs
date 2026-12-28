//! The API key and the handle that keeps the HTTP client, the key cache and
//! the request in flight (spec M10-3, D4941, D4949).
//!
//! `Effect` is `Debug + Clone + PartialEq`, so the client cannot travel in
//! it. The handle is an `Arc` compared by pointer whose `Debug` shows nothing
//! secret. The client is built in `perform`, never in `update`, and reused
//! while the endpoint (key included) is the same. The request in flight runs
//! in its own task; Cancel aborts the task, which closes the connection.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use mychess_llm::{ApiKey, Client, ClientOptions, Endpoint};
use mychess_online::{FileStore, KeyringStore, Token, TokenStore};
use tokio::task::AbortHandle;

use super::error::AssistantError;
use super::prefs::AssistantPreset;
use crate::llm_tools::{EnginePool, Jobs, ResultSets};
use crate::online::TokenStorePref;

/// An API key typed by the user. `Debug` and `Display` hide the value and
/// the memory is wiped on drop; it is never written to the preferences.
#[derive(Clone, PartialEq, Eq)]
pub struct AssistantKey(ApiKey);

impl AssistantKey {
    /// Wraps the text the user typed or pasted.
    #[must_use]
    pub fn new(secret: impl Into<String>) -> AssistantKey {
        AssistantKey(ApiKey::new(secret))
    }

    /// Whether the text is empty or only blanks.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(super) fn expose(&self) -> &str {
        self.0.expose()
    }
}

impl fmt::Debug for AssistantKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AssistantKey(***)")
    }
}

impl fmt::Display for AssistantKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

/// Where the 0600 file of a key comes from.
enum FileSource {
    /// The data directory of the application (`assistant-<slot>-key`).
    DataDir,
    /// A fixed store (tests).
    Fixed(Arc<dyn TokenStore>),
    /// No file store.
    None,
}

/// The name of the key file of `slot`.
fn file_name(slot: &str) -> String {
    format!("assistant-{slot}-key")
}

struct Inner {
    keyring: Arc<dyn TokenStore>,
    file: FileSource,
    /// The keys read or saved so far, by slot; `None` is "known to be
    /// absent".
    keys: Mutex<HashMap<&'static str, Option<ApiKey>>>,
    client: Mutex<Option<(Endpoint, Client)>>,
    options: ClientOptions,
    /// The generation allowed to run (D4949).
    live: AtomicU64,
    /// The request in flight: its generation and the way to abort it.
    task: Mutex<Option<(u64, AbortHandle)>>,
    /// The engines of the engine tools (D5008); they end when the last clone
    /// of the handle is dropped.
    pool: EnginePool,
    /// The stored searches of the database tools (D4727). The context is
    /// built once per batch of tool calls, so the store lives here instead:
    /// a `result_id` has to survive until the next turn, which is how
    /// `db_results` and `within` are meant to be used.
    result_sets: ResultSets,
    /// The jobs of `game_review` (D4725), here for the same reason as
    /// `result_sets`: a `job_id` has to survive until the next turn.
    jobs: Jobs,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The shared state of the assistant that effects need. Cheap to clone and
/// compared by identity.
#[derive(Clone)]
pub struct AssistantHandle(Arc<Inner>);

impl fmt::Debug for AssistantHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Nothing about the keys or the client is printed.
        f.debug_struct("AssistantHandle").finish_non_exhaustive()
    }
}

impl PartialEq for AssistantHandle {
    fn eq(&self, other: &AssistantHandle) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Default for AssistantHandle {
    fn default() -> AssistantHandle {
        AssistantHandle::new()
    }
}

impl AssistantHandle {
    /// A handle that keeps keys in the system keychain (user
    /// `assistant:<slot>`) and, when the user consented, in the 0600 file
    /// `assistant-<slot>-key` of the data directory. Nothing is touched until
    /// a key operation runs.
    #[must_use]
    pub fn new() -> AssistantHandle {
        AssistantHandle::build(
            Arc::new(KeyringStore::for_secrets("assistant:")),
            FileSource::DataDir,
            ClientOptions::default(),
            EnginePool::new(),
        )
    }

    /// A handle with the given stores (tests use memory stores) and client
    /// options (tests shorten the waits).
    #[must_use]
    pub fn with_stores(
        keyring: Arc<dyn TokenStore>,
        file: Option<Arc<dyn TokenStore>>,
        options: ClientOptions,
    ) -> AssistantHandle {
        AssistantHandle::with_stores_and_pool(keyring, file, options, EnginePool::new())
    }

    /// Like [`AssistantHandle::with_stores`], with the pool of engines too
    /// (tests give it a scripted engine).
    #[must_use]
    pub fn with_stores_and_pool(
        keyring: Arc<dyn TokenStore>,
        file: Option<Arc<dyn TokenStore>>,
        options: ClientOptions,
        pool: EnginePool,
    ) -> AssistantHandle {
        let file = file.map_or(FileSource::None, FileSource::Fixed);
        AssistantHandle::build(keyring, file, options, pool)
    }

    /// The pool of the engine tools.
    #[must_use]
    pub fn engine_pool(&self) -> &EnginePool {
        &self.0.pool
    }

    /// The stored searches of the database tools, shared by every batch of
    /// tool calls of this handle.
    #[must_use]
    pub fn result_sets(&self) -> &ResultSets {
        &self.0.result_sets
    }

    /// The jobs of `game_review`, shared by every batch of tool calls of
    /// this handle.
    #[must_use]
    pub fn jobs(&self) -> &Jobs {
        &self.0.jobs
    }

    fn build(
        keyring: Arc<dyn TokenStore>,
        file: FileSource,
        options: ClientOptions,
        pool: EnginePool,
    ) -> AssistantHandle {
        AssistantHandle(Arc::new(Inner {
            keyring,
            file,
            keys: Mutex::new(HashMap::new()),
            client: Mutex::new(None),
            options,
            live: AtomicU64::new(0),
            task: Mutex::new(None),
            pool,
            result_sets: ResultSets::new(),
            jobs: Jobs::new(),
        }))
    }

    fn file_store(&self, slot: &str) -> Option<Arc<dyn TokenStore>> {
        match &self.0.file {
            FileSource::DataDir => FileStore::secret_in_data_dir(&file_name(slot))
                .map(|store| Arc::new(store) as Arc<dyn TokenStore>),
            FileSource::Fixed(store) => Some(Arc::clone(store)),
            FileSource::None => None,
        }
    }

    /// Declares which generation may run and aborts the request in flight
    /// when it is of another one. Called by `update` (no I/O: it only flips an
    /// atomic and aborts a task).
    pub(crate) fn set_live(&self, generation: u64) {
        self.0.live.store(generation, Ordering::SeqCst);
        let stale = {
            let mut slot = lock(&self.0.task);
            match slot.take() {
                Some((gen_of_task, abort)) if gen_of_task != generation => Some(abort),
                other => {
                    *slot = other;
                    None
                }
            }
        };
        if let Some(abort) = stale {
            abort.abort();
        }
    }

    pub(super) fn live(&self) -> u64 {
        self.0.live.load(Ordering::SeqCst)
    }

    /// Records the request of `generation` as the one in flight. Returns
    /// `false` (and aborts it) when the generation is no longer allowed.
    pub(super) fn track(&self, generation: u64, abort: &AbortHandle) -> bool {
        *lock(&self.0.task) = Some((generation, abort.clone()));
        if self.live() == generation {
            true
        } else {
            abort.abort();
            false
        }
    }

    pub(super) fn untrack(&self, generation: u64) {
        let mut slot = lock(&self.0.task);
        if slot.as_ref().is_some_and(|(g, _)| *g == generation) {
            *slot = None;
        }
    }

    /// Whether a request is in flight (tests).
    #[must_use]
    pub fn request_in_flight(&self) -> bool {
        lock(&self.0.task).is_some()
    }

    /// The key of `slot`: from the cache, else from the stores (keychain
    /// first, then the file).
    pub(super) async fn key(&self, slot: &'static str) -> Result<Option<ApiKey>, AssistantError> {
        if let Some(cached) = lock(&self.0.keys).get(slot) {
            return Ok(cached.clone());
        }
        let keyring = Arc::clone(&self.0.keyring);
        let file = self.file_store(slot);
        let found = tokio::task::spawn_blocking(move || load_key(&*keyring, file.as_deref(), slot))
            .await
            .map_err(|_| AssistantError::Internal)??;
        lock(&self.0.keys).insert(slot, found.clone());
        Ok(found)
    }

    /// Keeps `key` for `slot` in the chosen store.
    pub(super) async fn save_key(
        &self,
        slot: &'static str,
        key: AssistantKey,
        store: TokenStorePref,
    ) -> Result<(), AssistantError> {
        let secret = Token::new_secret(key.expose()).map_err(|_| AssistantError::InvalidKey)?;
        let (target, other) = match store {
            TokenStorePref::File => (
                self.file_store(slot).ok_or(AssistantError::KeyStore)?,
                Some(Arc::clone(&self.0.keyring)),
            ),
            _ => (Arc::clone(&self.0.keyring), self.file_store(slot)),
        };
        // The key is written to the chosen store; then the entry of the other
        // one is dropped, or `load_key` (keychain first) would bring an old
        // key back after a restart. A failure to drop it does not undo the
        // save: the new key is used in this session, but the error is
        // reported so the view tells the user a stale copy may remain.
        let (saved, cleaned) = tokio::task::spawn_blocking(move || {
            let saved = target.save(slot, &secret);
            let cleaned = if saved.is_ok() {
                other.map_or(Ok(()), |o| o.delete(slot))
            } else {
                Ok(())
            };
            (saved, cleaned)
        })
        .await
        .map_err(|_| AssistantError::Internal)?;
        if saved.is_err() {
            return Err(AssistantError::KeyStore);
        }
        lock(&self.0.keys).insert(slot, Some(ApiKey::new(key.expose())));
        if cleaned.is_err() {
            return Err(AssistantError::KeyStore);
        }
        Ok(())
    }

    /// Removes the key of `slot` from both stores.
    pub(super) async fn remove_key(&self, slot: &'static str) -> Result<(), AssistantError> {
        let keyring = Arc::clone(&self.0.keyring);
        let file = self.file_store(slot);
        let removed = tokio::task::spawn_blocking(move || {
            let first = keyring.delete(slot);
            let second = file.map_or(Ok(()), |f| f.delete(slot));
            first.is_ok() && second.is_ok()
        })
        .await
        .map_err(|_| AssistantError::Internal)?;
        // Whatever happened, do not keep using a key the user asked to drop.
        lock(&self.0.keys).insert(slot, None);
        if removed {
            Ok(())
        } else {
            Err(AssistantError::KeyStore)
        }
    }

    /// The client of the endpoint of `preset`, built on first use and kept
    /// while the endpoint (key included) is the same.
    pub(super) async fn client(
        &self,
        preset: AssistantPreset,
        base_url: &str,
        model: &str,
    ) -> Result<Client, AssistantError> {
        let key = match preset.key_slot() {
            Some(slot) => self.key(slot).await?,
            None => None,
        };
        let endpoint = Endpoint::new(preset.kind(), base_url, model, key);
        let mut cached = lock(&self.0.client);
        if let Some((known, client)) = cached.as_ref()
            && *known == endpoint
        {
            return Ok(client.clone());
        }
        let client = Client::new(endpoint.clone(), self.0.options.clone())
            .map_err(|e| AssistantError::from_llm(&e))?;
        *cached = Some((endpoint, client.clone()));
        Ok(client)
    }
}

/// Reads the key from the keychain and, failing that, from the file (the
/// order the Lichess token uses).
fn load_key(
    keyring: &dyn TokenStore,
    file: Option<&dyn TokenStore>,
    slot: &str,
) -> Result<Option<ApiKey>, AssistantError> {
    let from_keyring = keyring.load(slot);
    if let Ok(Some(token)) = &from_keyring {
        return Ok(Some(ApiKey::new(token.expose())));
    }
    if let Some(file) = file {
        match file.load(slot) {
            Ok(Some(token)) => return Ok(Some(ApiKey::new(token.expose()))),
            Ok(None) => {}
            Err(_) => return Err(AssistantError::KeyStore),
        }
    }
    match from_keyring {
        Ok(_) => Ok(None),
        Err(_) => Err(AssistantError::KeyStore),
    }
}

#[cfg(test)]
mod tests {
    use mychess_online::MemoryStore;

    use super::*;

    fn handle() -> AssistantHandle {
        AssistantHandle::with_stores(
            Arc::new(MemoryStore::new()),
            Some(Arc::new(MemoryStore::new())),
            ClientOptions::default(),
        )
    }

    #[test]
    fn key_and_handle_never_show_the_secret() {
        let key = AssistantKey::new("sk-ant-SECRETVALUE");
        assert_eq!(format!("{key:?}"), "AssistantKey(***)");
        assert_eq!(key.to_string(), "***");
        let handle = handle();
        assert!(!format!("{handle:?}").contains("SECRET"));
    }

    #[tokio::test]
    async fn a_saved_key_is_found_and_removed() {
        let handle = handle();
        assert_eq!(handle.key("anthropic").await, Ok(None));
        handle
            .save_key(
                "anthropic",
                AssistantKey::new("sk-ant-1"),
                TokenStorePref::Keyring,
            )
            .await
            .expect("saved");
        let found = handle.key("anthropic").await.expect("load").expect("some");
        assert_eq!(found.expose(), "sk-ant-1");
        handle.remove_key("anthropic").await.expect("removed");
        assert_eq!(handle.key("anthropic").await, Ok(None));
    }

    #[tokio::test]
    async fn the_stores_are_read_through_to_the_file() {
        let file = Arc::new(MemoryStore::new());
        file.save("openai", &Token::new_secret("sk-file").expect("secret"))
            .expect("save");
        let handle = AssistantHandle::with_stores(
            Arc::new(MemoryStore::new()),
            Some(file),
            ClientOptions::default(),
        );
        let key = handle.key("openai").await.expect("load").expect("found");
        assert_eq!(key.expose(), "sk-file");
    }

    #[tokio::test]
    async fn a_key_with_blanks_is_refused_without_echo() {
        let handle = handle();
        let result = handle
            .save_key(
                "custom",
                AssistantKey::new("has blank SECRETVALUE"),
                TokenStorePref::Keyring,
            )
            .await;
        assert_eq!(result, Err(AssistantError::InvalidKey));
    }

    #[tokio::test]
    async fn saving_to_one_store_drops_the_old_key_of_the_other() {
        let keyring = Arc::new(MemoryStore::new());
        let file = Arc::new(MemoryStore::new());
        let make = || {
            AssistantHandle::with_stores(
                Arc::clone(&keyring) as Arc<dyn TokenStore>,
                Some(Arc::clone(&file) as Arc<dyn TokenStore>),
                ClientOptions::default(),
            )
        };
        let first = make();
        first
            .save_key(
                "anthropic",
                AssistantKey::new("key-A"),
                TokenStorePref::Keyring,
            )
            .await
            .expect("saved A");
        first
            .save_key(
                "anthropic",
                AssistantKey::new("key-B"),
                TokenStorePref::File,
            )
            .await
            .expect("saved B");
        let reloaded = make().key("anthropic").await.expect("load").expect("some");
        assert_eq!(reloaded.expose(), "key-B");
        assert_eq!(keyring.load("anthropic").expect("load"), None);
    }

    #[test]
    fn identity_is_by_pointer() {
        let a = handle();
        assert_eq!(a, a.clone());
        assert_ne!(a, handle());
    }
}
