//! The connection's workers: the serial fetch queue answering `Request`s and the serial write
//! queue running `Write`s, each waking the window when data lands.

mod writes;

use std::ops::ControlFlow;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use rune_core::Waker;

use self::writes::handle_write_boxed;
#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub use self::writes::{install_rewind_write_hook, install_session_menu_write_hook};
use super::{Incoming, MessagePageRequest, Request, Server, SessionQuery, Write};
use crate::async_task::{AsyncQueue, async_queue};
use crate::wire_error::WireError;

/// Page size of the root-session index read.
pub const SESSION_INDEX_LIMIT: usize = 500;

/// Legacy path tag retained for reconnect retry-slot matching.
pub const SESSION_INDEX_PATH: &str = "/api/session?parentID=null&archived=false&order=desc&limit=500";

const EVENTS_IDLE: Duration = Duration::from_secs(45);

#[cfg(target_arch = "wasm32")]
pub(super) use super::web::{read_events, wake_reconnects};

/// Starts the event stream and serial fetch/write queues.
pub fn connect(server: Server, wake: Waker) -> (AsyncQueue<Request>, AsyncQueue<Write>, Receiver<Incoming>) {
    connect_with_idle(server, wake, EVENTS_IDLE)
}

/// [`connect`], keeping the `idle` parameter for callers that configure stream silence limits.
pub fn connect_with_idle(server: Server, wake: Waker, idle: Duration) -> (AsyncQueue<Request>, AsyncQueue<Write>, Receiver<Incoming>) {
    let (inbox_tx, inbox) = channel();
    let (req_tx, write_tx) = spawn_workers(&server, &inbox_tx, &wake);
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = idle;
        let link = crate::tavcode::Link::for_server(&server);
        let _ = link.attach(inbox_tx, wake);
    }
    #[cfg(target_arch = "wasm32")]
    read_events(&server, idle, &inbox_tx, &wake);
    (req_tx, write_tx, inbox)
}

async fn handle_request(r: Request, server: Server, inbox_tx: Sender<Incoming>, wake: Waker) -> ControlFlow<()> {
    let send = |m: Incoming| { let ok = inbox_tx.send(m).is_ok(); wake(); ok };
    let send_res = |res: Result<Incoming, WireError>| send(res.unwrap_or_else(Incoming::Failed));
    let ok = match r {
        Request::Session(id) => send_res(
            server
                .read_message_page(&MessagePageRequest::newest(&id), true, false)
                .await
                .map(|(page, _)| Incoming::Messages { session: id, messages: page.messages }),
        ),
        Request::Sessions { epoch } => {
            let query = SessionQuery { archived: Some(false), limit: Some(SESSION_INDEX_LIMIT), ..Default::default() };
            send_res(server.fetch_sessions(&query).await.map(|sessions| Incoming::Sessions { sessions, epoch }))
        }
        Request::Projects { epoch } => send_res(server.projects().await.map(|projects| Incoming::Projects { projects, epoch })),
        Request::DefaultDirectory(seq) => send(Incoming::DefaultDirectory(seq, server.default_directory().await)),
        Request::Flags { directory, req } => { let outcome = server.flags(directory.as_deref()).await; send(Incoming::Flags { directory, req, outcome }) }
        Request::Info(id) => match server.listed_session(&id).await {
            Ok(Some(info)) => send(Incoming::Info(info)),
            Ok(None) => true,
            Err(e) => send(Incoming::Failed(e)),
        },
        Request::Lookup(id) => match server.listed_session(&id).await {
            Ok(None) => send(Incoming::LookupMissing(id)),
            Ok(Some(info)) => send(Incoming::Info(info)),
            Err(e) if e.is_session_not_found() => send(Incoming::LookupMissing(id)),
            Err(_) => true,
        },
        Request::Active { epoch } => send(match server.active_sessions().await {
            Ok(ids) => Incoming::Active { ids, epoch },
            Err(e) => Incoming::ActiveFailed(e),
        }),
        Request::Pending { session, directory, epoch } => {
            let (permissions, forms) = if session == "global" {
                (Ok(Vec::new()), server.pending_global_forms(directory.as_deref()).await)
            } else {
                (server.pending_permissions(&session).await, server.pending_forms(&session).await)
            };
            send(Incoming::Pending { session, directory, epoch, permissions, forms })
        }
        Request::Worktrees { project, root } => send(match server.worktrees(&project, &root).await {
            Ok((directories, managed)) => Incoming::Worktrees { project, directories, managed },
            Err(error) => Incoming::WorktreesFailed { project, error },
        }),
        Request::Branches { directory, search, generation } => { let result = server.branches(&directory, &search).await; send(Incoming::Branches { directory, search, generation, result }) }
        Request::Inbox { session: id, since } => { let result = server.inbox_items(&id).await; send(Incoming::Inbox { session: id, since, result }) }
        Request::Children(id) => server.fetch_children(&id).await.map_or(true, |sessions| send(Incoming::Children { parent: id, sessions })),
    };
    if ok { ControlFlow::Continue(()) } else { ControlFlow::Break(()) }
}

/// The serial fetch and write queues, answering into `inbox_tx` while borrowing shared task-pool
/// workers only when active (zero dedicated idle OS threads per server).
pub(super) fn spawn_workers(server: &Server, inbox_tx: &Sender<Incoming>, wake: &Waker) -> (AsyncQueue<Request>, AsyncQueue<Write>) {
    let write_tx = {
        let (server, inbox_tx, wake) = (server.clone(), inbox_tx.clone(), wake.clone());
        struct WriteLaneEntry {
            queue: AsyncQueue<(Write, std::sync::Arc<()>)>,
            active: std::sync::Arc<()>,
        }
        let mut lanes: std::collections::HashMap<_, WriteLaneEntry> = std::collections::HashMap::new();
        async_queue("opencode-write", move |w: Write| {
            let key = w.lane();
            if lanes.len() > 1 || (lanes.len() == 1 && !lanes.contains_key(&key)) {
                lanes.retain(|k, entry| *k == key || std::sync::Arc::get_mut(&mut entry.active).is_none());
                if lanes.capacity() > 32 && lanes.len() <= 8 {
                    lanes.shrink_to(16);
                }
            }
            let sent = {
                let lane = lanes.entry(key.clone()).or_insert_with(|| {
                    let (s, i, wk) = (server.clone(), inbox_tx.clone(), wake.clone());
                    WriteLaneEntry {
                        queue: async_queue("opencode-write-session", move |(item, active)| {
                            let (s, i, wk) = (s.clone(), i.clone(), wk.clone());
                            async move {
                                let flow = handle_write_boxed(item, s, i, wk).await;
                                drop(active);
                                flow
                            }
                        }),
                        active: std::sync::Arc::new(()),
                    }
                });
                lane.queue.send((w, std::sync::Arc::clone(&lane.active)))
            };
            let fallback = match sent {
                Ok(()) => None,
                Err(error) => {
                    let (item, active) = error.0;
                    drop(active);
                    lanes.remove(&key);
                    Some(item)
                }
            };
            let (s, i, wk) = (server.clone(), inbox_tx.clone(), wake.clone());
            async move {
                match fallback {
                    Some(item) => handle_write_boxed(item, s, i, wk).await,
                    None => ControlFlow::Continue(()),
                }
            }
        })
    };
    let req_tx = {
        let (server, inbox_tx, wake) = (server.clone(), inbox_tx.clone(), wake.clone());
        async_queue("opencode-fetch", move |r: Request| handle_request(r, server.clone(), inbox_tx.clone(), wake.clone()))
    };
    (req_tx, write_tx)
}
