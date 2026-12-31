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
    #[serde(default)]
    group: Option<Group>,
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
        for id in &group.revoked {
            if id.starts_with("mobile_") {
                let key = format!("mobileKey:{id}");
                if !self.store.get_kv(&key, String::new()).is_empty() {
                    self.store.set_kv(&key, &"");
                }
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

    pub fn leave_group(&self) {
        for peer in self.store.list_peers() {
            self.delete_peer(&peer.peer.id, true);
        }
        let _guard = self.group_lock.lock();
        for id in self.read_group().mobiles {
            self.store.set_kv(&format!("mobileKey:{id}"), &"");
        }
        self.store.set_kv(
            "deviceGroup",
            &Group {
                group_id: format!("group_{}", random_key()),
                ..Default::default()
            },
        );
    }

    pub fn revoke_member(&self, id: &str) {
        self.merge_group(Group {
            revoked: [id.to_owned()].into(),
            ..Default::default()
        });
    }

    fn apply_membership(&self, incoming: Group) -> Group {
        let group = self.merge_group(incoming);
        for id in &group.revoked {
            if id.starts_with("env_") && self.store.get_peer(id).is_some() {
                self.delete_peer(id, false);
            }
        }
        group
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
        if self.group().revoked.contains(&sync.sender) || sync.group.revoked.contains(&sync.sender)
        {
            return None;
        }
        let group = self.apply_membership(sync.group);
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
            .iter()
            .map(|id| {
                let token = self.store.get_kv(&format!("mobileKey:{id}"), String::new());
                (id.clone(), token)
            })
            .collect();
        Some(Grants {
            group: Some(group),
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
        // A response can arrive after a member left or re-paired.
        if self
            .store
            .get_peer(&peer.peer.id)
            .is_none_or(|current| current.token != peer.token)
        {
            return Ok(());
        }
        if let Some(group) = response.group {
            if group.revoked.contains(&sync.sender) || group.revoked.contains(&peer.peer.id) {
                return Ok(());
            }
            self.apply_membership(group);
        }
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

    #[test]
    fn third_computer_gets_a_direct_link_and_can_authorize_the_phone_without_the_inviter() {
        let dir = tempfile::tempdir().unwrap();
        let manager = |id: &str| {
            let store = Arc::new(DaemonStore::open(&dir.path().join(id)).unwrap());
            store.set_kv("environmentId", &id);
            PeerManager::new(store.clone(), Arc::new(TunnelManager::new(store)))
        };
        let a = manager("env_A");
        let b = manager("env_B");
        let c = manager("env_C");
        let link = |first: &PeerManager, second: &PeerManager| {
            let id = first.store.get_environment_id();
            let other = second.store.get_environment_id();
            first
                .accept_peer(&other, &other, &[], &second.issue_access(&id))
                .unwrap();
            second
                .accept_peer(&id, &id, &[], &first.issue_access(&other))
                .unwrap();
        };
        link(&a, &b);
        link(&a, &c);
        let phone = a.enroll_mobile();
        let mobile = mobile_id(&a.store, &phone).unwrap();
        let announce = |target: &PeerManager, introductions: BTreeMap<String, String>| {
            let sender = a.store.get_environment_id();
            let key = target.issue_access(&sender);
            target
                .receive_group(
                    Sync {
                        sender,
                        group: a.group(),
                        computers: a.list_peers(),
                        introductions,
                    },
                    &key,
                )
                .unwrap()
        };
        let from_b = announce(&b, BTreeMap::new());
        let from_c = announce(&c, BTreeMap::new());
        assert_eq!(from_b.group.as_ref().unwrap().group_id, a.group().group_id);
        announce(
            &b,
            [("env_C".into(), from_c.introductions["env_B"].clone())].into(),
        );
        announce(
            &c,
            [("env_B".into(), from_b.introductions["env_C"].clone())].into(),
        );
        assert!(b.delete_peer("env_A", false));
        assert!(c.delete_peer("env_A", false));
        let token = b.store.get_peer("env_C").unwrap().token.unwrap();
        assert!(crate::auth::accepts_token(&c.store, &token));
        assert!(crate::auth::accepts_token(
            &b.store,
            &from_b.mobiles[&mobile]
        ));
        assert!(!crate::auth::accepts_token(
            &c.store,
            &from_b.mobiles[&mobile]
        ));
    }
}
