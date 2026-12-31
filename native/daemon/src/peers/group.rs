//! Only authenticated computers exchange membership. Mobile credentials are
//! generated independently by each computer and never depend on a relay.
use super::*;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Group {
    pub group_id: String,
    pub mobiles: BTreeSet<String>,
    pub revoked: BTreeSet<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sync {
    pub sender: String,
    pub group: Group,
    pub computers: Vec<EnvironmentPeer>,
    pub introductions: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
pub struct Grants {
    mobiles: BTreeMap<String, String>,
    introductions: BTreeMap<String, String>,
}

fn random_key() -> String {
    let mut bytes = [0; 32];
    rand::thread_rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn mobile_id(store: &DaemonStore, token: &str) -> Option<String> {
    let (id, _) = token.split_once('.')?;
    if !id.starts_with("mobile_") || id.len() != 23 {
        return None;
    }
    let group: Group = store.get_kv("deviceGroup", Group::default());
    let key = store.get_kv(&format!("mobileKey:{id}"), String::new());
    (group.mobiles.contains(id)
        && !group.revoked.contains(id)
        && !key.is_empty()
        && crate::auth::timing_safe_match(token, &key))
    .then(|| id.to_owned())
}

impl PeerManager {
    pub fn group(&self) -> Group {
        let _guard = self.group_lock.lock();
        self.read_group()
    }

    fn read_group(&self) -> Group {
        self.store.get_kv(
            "deviceGroup",
            Group {
                group_id: format!("group_{}", self.store.get_environment_id()),
                ..Default::default()
            },
        )
    }

    fn merge_group(&self, incoming: Group) -> Group {
        let _guard = self.group_lock.lock();
        let mut group = self.read_group();
        if incoming.group_id.starts_with("group_") && incoming.group_id < group.group_id {
            group.group_id = incoming.group_id;
        }
        group.revoked.extend(incoming.revoked);
        group.mobiles.extend(incoming.mobiles);
        group.mobiles.retain(|id| !group.revoked.contains(id));
        for id in &group.mobiles {
            let key = format!("mobileKey:{id}");
            if self.store.get_kv(&key, String::new()).is_empty() {
                self.store.set_kv(&key, &format!("{id}.{}", random_key()));
            }
        }
        self.store.set_kv("deviceGroup", &group);
        group
    }

    pub fn enroll_mobile(&self) -> String {
        let id = format!("mobile_{}", &random_key()[..16]);
        self.merge_group(Group {
            mobiles: [id.clone()].into(),
            ..Default::default()
        });
        self.store.get_kv(&format!("mobileKey:{id}"), String::new())
    }

    pub fn revoke_member(&self, id: &str) {
        self.merge_group(Group {
            revoked: [id.to_owned()].into(),
            ..Default::default()
        });
    }

    pub fn receive_group(&self, sync: Sync, bearer: &str) -> Option<Grants> {
        let key = self
            .store
            .get_kv(&format!("access:{}", sync.sender), String::new());
        if key.is_empty()
            || self.store.get_peer(&sync.sender).is_none()
            || !crate::auth::timing_safe_match(bearer, &key)
        {
            return None;
        }
        let local = self.store.get_environment_id();
        if sync.group.revoked.contains(&local) {
            return None;
        }
        let group = self.merge_group(sync.group);
        for id in &group.revoked {
            if id.starts_with("env_") && self.store.get_peer(id).is_some() {
                self.delete_peer(id, false);
            }
        }
        let mut introductions = BTreeMap::new();
        for peer in sync.computers {
            if peer.id == local
                || peer.id == sync.sender
                || group.revoked.contains(&peer.id)
                || !peer.id.starts_with("env_")
                || !peer.id[4..].bytes().all(|b| b.is_ascii_alphanumeric())
            {
                continue;
            }
            if self.store.get_peer(&peer.id).is_none() {
                introductions.insert(peer.id.clone(), self.issue_access(&peer.id));
                if let Some(token) = sync.introductions.get(&peer.id) {
                    self.accept_peer(&peer.id, &peer.name, &peer.urls, token)
                        .ok()?;
                }
            }
        }
        let mobiles = group
            .mobiles
            .into_iter()
            .map(|id| {
                let token = self.store.get_kv(&format!("mobileKey:{id}"), String::new());
                (id, token)
            })
            .collect();
        Some(Grants {
            mobiles,
            introductions,
        })
    }

    pub async fn sync_group(&self, peer: &StoredPeer, url: &str) -> Result<(), reqwest::Error> {
        let Some(token) = &peer.token else {
            return Ok(());
        };
        let key = format!("introductions:{}", peer.peer.id);
        let sync = Sync {
            sender: self.store.get_environment_id(),
            group: self.group(),
            computers: self.list_peers(),
            introductions: self.store.get_kv(&key, BTreeMap::new()),
        };
        let response = self
            .http
            .post(format!("{url}/api/group/sync"))
            .bearer_auth(token)
            .json(&sync)
            .send()
            .await?
            .error_for_status()?
            .json::<Grants>()
            .await?;
        for (id, grant) in response.mobiles {
            self.store
                .set_kv(&format!("mobileGrant:{}:{id}", peer.peer.id), &grant);
        }
        for (id, grant) in response.introductions {
            let _guard = self.group_lock.lock();
            let key = format!("introductions:{id}");
            let mut grants: BTreeMap<String, String> = self.store.get_kv(&key, BTreeMap::new());
            grants.insert(peer.peer.id.clone(), grant);
            self.store.set_kv(&key, &grants);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_mobile_tokens_survive_relay_loss_and_stale_sync_cannot_undo_revocation() {
        let dir = tempfile::tempdir().unwrap();
        let manager = |name: &str| {
            let store = Arc::new(DaemonStore::open(&dir.path().join(name)).unwrap());
            PeerManager::new(store.clone(), Arc::new(TunnelManager::new(store)))
        };
        let a = manager("a.db");
        let b = manager("b.db");
        let first = a.enroll_mobile();
        let second = a.enroll_mobile();
        let id = mobile_id(&a.store, &first).unwrap();
        let old = a.group();
        b.merge_group(old.clone());
        let direct = b.store.get_kv(&format!("mobileKey:{id}"), String::new());
        assert_ne!(direct, first);
        assert!(mobile_id(&b.store, &first).is_none());
        assert_eq!(mobile_id(&b.store, &direct).as_ref(), Some(&id));
        a.revoke_member(&id);
        b.merge_group(a.group());
        b.merge_group(old);
        assert!(mobile_id(&b.store, &direct).is_none());
        assert!(mobile_id(&a.store, &second).is_some());
    }
}
