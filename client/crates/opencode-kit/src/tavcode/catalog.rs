//! The accounts, their models and the permission modes, in the lists the pickers read.

use serde_json::{Value, json};
use tavcode_client_core::protocol::{ProviderInstance, RuntimeMode};

const MODES: [RuntimeMode; 4] =
    [RuntimeMode::ApprovalRequired, RuntimeMode::AutoAcceptEdits, RuntimeMode::Auto, RuntimeMode::FullAccess];

fn enabled(instances: &[ProviderInstance]) -> impl Iterator<Item = &ProviderInstance> {
    instances.iter().filter(|instance| instance.enabled)
}

pub(super) fn providers(instances: &[ProviderInstance]) -> Value {
    enabled(instances).map(|i| json!({ "id": i.id, "name": i.display_name, "driver": i.driver.as_str() })).collect()
}

/// The account's default model comes first. The thinking levels are the variants of a model.
pub(super) fn models(instances: &[ProviderInstance]) -> Value {
    let mut list = Vec::new();
    for instance in enabled(instances) {
        let mut models: Vec<_> = instance.models.iter().flatten().collect();
        models.sort_by_key(|model| instance.default_model.as_ref() != Some(&model.id));
        list.extend(models.into_iter().map(|model| {
            let levels = model.thinking_levels.as_deref().unwrap_or_default();
            json!({
                "id": model.id,
                "providerID": instance.id,
                "name": model.label,
                "variants": levels.iter().map(|level| json!({ "id": level.as_str(), "name": level.label() })).collect::<Vec<_>>(),
                "defaultVariant": model.default_thinking_level.map(|level| level.as_str()),
                "capabilities": { "tools": true, "input": ["text", "image", "pdf"] },
                "enabled": true,
                "status": "active",
            })
        }));
    }
    list.into()
}

pub(super) fn agents() -> Value {
    MODES.iter().map(|mode| json!({ "id": mode.as_str(), "name": mode.label(), "mode": "primary", "native": true, "hidden": false })).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn instance(id: &str, enabled: bool) -> ProviderInstance {
        serde_json::from_value(json!({
            "id": id, "name": id, "displayName": id.to_uppercase(), "badge": "", "driver": "claude", "enabled": enabled,
            "configMode": "shared", "defaultModel": "opus",
            "models": [
                { "id": "haiku", "label": "Haiku" },
                { "id": "opus", "label": "Opus", "thinkingLevels": ["low", "high"], "defaultThinkingLevel": "high" },
            ],
        }))
        .unwrap()
    }

    #[test]
    fn every_enabled_account_brings_its_models() {
        let list = [instance("one", true), instance("off", false)];
        assert_eq!(providers(&list).as_array().unwrap().len(), 1);
        let models = models(&list);
        assert_eq!((&models[0]["id"], &models[0]["providerID"]), (&json!("opus"), &json!("one")));
        assert_eq!(models[0]["variants"][1]["id"], "high");
        assert_eq!(models.as_array().unwrap().len(), 2);
    }
}
