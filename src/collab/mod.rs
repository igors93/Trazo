//! Peer-to-peer / LAN real-time collaboration without a central cloud server
//! (`ROADMAP T-53`, Phase 6.4):
//! - Pure-Rust TCP JSON-lines transport (`Host` hub or `Client` peer on LAN)
//! - GUID-based element checkout / locking table
//! - Live collaborator presence cursors
//! - Monotonic operation log and deterministic lock-precedence conflict resolution.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::domain::{geometry::Point, model::Project};

mod merge;

/// Each peer takes new element ids from its own range of 2^40, so elements
/// made at the same time on two computers never share an id (review 5.1).
const ID_RANGE_BITS: u32 = 40;

/// Role of the local Trazo instance in a LAN collaboration session.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum CollabRole {
    #[default]
    Offline,
    Host {
        port: u16,
    },
    Client {
        addr: String,
    },
}

/// Live presence state of a connected collaborator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PeerInfo {
    pub id: String,
    pub name: String,
    pub color: [u8; 3],
    pub cursor: Option<Point>,
    pub selected_guid: Option<String>,
    pub last_seen_ms: u64,
}

/// Active checkout lock held on a single element GUID.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ElementLock {
    pub element_guid: String,
    pub owner_id: String,
    pub owner_name: String,
    pub owner_color: [u8; 3],
    pub acquired_ms: u64,
    pub world_pos: Option<Point>,
}

/// Kind of replicated collaboration operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollabOpKind {
    /// A peer introduces itself; to the host it carries the pairing code.
    Hello,
    /// The host admits a peer whose code matched (review 5.4).
    Welcome,
    /// The host refuses a peer: wrong code or a name already in use.
    Denied,
    CursorMove,
    /// A peer asks the host for an element (review 5.3).
    AcquireLock,
    /// The host gives an element to the peer named as author, to everyone.
    LockGranted,
    /// The host refuses an element to the peer that asked.
    LockDenied,
    /// The owner gives an element back; the host tells everyone.
    ReleaseLock,
    /// One edit, as element and field operations by GUID (review 5.1):
    /// from a client to the host, and from the host to everyone with the
    /// session revision it got.
    Delta,
    /// The whole project, from the host to a peer that joins or must
    /// catch up.
    Snapshot,
    /// A client asks the host for the whole project.
    ResyncRequest,
    ConflictNotice,
    Bye,
}

/// One replicated JSON-line operation exchanged between peers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CollabOp {
    pub seq: u64,
    pub author_id: String,
    pub author_name: String,
    pub author_color: [u8; 3],
    pub base_revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_guid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<Point>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot_json: Option<String>,
    /// The session's pairing code, in a peer's `Hello` to the host only;
    /// the host never passes it on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pairing_code: Option<String>,
    /// The session revision the host gave a `Delta` or `Snapshot`.
    #[serde(default)]
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delta: Option<merge::ProjectDelta>,
    /// The first id of the range the host gives a joining peer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_base: Option<u64>,
    pub kind: CollabOpKind,
}

/// What asking for an element's lock did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockAttempt {
    /// The lock is this peer's.
    Held,
    /// The host was asked; the lock is this peer's when it grants it.
    Requested,
}

/// Recorded conflict resolved deterministically by lock-owner precedence.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConflictRecord {
    pub at_ms: u64,
    pub element_guid: String,
    pub local_owner: String,
    pub remote_author: String,
    pub resolution: String,
}

/// High-level event surfaced to the UI thread when polling incoming peer messages.
#[derive(Clone, Debug)]
pub enum CollabEvent {
    PeerJoined(PeerInfo),
    PeerLeft {
        name: String,
    },
    CursorUpdated,
    LockChanged {
        element_guid: String,
        owner: Option<String>,
    },
    ProjectUpdated {
        author: String,
        summary: String,
        project: Box<Project>,
    },
    ConflictDetected(ConflictRecord),
    /// The session ended on this side: the host refused the code or the
    /// connection to it closed.
    Disconnected {
        reason: String,
    },
}

/// Active peer-to-peer / LAN collaboration session controller.
pub struct CollabSession {
    pub local_id: String,
    pub display_name: String,
    pub local_color: [u8; 3],
    pub role: CollabRole,
    pub revision: u64,
    pub next_seq: u64,
    pub peers: BTreeMap<String, PeerInfo>,
    pub locks: BTreeMap<String, ElementLock>,
    pub op_log: Vec<CollabOp>,
    pub conflicts: Vec<ConflictRecord>,
    pub host_port_input: String,
    pub join_addr_input: String,
    /// The pairing code typed to join a session.
    pub join_code_input: String,
    /// The code peers must give to join this host's session (review 5.4).
    pub pairing_code: Option<String>,
    pub status_note: String,
    /// The largest message a connection may send before it is closed.
    pub max_message_bytes: usize,
    incoming: Option<mpsc::Receiver<Incoming>>,
    /// The open connections, owned by the interface thread: sending only
    /// queues a line for a connection's own writer thread (review 5.6).
    links: Vec<Link>,
    /// On a client: the host admitted this peer.
    welcomed: bool,
    /// Locks asked of the host and not answered yet.
    pending_locks: std::collections::BTreeSet<String>,
    /// On a client: the first id of its range; on the host: the next range
    /// to give.
    id_base: Option<u64>,
    next_id_range: u64,
    /// On the host: for each element key and field path an edit touched,
    /// the revision and author of the last change (review 5.2).
    last_change: BTreeMap<String, (u64, String)>,
    running: Arc<AtomicBool>,
    last_cursor_sent: Option<Point>,
}

impl Default for CollabSession {
    fn default() -> Self {
        let now = now_ms();
        let id = format!("peer-{:x}", now & 0xFFFF_FFFF);
        let color = palette_color_for(&id);
        Self {
            local_id: id,
            display_name: "Arquiteto".to_owned(),
            local_color: color,
            role: CollabRole::Offline,
            revision: 0,
            next_seq: 1,
            peers: BTreeMap::new(),
            locks: BTreeMap::new(),
            op_log: Vec::new(),
            conflicts: Vec::new(),
            host_port_input: "7890".to_owned(),
            join_addr_input: "127.0.0.1:7890".to_owned(),
            join_code_input: String::new(),
            pairing_code: None,
            welcomed: false,
            pending_locks: std::collections::BTreeSet::new(),
            id_base: None,
            next_id_range: 1,
            last_change: BTreeMap::new(),
            status_note: "Desconectado (modo local).".to_owned(),
            max_message_bytes: MAX_MESSAGE_BYTES,
            incoming: None,
            links: Vec::new(),
            running: Arc::new(AtomicBool::new(false)),
            last_cursor_sent: None,
        }
    }
}

impl CollabSession {
    pub fn is_active(&self) -> bool {
        !matches!(self.role, CollabRole::Offline)
    }

    /// Start hosting a LAN collaboration session on `0.0.0.0:<port>` (pass `0`
    /// to let the OS choose an ephemeral port).
    pub fn start_host(&mut self, port: u16) -> Result<u16, String> {
        self.disconnect();
        let code = new_pairing_code()?;
        let listener = TcpListener::bind(("0.0.0.0", port))
            .map_err(|e| format!("Não foi possível abrir porta LAN {port}: {e}"))?;
        let bound_port = listener
            .local_addr()
            .map(|a| a.port())
            .map_err(|e| format!("Falha ao consultar porta local: {e}"))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("Falha ao configurar socket não-bloqueante: {e}"))?;

        let (tx, rx) = mpsc::sync_channel::<Incoming>(INCOMING_QUEUE);
        let running = Arc::new(AtomicBool::new(true));
        let max_message = self.max_message_bytes;

        let accept_running = Arc::clone(&running);
        thread::spawn(move || {
            // Link 0 is a client's link to its host; peers start at 1.
            let mut next_link = 1u64;
            while accept_running.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _addr)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_nodelay(true);
                        let id = next_link;
                        next_link += 1;
                        let Ok(link) = Link::open(id, &stream) else {
                            continue;
                        };
                        // The interface thread learns of the link before
                        // any of its messages: one channel keeps the order.
                        if tx.send(Incoming::Opened(link)).is_err() {
                            break;
                        }
                        spawn_reader_thread(
                            stream,
                            id,
                            tx.clone(),
                            Arc::clone(&accept_running),
                            max_message,
                        );
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(25));
                    }
                    Err(_) => {
                        thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        });

        self.role = CollabRole::Host { port: bound_port };
        self.incoming = Some(rx);
        self.running = running;
        self.status_note =
            format!("Hospedando sessão LAN na porta {bound_port} · código de pareamento {code}.");
        self.pairing_code = Some(code);
        Ok(bound_port)
    }

    /// Connect as a peer to an existing Trazo host at `host:port`, giving
    /// the pairing code the host shows.
    pub fn join_peer(&mut self, addr: &str, code: &str) -> Result<(), String> {
        self.disconnect();
        let code = normalize_code(code);
        if code.is_empty() {
            return Err("Informe o código de pareamento que o host mostra.".to_owned());
        }
        let trimmed = addr.trim();
        let stream = TcpStream::connect(trimmed)
            .map_err(|e| format!("Não foi possível conectar ao peer '{trimmed}': {e}"))?;
        let _ = stream.set_nodelay(true);
        let link = Link::open(0, &stream)?;

        let (tx, rx) = mpsc::sync_channel::<Incoming>(INCOMING_QUEUE);
        let running = Arc::new(AtomicBool::new(true));

        spawn_reader_thread(stream, 0, tx, Arc::clone(&running), self.max_message_bytes);

        self.role = CollabRole::Client {
            addr: trimmed.to_owned(),
        };
        self.incoming = Some(rx);
        self.links = vec![link];
        self.running = running;
        self.status_note = format!("Conectando a {trimmed}: aguardando o host aceitar o código.");

        let mut hello = self.make_op(CollabOpKind::Hello, None, None, "Peer conectado", None);
        hello.pairing_code = Some(code);
        self.broadcast_op(hello);
        Ok(())
    }

    /// Cleanly terminate the collaboration session and release all local locks.
    pub fn disconnect(&mut self) {
        if self.is_active() {
            let bye = self.make_op(CollabOpKind::Bye, None, None, "Desconectado", None);
            self.broadcast_op(bye);
        }
        self.running.store(false, Ordering::Relaxed);
        // Dropping a link's outbox lets its writer send what is queued
        // (the goodbye) and end.
        self.links.clear();
        self.incoming = None;
        self.role = CollabRole::Offline;
        self.pairing_code = None;
        self.welcomed = false;
        self.id_base = None;
        self.next_id_range = 1;
        self.last_change.clear();
        self.peers.clear();
        self.locks.clear();
        self.last_cursor_sent = None;
        self.status_note = "Desconectado (modo local).".to_owned();
    }

    /// Check whether an element GUID is currently checked out by another peer.
    pub fn is_locked_by_other(&self, element_guid: &str) -> Option<&ElementLock> {
        self.locks
            .get(element_guid)
            .filter(|lock| lock.owner_id != self.local_id)
    }

    /// Acquire a checkout lock on an element GUID before editing it. The
    /// host decides every lock (review 5.3): it takes a free one at once,
    /// while a client asks the host and holds the lock only once the host
    /// grants it, so two peers asking together never both own it.
    pub fn try_acquire_lock(
        &mut self,
        element_guid: &str,
        world_pos: Option<Point>,
    ) -> Result<LockAttempt, String> {
        if let Some(existing) = self.locks.get(element_guid) {
            if existing.owner_id == self.local_id {
                return Ok(LockAttempt::Held);
            }
            return Err(format!(
                "Elemento bloqueado por {} (checkout ativo).",
                existing.owner_name
            ));
        }
        if matches!(self.role, CollabRole::Client { .. }) {
            if self.pending_locks.insert(element_guid.to_owned()) {
                let request = self.make_op(
                    CollabOpKind::AcquireLock,
                    Some(element_guid.to_owned()),
                    world_pos,
                    format!("Checkout pedido em {element_guid}"),
                    None,
                );
                self.broadcast_op(request);
            }
            return Ok(LockAttempt::Requested);
        }
        let lock = ElementLock {
            element_guid: element_guid.to_owned(),
            owner_id: self.local_id.clone(),
            owner_name: self.display_name.clone(),
            owner_color: self.local_color,
            acquired_ms: now_ms(),
            world_pos,
        };
        self.locks.insert(element_guid.to_owned(), lock);
        if self.is_active() {
            let grant = self.make_op(
                CollabOpKind::LockGranted,
                Some(element_guid.to_owned()),
                world_pos,
                format!("Checkout em {element_guid}"),
                None,
            );
            self.broadcast_op(grant);
        }
        Ok(LockAttempt::Held)
    }

    /// Release a checkout lock held by the local peer.
    pub fn release_lock(&mut self, element_guid: &str) {
        let owned = self
            .locks
            .get(element_guid)
            .is_some_and(|l| l.owner_id == self.local_id);
        if !owned {
            return;
        }
        self.locks.remove(element_guid);
        if self.is_active() {
            let op = self.make_op(
                CollabOpKind::ReleaseLock,
                Some(element_guid.to_owned()),
                None,
                format!("Liberado {element_guid}"),
                None,
            );
            self.broadcast_op(op);
        }
    }

    /// On the host: a peer asks for an element. The first to ask gets it and
    /// everyone hears so; a later asker is refused, alone.
    fn host_lock_request(&mut self, link_id: u64, op: CollabOp) -> Option<CollabEvent> {
        let guid = op.element_guid.clone()?;
        if let Some(existing) = self.locks.get(&guid)
            && existing.owner_id != op.author_id
        {
            let resolution = format!("Checkout negado: {} já é de {}.", guid, existing.owner_name);
            let conflict = ConflictRecord {
                at_ms: now_ms(),
                element_guid: guid.clone(),
                local_owner: existing.owner_name.clone(),
                remote_author: op.author_name.clone(),
                resolution: resolution.clone(),
            };
            self.conflicts.push(conflict.clone());
            let denied = self.make_op(CollabOpKind::LockDenied, Some(guid), None, resolution, None);
            self.send_to(link_id, &denied);
            return Some(CollabEvent::ConflictDetected(conflict));
        }
        self.locks.insert(
            guid.clone(),
            ElementLock {
                element_guid: guid.clone(),
                owner_id: op.author_id.clone(),
                owner_name: op.author_name.clone(),
                owner_color: op.author_color,
                acquired_ms: now_ms(),
                world_pos: op.cursor,
            },
        );
        let mut grant = self.make_op(
            CollabOpKind::LockGranted,
            Some(guid.clone()),
            op.cursor,
            "",
            None,
        );
        grant.author_id = op.author_id;
        grant.author_name = op.author_name.clone();
        grant.author_color = op.author_color;
        self.broadcast_op(grant);
        Some(CollabEvent::LockChanged {
            element_guid: guid,
            owner: Some(op.author_name),
        })
    }

    /// On the host: an owner gives an element back, and everyone hears so.
    fn host_lock_release(&mut self, op: CollabOp) -> Option<CollabEvent> {
        let guid = op.element_guid.clone()?;
        if !self
            .locks
            .get(&guid)
            .is_some_and(|l| l.owner_id == op.author_id)
        {
            return None;
        }
        self.locks.remove(&guid);
        self.broadcast_op(op);
        Some(CollabEvent::LockChanged {
            element_guid: guid,
            owner: None,
        })
    }

    /// Release every lock currently owned by the local peer (e.g. when clearing selection).
    pub fn release_all_local_locks(&mut self) {
        let mine: Vec<String> = self
            .locks
            .iter()
            .filter(|(_, l)| l.owner_id == self.local_id)
            .map(|(k, _)| k.clone())
            .collect();
        for guid in mine {
            self.release_lock(&guid);
        }
    }

    /// Broadcast live cursor presence when the pointer moves significantly (> 2 cm).
    pub fn broadcast_cursor(&mut self, cursor: Point, selected_guid: Option<String>) {
        if !self.is_active() {
            return;
        }
        if let Some(prev) = self.last_cursor_sent
            && prev.distance(cursor) < 0.02
        {
            return;
        }
        self.last_cursor_sent = Some(cursor);
        let op = self.make_op(
            CollabOpKind::CursorMove,
            selected_guid,
            Some(cursor),
            String::new(),
            None,
        );
        self.broadcast_op(op);
    }

    /// Sends one local edit, from `before` to `after`, as the operations
    /// on the elements and fields it changed (review 5.1): the host gives
    /// it the next revision and tells everyone; a client sends it to the
    /// host, which checks it, applies it and passes it on.
    pub fn broadcast_edit(
        &mut self,
        before: &Project,
        after: &Project,
        summary: impl Into<String>,
    ) {
        if !self.is_active() || (!self.is_host() && !self.welcomed) {
            return;
        }
        let Ok(delta) = merge::delta_between(before, after) else {
            return;
        };
        if delta.is_empty() {
            return;
        }
        if self.is_host() {
            self.revision = self.revision.saturating_add(1);
            let (revision, author) = (self.revision, self.local_id.clone());
            self.note_changes(&delta, revision, &author);
        }
        let mut op = self.make_op(CollabOpKind::Delta, None, None, summary, None);
        op.delta = Some(delta);
        self.push_log(op.clone());
        self.broadcast_op(op);
    }

    /// Brings everyone to the same project: the host sends its whole
    /// project to every peer; a client asks the host for it.
    pub fn request_resync(&mut self, project: &Project) {
        if self.is_host() {
            if let Some(snapshot) = self.snapshot_op(project, None) {
                self.broadcast_op(snapshot);
            }
        } else if self.welcomed {
            let ask = self.make_op(CollabOpKind::ResyncRequest, None, None, "", None);
            self.broadcast_op(ask);
        }
    }

    /// The host's whole project as a `Snapshot`, or as the `Welcome` of a
    /// peer joining with the id range `id_base`.
    fn snapshot_op(&mut self, project: &Project, id_base: Option<u64>) -> Option<CollabOp> {
        let text = merge::snapshot_text(project).ok()?;
        let (kind, summary) = if id_base.is_some() {
            (
                CollabOpKind::Welcome,
                format!("Bem-vindo à sessão de {}.", self.display_name),
            )
        } else {
            (CollabOpKind::Snapshot, "Projeto da sessão".to_owned())
        };
        let mut op = self.make_op(kind, None, None, summary, Some(text));
        op.id_base = id_base;
        Some(op)
    }

    /// On the host: a client's edit. It is refused when it touches an
    /// element someone else has checked out or does not apply; otherwise the
    /// host applies it, gives it the next revision and tells everyone, the
    /// sender included, which takes that as the acknowledgement.
    fn host_delta(&mut self, mut op: CollabOp, current: &Project) -> Result<Project, String> {
        let delta = op.delta.take().ok_or("Alteração vazia.")?;
        // An edit made on an older revision must not undo what someone else
        // changed since (review 5.2); the same peer's own later edits may.
        if op.base_revision > self.revision {
            return Err("Alteração recusada: revisão desconhecida pelo host.".to_owned());
        }
        if let Some((touched, (revision, _))) = changed_keys(&delta).into_iter().find_map(|key| {
            let last = self.last_change.get(&key)?;
            (last.0 > op.base_revision && last.1 != op.author_id).then(|| (key, last.clone()))
        }) {
            return Err(format!(
                "Alteração recusada: feita sobre a revisão {}, mas {touched} mudou depois (revisão {revision}).",
                op.base_revision
            ));
        }
        if let Some(lock) = delta.element_keys().find_map(|key| {
            let guid = merge::key_guid(key)?;
            self.locks
                .get(guid)
                .filter(|lock| lock.owner_id != op.author_id)
        }) {
            return Err(format!(
                "Alteração recusada: o elemento está com {} (checkout ativo).",
                lock.owner_name
            ));
        }
        let merged = merge::apply(current, &delta)?;
        self.revision = self.revision.saturating_add(1);
        let revision = self.revision;
        self.note_changes(&delta, revision, &op.author_id);
        op.revision = revision;
        op.delta = Some(delta);
        self.push_log(op.clone());
        self.broadcast_op(op);
        Ok(merged)
    }

    /// On the host: records who changed each element and field of `delta`,
    /// at `revision`.
    fn note_changes(&mut self, delta: &merge::ProjectDelta, revision: u64, author: &str) {
        for key in changed_keys(delta) {
            self.last_change.insert(key, (revision, author.to_owned()));
        }
    }

    /// On the host: tells link `link_id` its edit was refused and sends it
    /// the whole project, so it drops the edit and catches up.
    fn refuse_delta(&mut self, link_id: u64, reason: &str, current: &Project) {
        let notice = self.make_op(CollabOpKind::ConflictNotice, None, None, reason, None);
        self.send_to(link_id, &notice);
        if let Some(snapshot) = self.snapshot_op(current, None) {
            self.send_to(link_id, &snapshot);
        }
    }

    /// Drain all queued incoming peer operations without blocking the UI
    /// thread. Edits from others are applied to `project` element by element;
    /// a `ProjectUpdated` event carries the result.
    pub fn poll_incoming(&mut self, project: &Project) -> Vec<CollabEvent> {
        let mut working: Option<Project> = None;
        let mut changed_by: Vec<(String, String)> = Vec::new();
        let mut received = Vec::new();
        if let Some(rx) = &self.incoming {
            while let Ok(item) = rx.try_recv() {
                received.push(item);
            }
        }
        let mut events = Vec::new();
        for item in received {
            match item {
                // A new connection says nothing until its Hello carries the
                // pairing code.
                Incoming::Opened(link) => self.links.push(link),
                Incoming::Message { link, op } => {
                    // The project as the edits received so far left it,
                    // borrowed: most messages (cursors) do not touch it.
                    let current: &Project = working.as_ref().unwrap_or(project);
                    let op = if self.is_host() {
                        // Checked and bound to its connection's identity,
                        // then passed on to the other peers; lock requests
                        // and releases are the host's to decide and announce.
                        let Some(op) = self.admit(link, op, current) else {
                            continue;
                        };
                        match op.kind {
                            CollabOpKind::Delta => {
                                let author = op.author_name.clone();
                                let summary = op.summary.clone();
                                match self.host_delta(op, current) {
                                    Ok(merged) => {
                                        working = Some(merged);
                                        changed_by.push((author, summary));
                                    }
                                    Err(reason) => self.refuse_delta(link, &reason, current),
                                }
                                continue;
                            }
                            CollabOpKind::ResyncRequest => {
                                if let Some(snapshot) = self.snapshot_op(current, None) {
                                    self.send_to(link, &snapshot);
                                }
                                continue;
                            }
                            CollabOpKind::Snapshot => continue,
                            CollabOpKind::AcquireLock => {
                                events.extend(self.host_lock_request(link, op));
                                continue;
                            }
                            CollabOpKind::ReleaseLock => {
                                events.extend(self.host_lock_release(op));
                                continue;
                            }
                            CollabOpKind::LockGranted | CollabOpKind::LockDenied => continue,
                            _ => {}
                        }
                        self.send_except(link, &op);
                        op
                    } else if self.welcomed
                        || matches!(op.kind, CollabOpKind::Welcome | CollabOpKind::Denied)
                    {
                        // From the host: its project when joining or catching
                        // up, and every accepted edit in revision order.
                        match self.client_receive(&op, current) {
                            Ok(Some(updated)) => {
                                working = Some(updated);
                                changed_by.push((op.author_name.clone(), op.summary.clone()));
                            }
                            Ok(None) => {}
                            Err(reason) => {
                                // An edit that does not apply here: start
                                // again from the host's project.
                                self.status_note = reason;
                                self.request_resync(current);
                            }
                        }
                        op
                    } else {
                        continue;
                    };
                    if let Some(ev) = self.apply_incoming_op(op) {
                        events.push(ev);
                    }
                }
                Incoming::Closed { link } => {
                    if let Some(ev) = self.link_closed(link) {
                        events.push(ev);
                    }
                }
            }
        }
        if let Some(updated) = working {
            let author = changed_by
                .iter()
                .map(|(author, _)| author.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let summary = changed_by
                .iter()
                .map(|(_, summary)| summary.as_str())
                .filter(|summary| !summary.is_empty())
                .collect::<Vec<_>>()
                .join("; ");
            events.push(CollabEvent::ProjectUpdated {
                author,
                summary: if summary.is_empty() {
                    "Sincronização recebida".to_owned()
                } else {
                    summary
                },
                project: Box::new(updated),
            });
        }
        // A connection that has not given the code in time is closed.
        if self.is_host() {
            let now = now_ms();
            self.links.retain(|link| {
                link.identity.is_some()
                    || now.saturating_sub(link.opened_ms) < AUTH_TIMEOUT_MS
                    || link.close()
            });
        }
        events
    }

    fn is_host(&self) -> bool {
        matches!(self.role, CollabRole::Host { .. })
    }

    /// On a client: what a message from the host does to the project. The
    /// host's project arrives whole when joining or catching up (taking new
    /// ids from this peer's range); an edit by someone else is applied
    /// element by element; this peer's own edit coming back only advances
    /// the revision.
    fn client_receive(
        &mut self,
        op: &CollabOp,
        current: &Project,
    ) -> Result<Option<Project>, String> {
        match op.kind {
            CollabOpKind::Welcome | CollabOpKind::Snapshot => {
                if op.kind == CollabOpKind::Welcome {
                    self.id_base = op.id_base;
                }
                let Some(text) = op.snapshot_json.as_deref() else {
                    return Ok(None);
                };
                let adopted = merge::adopt(text, current.floors.active_floor_id, self.id_base)?;
                self.revision = op.revision;
                Ok(Some(adopted))
            }
            CollabOpKind::Delta => {
                if op.author_id == self.local_id {
                    self.revision = self.revision.max(op.revision);
                    return Ok(None);
                }
                // An edit the host numbered no later than what this peer
                // already has is old news (review 5.2).
                if op.revision <= self.revision {
                    return Ok(None);
                }
                let Some(delta) = &op.delta else {
                    return Ok(None);
                };
                let merged = merge::apply(current, delta)?;
                self.revision = op.revision;
                Ok(Some(merged))
            }
            _ => Ok(None),
        }
    }

    /// On the host: what link `link_id` sent, if it may be taken in. Before
    /// the link has given the pairing code only its Hello counts, and a
    /// wrong code closes it; afterwards every message carries the link's
    /// own identity, whatever author it claims (review 5.4).
    fn admit(&mut self, link_id: u64, mut op: CollabOp, project: &Project) -> Option<CollabOp> {
        let code = self.pairing_code.clone()?;
        let index = self.links.iter().position(|l| l.id == link_id)?;
        if let Some(identity) = self.links.get(index).and_then(|l| l.identity.clone()) {
            if matches!(
                op.kind,
                CollabOpKind::Hello | CollabOpKind::Welcome | CollabOpKind::Denied
            ) {
                return None;
            }
            op.author_id = identity.id;
            op.author_name = identity.name;
            op.author_color = identity.color;
            op.pairing_code = None;
            return Some(op);
        }
        if op.kind != CollabOpKind::Hello {
            return None;
        }
        let offered = normalize_code(&op.pairing_code.take().unwrap_or_default());
        let taken = op.author_id == self.local_id
            || self
                .links
                .iter()
                .any(|l| l.identity.as_ref().is_some_and(|i| i.id == op.author_id));
        if !same_code(&offered, &normalize_code(&code)) || taken {
            let reason = if taken {
                "Já há alguém com esse identificador na sessão."
            } else {
                "Código de pareamento incorreto."
            };
            let denied = self.make_op(CollabOpKind::Denied, None, None, reason, None);
            self.send_to(link_id, &denied);
            // Reading stops at once; the writer still sends the refusal.
            if let Some(link) = self.links.iter().find(|l| l.id == link_id) {
                let _ = link.stream.shutdown(Shutdown::Read);
            }
            self.links.retain(|l| l.id != link_id);
            return None;
        }
        if let Some(link) = self.links.get_mut(index) {
            link.identity = Some(PeerIdentity {
                id: op.author_id.clone(),
                name: op.author_name.clone(),
                color: op.author_color,
            });
        }
        // The newcomer gets the host's project and an id range of its own.
        let id_base = self.next_id_range << ID_RANGE_BITS;
        self.next_id_range += 1;
        let welcome = self.snapshot_op(project, Some(id_base))?;
        self.send_to(link_id, &welcome);
        // The newcomer meets the peers already here.
        let present: Vec<PeerInfo> = self.peers.values().cloned().collect();
        for peer in present {
            let mut hello = self.make_op(CollabOpKind::Hello, None, peer.cursor, "", None);
            hello.author_id = peer.id;
            hello.author_name = peer.name;
            hello.author_color = peer.color;
            self.send_to(link_id, &hello);
        }
        Some(op)
    }

    /// A link ended: on the host its peer leaves and the others are told;
    /// on a client the session is over.
    fn link_closed(&mut self, link_id: u64) -> Option<CollabEvent> {
        let identity = self
            .links
            .iter()
            .find(|l| l.id == link_id)
            .and_then(|l| l.identity.clone());
        self.links.retain(|l| l.id != link_id);
        if self.is_host() {
            let identity = identity?;
            // Already gone if it said goodbye before closing.
            self.peers.remove(&identity.id)?;
            self.locks.retain(|_, l| l.owner_id != identity.id);
            let mut bye = self.make_op(CollabOpKind::Bye, None, None, "Conexão encerrada", None);
            bye.author_id = identity.id;
            bye.author_name = identity.name.clone();
            bye.author_color = identity.color;
            self.broadcast_op(bye);
            return Some(CollabEvent::PeerLeft {
                name: identity.name,
            });
        }
        if !self.is_active() {
            return None;
        }
        let reason = "A conexão com o host foi encerrada.".to_owned();
        self.reset_offline(&reason);
        Some(CollabEvent::Disconnected { reason })
    }

    /// Back to working alone, without telling anyone.
    fn reset_offline(&mut self, note: &str) {
        self.running.store(false, Ordering::Relaxed);
        self.links.clear();
        self.incoming = None;
        self.role = CollabRole::Offline;
        self.pairing_code = None;
        self.welcomed = false;
        self.id_base = None;
        self.next_id_range = 1;
        self.last_change.clear();
        self.peers.clear();
        self.locks.clear();
        self.last_cursor_sent = None;
        self.status_note = note.to_owned();
    }

    /// Apply one received operation with deterministic lock-owner conflict resolution.
    pub fn apply_incoming_op(&mut self, op: CollabOp) -> Option<CollabEvent> {
        // An echo of this peer's own message is ignored, except the host's
        // grant of a lock it asked for, which names it as author.
        if op.author_id == self.local_id && op.kind != CollabOpKind::LockGranted {
            return None;
        }
        let now = now_ms();
        match op.kind {
            CollabOpKind::Hello => {
                let info = PeerInfo {
                    id: op.author_id.clone(),
                    name: op.author_name.clone(),
                    color: op.author_color,
                    cursor: op.cursor,
                    selected_guid: op.element_guid.clone(),
                    last_seen_ms: now,
                };
                self.peers.insert(op.author_id.clone(), info.clone());
                Some(CollabEvent::PeerJoined(info))
            }
            CollabOpKind::Welcome => {
                self.welcomed = true;
                self.status_note = format!("Conectado à sessão de {}.", op.author_name);
                let info = PeerInfo {
                    id: op.author_id.clone(),
                    name: op.author_name.clone(),
                    color: op.author_color,
                    cursor: op.cursor,
                    selected_guid: None,
                    last_seen_ms: now,
                };
                self.peers.insert(op.author_id.clone(), info.clone());
                Some(CollabEvent::PeerJoined(info))
            }
            CollabOpKind::Denied => {
                let reason = format!("O host recusou a entrada: {}", op.summary);
                self.reset_offline(&reason);
                Some(CollabEvent::Disconnected { reason })
            }
            CollabOpKind::Bye => {
                self.peers.remove(&op.author_id);
                self.locks.retain(|_, l| l.owner_id != op.author_id);
                Some(CollabEvent::PeerLeft {
                    name: op.author_name,
                })
            }
            CollabOpKind::CursorMove => {
                let entry = self
                    .peers
                    .entry(op.author_id.clone())
                    .or_insert_with(|| PeerInfo {
                        id: op.author_id.clone(),
                        name: op.author_name.clone(),
                        color: op.author_color,
                        cursor: None,
                        selected_guid: None,
                        last_seen_ms: now,
                    });
                entry.name = op.author_name;
                entry.color = op.author_color;
                entry.cursor = op.cursor;
                entry.selected_guid = op.element_guid;
                entry.last_seen_ms = now;
                Some(CollabEvent::CursorUpdated)
            }
            // Only the host grants; a client never takes a lock from a
            // request.
            CollabOpKind::AcquireLock => None,
            CollabOpKind::LockGranted => {
                let guid = op.element_guid.clone()?;
                self.pending_locks.remove(&guid);
                self.locks.insert(
                    guid.clone(),
                    ElementLock {
                        element_guid: guid.clone(),
                        owner_id: op.author_id,
                        owner_name: op.author_name.clone(),
                        owner_color: op.author_color,
                        acquired_ms: now,
                        world_pos: op.cursor,
                    },
                );
                Some(CollabEvent::LockChanged {
                    element_guid: guid,
                    owner: Some(op.author_name),
                })
            }
            CollabOpKind::LockDenied => {
                let guid = op.element_guid.clone()?;
                self.pending_locks.remove(&guid);
                let conflict = ConflictRecord {
                    at_ms: now,
                    element_guid: guid,
                    local_owner: self.display_name.clone(),
                    remote_author: op.author_name,
                    resolution: op.summary,
                };
                self.conflicts.push(conflict.clone());
                Some(CollabEvent::ConflictDetected(conflict))
            }
            CollabOpKind::ReleaseLock => {
                let guid = op.element_guid?;
                if self
                    .locks
                    .get(&guid)
                    .is_some_and(|l| l.owner_id == op.author_id)
                {
                    self.locks.remove(&guid);
                    return Some(CollabEvent::LockChanged {
                        element_guid: guid,
                        owner: None,
                    });
                }
                None
            }
            // Edits and whole projects are applied while polling, where the
            // project is at hand.
            CollabOpKind::Delta | CollabOpKind::Snapshot | CollabOpKind::ResyncRequest => None,
            CollabOpKind::ConflictNotice => {
                let conflict = ConflictRecord {
                    at_ms: now,
                    element_guid: op.element_guid.unwrap_or_else(|| "projeto".to_owned()),
                    local_owner: op.author_name,
                    remote_author: self.display_name.clone(),
                    resolution: op.summary,
                };
                self.conflicts.push(conflict.clone());
                Some(CollabEvent::ConflictDetected(conflict))
            }
        }
    }

    fn make_op(
        &mut self,
        kind: CollabOpKind,
        element_guid: Option<String>,
        cursor: Option<Point>,
        summary: impl Into<String>,
        snapshot_json: Option<String>,
    ) -> CollabOp {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        CollabOp {
            seq,
            author_id: self.local_id.clone(),
            author_name: self.display_name.clone(),
            author_color: self.local_color,
            base_revision: self.revision,
            element_guid,
            cursor,
            summary: summary.into(),
            snapshot_json,
            pairing_code: None,
            revision: self.revision,
            delta: None,
            id_base: None,
            kind,
        }
    }

    fn push_log(&mut self, op: CollabOp) {
        self.op_log.push(op);
        if self.op_log.len() > 100 {
            let excess = self.op_log.len() - 100;
            self.op_log.drain(0..excess);
        }
    }

    fn broadcast_op(&mut self, op: CollabOp) {
        self.send_except(u64::MAX, &op);
    }

    /// Queues `op` on every link but `skip`. A link that is gone or too far
    /// behind is dropped here, never waited for.
    fn send_except(&mut self, skip: u64, op: &CollabOp) {
        let Some(line) = encode(op) else {
            return;
        };
        // The host speaks only to peers that gave the code.
        let host = self.is_host();
        self.links.retain(|link| {
            link.id == skip || (host && link.identity.is_none()) || link.send(&line) || link.close()
        });
    }

    /// Queues `op` on link `id` alone.
    fn send_to(&mut self, id: u64, op: &CollabOp) {
        let Some(line) = encode(op) else {
            return;
        };
        self.links
            .retain(|link| link.id != id || link.send(&line) || link.close());
    }
}

impl Drop for CollabSession {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
    }
}

/// How long a read waits before the reader looks at `running` again.
const READ_POLL: Duration = Duration::from_millis(120);
/// The largest message a peer may send: a whole-project snapshot fits well
/// below it (review 5.5).
const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
/// Operations waiting for the interface thread; past it a reader waits,
/// and TCP holds the sender back.
const INCOMING_QUEUE: usize = 1024;

/// The bytes received on one connection, cut into newline-ended messages.
/// What arrived of an unfinished message stays here across read timeouts,
/// however long the sender pauses (review 5.7); only the bytes received
/// since the last look are searched for the newline.
#[derive(Default)]
struct LineBuffer {
    bytes: Vec<u8>,
    scanned: usize,
}

impl LineBuffer {
    fn push(&mut self, chunk: &[u8]) {
        self.bytes.extend_from_slice(chunk);
    }

    /// Bytes of a message still waiting for its newline.
    fn pending(&self) -> usize {
        self.bytes.len()
    }

    /// The next whole message, without its newline.
    fn next_line(&mut self) -> Option<Vec<u8>> {
        let found = self
            .bytes
            .get(self.scanned..)?
            .iter()
            .position(|b| *b == b'\n');
        let Some(offset) = found else {
            self.scanned = self.bytes.len();
            return None;
        };
        let end = self.scanned + offset;
        let mut line: Vec<u8> = self.bytes.drain(..=end).collect();
        line.pop();
        self.scanned = 0;
        Some(line)
    }
}

/// Lines waiting to be written to one connection: a connection that falls
/// this far behind is dropped instead of slowing everyone (review 5.6).
const OUTGOING_QUEUE: usize = 256;
/// How long one write may block before its connection is dropped.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);

/// What the network threads hand the interface thread, in order.
enum Incoming {
    /// A connection the host accepted.
    Opened(Link),
    /// A message received on link `link`.
    Message { link: u64, op: CollabOp },
    /// Link `link` ended.
    Closed { link: u64 },
}

/// One connection: a joined peer on the host, the host on a client. What
/// is sent goes into `outbox` and out through the link's own writer thread.
struct Link {
    id: u64,
    outbox: mpsc::SyncSender<Arc<str>>,
    stream: TcpStream,
    /// On the host: who this link is, once it gave the pairing code.
    identity: Option<PeerIdentity>,
    opened_ms: u64,
}

/// The identity a peer gave with the right code; the host stamps it on
/// everything that link sends.
#[derive(Clone, Debug)]
struct PeerIdentity {
    id: String,
    name: String,
    color: [u8; 3],
}

/// How long a new connection may take to give the pairing code.
const AUTH_TIMEOUT_MS: u64 = 15_000;

/// A pairing code: 8 characters from an alphabet without look-alikes
/// (`0/O`, `1/I/L`), shown as `ABCD-EFGH`.
fn new_pairing_code() -> Result<String, String> {
    const ALPHABET: &[u8; 31] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
    let mut chars = String::with_capacity(8);
    while chars.len() < 8 {
        let mut bytes = [0u8; 16];
        getrandom::fill(&mut bytes)
            .map_err(|e| format!("Sem fonte aleatória para o código de pareamento: {e}"))?;
        // Bytes past the last whole multiple of 31 are skipped, so every
        // character is equally likely.
        for byte in bytes {
            let value = usize::from(byte);
            if chars.len() < 8 && value < 31 * 8 {
                chars.push(char::from(ALPHABET[value % 31]));
            }
        }
    }
    Ok(format!("{}-{}", &chars[..4], &chars[4..]))
}

/// A code as typed: letters upper-cased, separators and spaces dropped.
fn normalize_code(code: &str) -> String {
    code.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

/// Compares two codes in time that does not depend on where they differ.
fn same_code(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && !a.is_empty()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

impl Link {
    /// Opens the writer thread of `stream`, which drops the connection when
    /// a write fails or blocks past [`WRITE_TIMEOUT`].
    fn open(id: u64, stream: &TcpStream) -> Result<Self, String> {
        let duplicate = || {
            stream
                .try_clone()
                .map_err(|e| format!("Falha ao duplicar conexão TCP: {e}"))
        };
        let mut writer = duplicate()?;
        let _ = writer.set_write_timeout(Some(WRITE_TIMEOUT));
        let (outbox, queue) = mpsc::sync_channel::<Arc<str>>(OUTGOING_QUEUE);
        thread::spawn(move || {
            for line in queue {
                let sent = writer
                    .write_all(line.as_bytes())
                    .and_then(|()| writer.write_all(b"\n"))
                    .and_then(|()| writer.flush());
                if sent.is_err() {
                    let _ = writer.shutdown(Shutdown::Both);
                    break;
                }
            }
        });
        Ok(Self {
            id,
            outbox,
            stream: duplicate()?,
            identity: None,
            opened_ms: now_ms(),
        })
    }

    /// Queues `line` without waiting; false when the link is gone or its
    /// queue is full.
    fn send(&self, line: &Arc<str>) -> bool {
        self.outbox.try_send(Arc::clone(line)).is_ok()
    }

    /// Ends the connection; false, so `retain` drops the link.
    fn close(&self) -> bool {
        let _ = self.stream.shutdown(Shutdown::Both);
        false
    }
}

/// The element keys and field paths an edit touches, as the host tracks
/// them.
fn changed_keys(delta: &merge::ProjectDelta) -> Vec<String> {
    delta
        .element_keys()
        .map(str::to_owned)
        .chain(
            delta
                .fields
                .iter()
                .map(|field| format!("field:{}", field.path.join("."))),
        )
        .collect()
}

fn encode(op: &CollabOp) -> Option<Arc<str>> {
    serde_json::to_string(op).ok().map(Arc::from)
}

fn spawn_reader_thread(
    stream: TcpStream,
    link: u64,
    tx: mpsc::SyncSender<Incoming>,
    running: Arc<AtomicBool>,
    max_message: usize,
) {
    let _ = stream.set_read_timeout(Some(READ_POLL));
    thread::spawn(move || {
        let mut stream = stream;
        let mut received = LineBuffer::default();
        let mut chunk = vec![0u8; 64 * 1024];
        while running.load(Ordering::Relaxed) {
            match stream.read(&mut chunk) {
                Ok(0) => break, // EOF
                Ok(n) => {
                    received.push(chunk.get(..n).unwrap_or_default());
                    while let Some(line) = received.next_line() {
                        let Ok(text) = std::str::from_utf8(&line) else {
                            continue;
                        };
                        let trimmed = text.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if let Ok(op) = serde_json::from_str::<CollabOp>(trimmed)
                            && tx.send(Incoming::Message { link, op }).is_err()
                        {
                            return;
                        }
                    }
                    // A message longer than any Trazo sends: the peer is
                    // misbehaving, and the connection closes.
                    if received.pending() > max_message {
                        let _ = stream.shutdown(Shutdown::Both);
                        break;
                    }
                }
                Err(ref e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                            | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => break,
            }
        }
        let _ = tx.send(Incoming::Closed { link });
    });
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn palette_color_for(id: &str) -> [u8; 3] {
    const PALETTE: [[u8; 3]; 6] = [
        [37, 99, 235],  // blue
        [16, 163, 127], // emerald
        [217, 119, 6],  // amber
        [147, 51, 234], // purple
        [225, 29, 72],  // rose
        [8, 145, 178],  // cyan
    ];
    let hash = id.bytes().fold(0usize, |acc, b| {
        acc.wrapping_mul(31).wrapping_add(b as usize)
    });
    PALETTE[hash % PALETTE.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether `pred` comes true within 15 s: generous, since the whole
    /// suite runs at once, and only spent in full by a test that fails.
    fn wait_until<F: FnMut() -> bool>(mut pred: F) -> bool {
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        loop {
            if pred() {
                return true;
            }
            if std::time::Instant::now() >= deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn a_message_split_by_a_long_pause_arrives_whole() {
        let mut buffer = LineBuffer::default();
        buffer.push(b"{\"a\":");
        assert_eq!(buffer.next_line(), None);
        buffer.push(b"1}\n{\"b\"");
        assert_eq!(buffer.next_line().as_deref(), Some(&b"{\"a\":1}"[..]));
        assert_eq!(buffer.next_line(), None);
        buffer.push(b":2}\n");
        assert_eq!(buffer.next_line().as_deref(), Some(&b"{\"b\":2}"[..]));

        // Over a real socket: the first part of a message, a pause well
        // past the read timeout, then the rest. The reader used to drop the
        // first part and lose the message.
        let mut host = CollabSession::default();
        let port = host.start_host(0).expect("host must bind ephemeral port");
        let mut raw = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let mut hello = CollabSession::default();
        hello.local_id = "peer-slow".to_owned();
        let mut op = hello.make_op(CollabOpKind::Hello, None, None, "Peer lento", None);
        op.pairing_code = host.pairing_code.clone();
        let line = serde_json::to_string(&op).expect("json");
        let (first, rest) = line.split_at(line.len() / 2);
        raw.write_all(first.as_bytes()).expect("first part");
        raw.flush().expect("flush");
        thread::sleep(READ_POLL * 4);
        raw.write_all(rest.as_bytes()).expect("rest");
        raw.write_all(b"\n").expect("newline");
        assert!(wait_until(|| {
            host.poll_incoming(&Project::default());
            host.peers.contains_key("peer-slow")
        }));
        host.disconnect();
    }

    #[test]
    fn a_message_past_the_size_limit_closes_its_connection() {
        let mut host = CollabSession::default();
        host.max_message_bytes = 1024;
        let port = host.start_host(0).expect("host must bind ephemeral port");
        let mut raw = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        raw.set_read_timeout(Some(Duration::from_secs(5)))
            .expect("timeout");
        // 4 KiB with no newline: more than the host keeps for one message.
        raw.write_all(&[b'x'; 4096]).expect("send");
        raw.flush().expect("flush");
        // The host closes the connection instead of growing its buffer:
        // the read ends (end of stream or reset) well before its timeout.
        let mut rest = Vec::new();
        let result = raw.read_to_end(&mut rest);
        let closed = match &result {
            Ok(_) => true,
            Err(e) => !matches!(
                e.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ),
        };
        assert!(closed, "the host kept the connection open: {result:?}");
        // The closing reaches the host's queue soon after the socket shuts.
        assert!(wait_until(|| {
            host.poll_incoming(&Project::default());
            host.peers.is_empty()
        }));
        host.disconnect();
    }

    #[test]
    fn a_peer_that_stops_reading_never_holds_the_others_back() {
        let mut host = CollabSession::default();
        host.local_id = "peer-host".to_owned();
        let port = host.start_host(0).expect("host must bind ephemeral port");
        let code = host
            .pairing_code
            .clone()
            .expect("a hosting session has a code");
        // A peer that gives the code and then never reads a byte.
        let mut stuck = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let mut stuck_hello = CollabSession::default();
        stuck_hello.local_id = "peer-stuck".to_owned();
        let mut hello = stuck_hello.make_op(CollabOpKind::Hello, None, None, "", None);
        hello.pairing_code = Some(code.clone());
        stuck
            .write_all(format!("{}\n", serde_json::to_string(&hello).expect("json")).as_bytes())
            .expect("hello");
        let mut client = CollabSession::default();
        client.local_id = "peer-client".to_owned();
        client
            .join_peer(&format!("127.0.0.1:{port}"), &code)
            .expect("client must connect to local host");
        assert!(wait_until(|| {
            host.poll_incoming(&Project::default());
            client.poll_incoming(&Project::default());
            host.peers.contains_key("peer-stuck")
                && host.peers.contains_key("peer-client")
                && client.peers.contains_key("peer-host")
        }));

        // 30 MB of messages, fewer than a link's queue holds: the stuck
        // peer's socket fills long before. The sends used to write under a
        // shared lock and block on it. Each send is timed alone: the client
        // reading in between is slow in a debug build under load, but a
        // blocked send would stall one call for good.
        let big = "x".repeat(150_000);
        let mut slowest = Duration::ZERO;
        let mut send = |host: &mut CollabSession, op: CollabOp| {
            let started = std::time::Instant::now();
            host.broadcast_op(op);
            slowest = slowest.max(started.elapsed());
        };
        for i in 0..200 {
            let op = host.make_op(CollabOpKind::CursorMove, None, None, big.clone(), None);
            send(&mut host, op);
            if i % 20 == 0 {
                client.poll_incoming(&Project::default());
            }
        }
        let last = host.make_op(
            CollabOpKind::CursorMove,
            None,
            Some(Point::new(7.0, 7.0)),
            "fim",
            None,
        );
        send(&mut host, last);
        assert!(
            slowest < Duration::from_secs(2),
            "one send blocked for {slowest:?}"
        );
        // The reading peer still gets everything, the last move included.
        assert!(wait_until(|| {
            client.poll_incoming(&Project::default());
            client
                .peers
                .get("peer-host")
                .and_then(|p| p.cursor)
                .is_some_and(|c| (c.x - 7.0).abs() < 1e-9)
        }));
        drop(stuck);
        client.disconnect();
        host.disconnect();
    }

    #[test]
    fn peers_join_only_with_the_pairing_code_and_cannot_pose_as_others() {
        let mut host = CollabSession::default();
        host.local_id = "peer-host".to_owned();
        let port = host.start_host(0).expect("host must bind ephemeral port");
        let code = host
            .pairing_code
            .clone()
            .expect("a hosting session has a code");
        assert_eq!(normalize_code(&code).len(), 8);

        // A wrong code is refused and the peer is told why.
        let mut intruder = CollabSession::default();
        intruder.local_id = "peer-intruder".to_owned();
        intruder
            .join_peer(&format!("127.0.0.1:{port}"), "AAAA-AAAA")
            .expect("the connection itself opens");
        let mut refused = None;
        assert!(wait_until(|| {
            host.poll_incoming(&Project::default());
            for ev in intruder.poll_incoming(&Project::default()) {
                if let CollabEvent::Disconnected { reason } = ev {
                    refused = Some(reason);
                }
            }
            refused.is_some()
        }));
        assert!(refused.unwrap_or_default().contains("incorreto"));
        assert!(!intruder.is_active());
        assert!(!host.peers.contains_key("peer-intruder"));

        // Before the code nothing counts: a cursor from a raw connection is
        // neither taken in nor passed on.
        let mut raw = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        let mut sneaky = CollabSession::default();
        sneaky.local_id = "peer-sneaky".to_owned();
        let early = sneaky.make_op(
            CollabOpKind::CursorMove,
            None,
            Some(Point::new(1.0, 1.0)),
            "",
            None,
        );
        raw.write_all(format!("{}\n", serde_json::to_string(&early).expect("json")).as_bytes())
            .expect("send");
        thread::sleep(READ_POLL * 3);
        host.poll_incoming(&Project::default());
        assert!(!host.peers.contains_key("peer-sneaky"));

        // With the code it joins, the code written in any case and spacing,
        // and what it sends carries its own identity, whatever it claims.
        let mut hello = sneaky.make_op(CollabOpKind::Hello, None, None, "", None);
        hello.pairing_code = Some(code.to_lowercase().replace('-', " "));
        raw.write_all(format!("{}\n", serde_json::to_string(&hello).expect("json")).as_bytes())
            .expect("hello");
        assert!(wait_until(|| {
            host.poll_incoming(&Project::default());
            host.peers.contains_key("peer-sneaky")
        }));
        let mut forged = sneaky.make_op(
            CollabOpKind::CursorMove,
            None,
            Some(Point::new(5.0, 5.0)),
            "",
            None,
        );
        forged.author_id = "peer-victim".to_owned();
        raw.write_all(format!("{}\n", serde_json::to_string(&forged).expect("json")).as_bytes())
            .expect("forged cursor");
        assert!(wait_until(|| {
            host.poll_incoming(&Project::default());
            host.peers
                .get("peer-sneaky")
                .and_then(|p| p.cursor)
                .is_some_and(|c| (c.x - 5.0).abs() < 1e-9)
        }));
        assert!(!host.peers.contains_key("peer-victim"));

        // When its connection closes, the host lets it go.
        drop(raw);
        assert!(wait_until(|| {
            host.poll_incoming(&Project::default());
            !host.peers.contains_key("peer-sneaky")
        }));
        host.disconnect();
    }

    #[test]
    fn two_peers_asking_for_one_element_together_never_both_own_it() {
        let mut host = CollabSession::default();
        host.local_id = "peer-host".to_owned();
        let port = host.start_host(0).expect("host must bind ephemeral port");
        let code = host
            .pairing_code
            .clone()
            .expect("a hosting session has a code");
        let mut ana = CollabSession::default();
        ana.local_id = "peer-ana".to_owned();
        let mut bruno = CollabSession::default();
        bruno.local_id = "peer-bruno".to_owned();
        for peer in [&mut ana, &mut bruno] {
            peer.join_peer(&format!("127.0.0.1:{port}"), &code)
                .expect("connect");
        }
        assert!(wait_until(|| {
            host.poll_incoming(&Project::default());
            ana.poll_incoming(&Project::default());
            bruno.poll_incoming(&Project::default());
            ana.welcomed && bruno.welcomed && host.peers.len() == 2
        }));

        // Both ask before hearing anything: each used to keep its own lock.
        assert_eq!(
            ana.try_acquire_lock("guid-wall", None),
            Ok(LockAttempt::Requested)
        );
        assert_eq!(
            bruno.try_acquire_lock("guid-wall", None),
            Ok(LockAttempt::Requested)
        );
        assert!(
            ana.locks.is_empty() && bruno.locks.is_empty(),
            "nothing is held before the host decides"
        );
        let owner_on = |s: &CollabSession| s.locks.get("guid-wall").map(|l| l.owner_id.clone());
        // The grant reaches everyone, the refusal only the other one, and
        // either may come first.
        assert!(wait_until(|| {
            host.poll_incoming(&Project::default());
            ana.poll_incoming(&Project::default());
            bruno.poll_incoming(&Project::default());
            owner_on(&host).is_some()
                && owner_on(&ana) == owner_on(&host)
                && owner_on(&bruno) == owner_on(&host)
                && ana.pending_locks.is_empty()
                && bruno.pending_locks.is_empty()
                && ana.conflicts.len() + bruno.conflicts.len() > 0
        }));
        let owner = owner_on(&host).unwrap_or_default();
        assert!(owner == "peer-ana" || owner == "peer-bruno", "{owner}");
        // The other one was told no, and cannot take it.
        let (loser, winner) = if owner == "peer-ana" {
            (&mut bruno, "peer-ana")
        } else {
            (&mut ana, "peer-bruno")
        };
        assert!(!loser.conflicts.is_empty());
        assert!(loser.try_acquire_lock("guid-wall", None).is_err());
        assert_eq!(owner_on(loser).as_deref(), Some(winner));

        // The host's own lock is immediate and wins over a later request.
        assert_eq!(
            host.try_acquire_lock("guid-door", None),
            Ok(LockAttempt::Held)
        );
        assert!(wait_until(|| {
            ana.poll_incoming(&Project::default());
            ana.is_locked_by_other("guid-door").is_some()
        }));
        ana.disconnect();
        bruno.disconnect();
        host.disconnect();
    }

    #[test]
    fn an_edit_on_an_older_revision_cannot_undo_a_later_change() {
        let mut host_project = Project::default();
        host_project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        host_project.ensure_all_guids();
        let mut host = CollabSession::default();
        host.local_id = "peer-host".to_owned();
        let port = host.start_host(0).expect("host must bind ephemeral port");
        let code = host.pairing_code.clone().expect("code");
        let mut client_project = Project::default();
        let mut client = CollabSession::default();
        client.local_id = "peer-client".to_owned();
        client
            .join_peer(&format!("127.0.0.1:{port}"), &code)
            .expect("connect");
        assert!(wait_until(|| {
            pump(&mut host, &mut host_project);
            pump(&mut client, &mut client_project);
            room_names(&client_project) == ["Sala"]
        }));
        let sala = host_project.rooms[0].id;

        // Both rename the room from the same revision; the host's goes
        // first. The client's late rename used to win, undoing it.
        let before = host_project.clone();
        host_project.rooms[0].name = "Sala de estar".to_owned();
        host.broadcast_edit(&before, &host_project, "Renomear");
        let before = client_project.clone();
        let index = client_project
            .rooms
            .iter()
            .position(|r| r.id == sala)
            .unwrap();
        client_project.rooms[index].name = "Living".to_owned();
        client.broadcast_edit(&before, &client_project, "Renomear");
        assert!(wait_until(|| {
            pump(&mut host, &mut host_project);
            pump(&mut client, &mut client_project);
            room_names(&client_project) == ["Sala de estar"] && !client.conflicts.is_empty()
        }));
        assert_eq!(room_names(&host_project), ["Sala de estar"]);
        assert!(
            client
                .conflicts
                .iter()
                .any(|c| c.resolution.contains("mudou depois"))
        );

        // Edits to other elements on an old revision still go through, and
        // the same peer may follow up its own change.
        let before = client_project.clone();
        client_project
            .add_room(Point::new(5.0, 0.0), Point::new(8.0, 3.0), "Cozinha")
            .unwrap();
        client.broadcast_edit(&before, &client_project, "Cozinha");
        let before = client_project.clone();
        let cozinha = client_project
            .rooms
            .iter()
            .position(|r| r.name == "Cozinha")
            .unwrap();
        client_project.rooms[cozinha].name = "Copa".to_owned();
        client.broadcast_edit(&before, &client_project, "Renomear cozinha");
        assert!(wait_until(|| {
            pump(&mut host, &mut host_project);
            pump(&mut client, &mut client_project);
            room_names(&host_project) == ["Copa", "Sala de estar"]
        }));

        // A peer ignores an edit numbered no later than what it has.
        let mut stale = host.make_op(CollabOpKind::Delta, None, None, "velha", None);
        stale.revision = client.revision;
        stale.delta = Some(merge::ProjectDelta::default());
        assert_eq!(client.client_receive(&stale, &client_project), Ok(None));
        client.disconnect();
        host.disconnect();
    }

    /// Polls `session`, applying the project it hands back.
    fn pump(session: &mut CollabSession, project: &mut Project) {
        for ev in session.poll_incoming(project) {
            if let CollabEvent::ProjectUpdated {
                project: updated, ..
            } = ev
            {
                *project = *updated;
            }
        }
    }

    fn room_names(project: &Project) -> Vec<String> {
        let mut names: Vec<String> = project.rooms.iter().map(|r| r.name.clone()).collect();
        names.sort();
        names
    }

    #[test]
    fn host_and_client_share_cursors_locks_and_element_edits_over_loopback_tcp() {
        let mut host_project = Project::default();
        host_project
            .add_room(Point::new(0.0, 0.0), Point::new(4.0, 3.0), "Sala")
            .unwrap();
        host_project.ensure_all_guids();
        let mut host = CollabSession::default();
        host.local_id = "peer-host".to_owned();
        host.display_name = "Ana (Host)".to_owned();
        let port = host.start_host(0).expect("host must bind ephemeral port");
        let code = host
            .pairing_code
            .clone()
            .expect("a hosting session has a code");

        let mut client_project = Project::default();
        let mut client = CollabSession::default();
        client.local_id = "peer-client".to_owned();
        client.display_name = "Bruno (Peer)".to_owned();
        client
            .join_peer(&format!("127.0.0.1:{port}"), &code)
            .expect("client must connect to local host");

        // 1. Joining brings the host's project.
        assert!(wait_until(|| {
            pump(&mut host, &mut host_project);
            pump(&mut client, &mut client_project);
            client.peers.contains_key("peer-host") && room_names(&client_project) == ["Sala"]
        }));

        // 2. Cursor presence from client to host.
        client.broadcast_cursor(Point::new(3.5, 4.2), Some("guid-room-1".to_owned()));
        assert!(wait_until(|| {
            pump(&mut host, &mut host_project);
            host.peers
                .get("peer-client")
                .and_then(|p| p.cursor)
                .is_some_and(|c| (c.x - 3.5).abs() < 1e-6 && (c.y - 4.2).abs() < 1e-6)
        }));

        // 3. Each adds a room at the same time: whole-project replacement
        // used to keep only one of them.
        let before = host_project.clone();
        host_project
            .add_room(Point::new(5.0, 0.0), Point::new(8.0, 3.0), "Cozinha")
            .unwrap();
        host.broadcast_edit(&before, &host_project, "Cozinha");
        let before = client_project.clone();
        let quarto = client_project
            .add_room(Point::new(0.0, 4.0), Point::new(3.0, 7.0), "Quarto")
            .unwrap();
        assert!(
            quarto >= 1 << ID_RANGE_BITS,
            "the peer makes ids in its own range"
        );
        client.broadcast_edit(&before, &client_project, "Quarto");
        // The client has both rooms before the host's acknowledgement of
        // its own edit brings it the same revision.
        assert!(wait_until(|| {
            pump(&mut host, &mut host_project);
            pump(&mut client, &mut client_project);
            room_names(&host_project) == ["Cozinha", "Quarto", "Sala"]
                && room_names(&client_project) == ["Cozinha", "Quarto", "Sala"]
                && host.revision == client.revision
        }));

        // 4. An edit to an element the host has checked out is refused, and
        // the peer catches up with the host's project.
        let sala = host_project
            .rooms
            .iter()
            .find(|r| r.name == "Sala")
            .map(|r| r.id)
            .unwrap();
        let sala_guid = host_project.guid_of(sala).unwrap().to_string();
        assert_eq!(
            host.try_acquire_lock(&sala_guid, None),
            Ok(LockAttempt::Held)
        );
        assert!(wait_until(|| {
            pump(&mut client, &mut client_project);
            client.is_locked_by_other(&sala_guid).is_some()
        }));
        let before = client_project.clone();
        let renamed = client_project
            .rooms
            .iter()
            .position(|r| r.id == sala)
            .unwrap();
        client_project.rooms[renamed].name = "Sala renomeada".to_owned();
        client.broadcast_edit(&before, &client_project, "Renomear sala");
        assert!(wait_until(|| {
            pump(&mut host, &mut host_project);
            pump(&mut client, &mut client_project);
            !client.conflicts.is_empty()
                && room_names(&client_project) == ["Cozinha", "Quarto", "Sala"]
        }));
        assert_eq!(room_names(&host_project), ["Cozinha", "Quarto", "Sala"]);

        client.disconnect();
        host.disconnect();
    }
}
