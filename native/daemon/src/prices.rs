//! Public API prices, used to estimate what tokens would cost without a subscription.
//!
//! They come from LiteLLM's price list, kept beside the database so estimates work offline.

use crate::tokens::TokenRecord;
use parking_lot::{Mutex, RwLock};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

const PRICE_LIST: &str =
    "https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json";
const FRESH_FOR: Duration = Duration::from_secs(24 * 3600);
const RETRY_AFTER: Duration = Duration::from_secs(600);

const INPUT: &str = "input_cost_per_token";
const OUTPUT: &str = "output_cost_per_token";
const CACHE_READ: &str = "cache_read_input_token_cost";
const CACHE_WRITE: &str = "cache_creation_input_token_cost";
const CACHE_WRITE_1H: &str = "cache_creation_input_token_cost_above_1hr";

/// US dollars per token.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Rate {
    input: f64,
    output: f64,
    cache_read: f64,
    cache_write: f64,
    cache_write_1h: f64,
}

#[derive(Debug, Clone, PartialEq)]
struct Price {
    base: Rate,
    /// Prompts longer than this pay the second rate for the whole request.
    long: Option<(i64, Rate)>,
}

impl Price {
    fn parse(fields: &Map<String, Value>) -> Option<Self> {
        let get = |name: &str, tier: &str| fields.get(&format!("{name}{tier}"))?.as_f64();
        let base = Rate {
            input: get(INPUT, "")?,
            output: get(OUTPUT, "")?,
            cache_read: get(CACHE_READ, "").or(get(INPUT, ""))?,
            cache_write: get(CACHE_WRITE, "").or(get(INPUT, ""))?,
            cache_write_1h: get(CACHE_WRITE_1H, "").or(get(CACHE_WRITE, "")).or(get(INPUT, ""))?,
        };
        let long = fields.keys().filter_map(|name| long_limit(name.strip_prefix(INPUT)?)).min();
        let long = long.map(|limit| {
            let tier = format!("_above_{limit}k_tokens");
            let cache_write = get(CACHE_WRITE, &tier).unwrap_or(base.cache_write);
            let rate = Rate {
                input: get(INPUT, &tier).unwrap_or(base.input),
                output: get(OUTPUT, &tier).unwrap_or(base.output),
                cache_read: get(CACHE_READ, &tier).unwrap_or(base.cache_read),
                cache_write,
                cache_write_1h: get(CACHE_WRITE_1H, &tier)
                    .unwrap_or(base.cache_write_1h.max(cache_write)),
            };
            (limit * 1000, rate)
        });
        Some(Self { base, long })
    }

    fn cost(&self, r: &TokenRecord) -> f64 {
        let prompt = r.input + r.cache_read + r.cache_write;
        let rate = match &self.long {
            Some((limit, rate)) if prompt > *limit => rate,
            _ => &self.base,
        };
        let hour = r.cache_write_1h.min(r.cache_write);
        r.input as f64 * rate.input
            + r.output as f64 * rate.output
            + r.cache_read as f64 * rate.cache_read
            + (r.cache_write - hour) as f64 * rate.cache_write
            + hour as f64 * rate.cache_write_1h
    }
}

/// Thousands of tokens in `_above_272k_tokens`, and nothing for batch or priority variants.
fn long_limit(suffix: &str) -> Option<i64> {
    suffix.strip_prefix("_above_")?.strip_suffix("k_tokens")?.parse().ok()
}

/// Keeps the vendors' own prices from the full list, without resellers and other fields.
fn own_prices(list: &Value) -> Map<String, Value> {
    let mut kept = Map::new();
    for (name, fields) in list.as_object().into_iter().flatten() {
        let model = name.strip_prefix("gemini/").unwrap_or(name);
        let Some(fields) = fields.as_object().filter(|_| !model.contains('/')) else { continue };
        let costs: Map<String, Value> = fields
            .iter()
            .filter(|(field, _)| {
                [CACHE_WRITE_1H, INPUT, OUTPUT, CACHE_READ, CACHE_WRITE].iter().any(|base| {
                    field.strip_prefix(base).is_some_and(|s| s.is_empty() || long_limit(s).is_some())
                })
            })
            .map(|(field, cost)| (field.clone(), cost.clone()))
            .collect();
        if Price::parse(&costs).is_some() {
            kept.insert(model.to_owned(), costs.into());
        }
    }
    kept
}

/// The price list's name for a model that an agent's logs call something else.
fn listed_name(model: &str) -> &str {
    // Antigravity adds the thinking level, which costs the same per token.
    let model = ["-extra-low", "-low", "-medium", "-high"]
        .iter()
        .find_map(|level| model.strip_suffix(level).filter(|name| name.starts_with("gemini-")))
        .unwrap_or(model);
    match model {
        // Google sells it without the generation in its name.
        "gemini-4-helium" => "gemini-helium",
        "gemini-3.1-pro" => "gemini-3.1-pro-preview",
        _ => model,
    }
}

fn parse_all(kept: &Map<String, Value>) -> HashMap<String, Price> {
    let price = |(name, fields): (&String, &Value)| {
        Some((name.clone(), Price::parse(fields.as_object()?)?))
    };
    kept.iter().filter_map(price).collect()
}

pub struct PriceList {
    file: PathBuf,
    prices: RwLock<HashMap<String, Price>>,
    tried: Mutex<Option<Instant>>,
}

impl PriceList {
    pub fn new(file: PathBuf) -> Self {
        let saved = fs::read(&file).ok().and_then(|raw| serde_json::from_slice(&raw).ok());
        let prices = saved.as_ref().map(parse_all).unwrap_or_default();
        Self { file, prices: RwLock::new(prices), tried: Mutex::new(None) }
    }

    /// `None` when the model has no public price.
    pub fn cost(&self, record: &TokenRecord) -> Option<f64> {
        let prices = self.prices.read();
        let price = prices.get(&record.model).or_else(|| prices.get(listed_name(&record.model)))?;
        Some(price.cost(record))
    }

    /// Downloads the list once a day. Without a connection the saved one stays in use.
    pub async fn update(&self) {
        let age = fs::metadata(&self.file)
            .and_then(|meta| meta.modified())
            .ok()
            .and_then(|at| SystemTime::now().duration_since(at).ok());
        if age.is_some_and(|age| age < FRESH_FOR) && !self.prices.read().is_empty() {
            return;
        }
        {
            let mut tried = self.tried.lock();
            if tried.is_some_and(|at| at.elapsed() < RETRY_AFTER) {
                return;
            }
            *tried = Some(Instant::now());
        }
        if let Err(e) = self.download().await {
            eprintln!("[tavcode-daemon] could not update model prices: {e}");
        }
    }

    async fn download(&self) -> Result<(), String> {
        let request = reqwest::Client::new().get(PRICE_LIST).timeout(Duration::from_secs(20));
        let response = request.send().await.and_then(reqwest::Response::error_for_status);
        let list: Value =
            response.map_err(|e| e.to_string())?.json().await.map_err(|e| e.to_string())?;
        let kept = own_prices(&list);
        if kept.is_empty() {
            return Err("the price list has an unknown format".into());
        }
        *self.prices.write() = parse_all(&kept);
        let raw = serde_json::to_vec(&kept).map_err(|e| e.to_string())?;
        fs::write(&self.file, raw).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn list() -> Value {
        json!({
            "sample_spec": { "mode": "chat" },
            "claude-x": { INPUT: 4e-6, OUTPUT: 2e-5, CACHE_READ: 2e-7, CACHE_WRITE: 5e-6,
                CACHE_WRITE_1H: 8e-6, "input_cost_per_token_batches": 2e-6 },
            "gpt-x": { INPUT: 8e-6, OUTPUT: 4e-5, CACHE_READ: 4e-7,
                "input_cost_per_token_above_272k_tokens": 1.6e-5,
                "input_cost_per_token_above_272k_tokens_priority": 9.0,
                "output_cost_per_token_above_272k_tokens": 6e-5,
                "cache_read_input_token_cost_above_272k_tokens": 8e-7 },
            "gemini/gemini-x": { INPUT: 3e-6, OUTPUT: 1.5e-5 },
            "gemini-helium": { INPUT: 1.5e-6, OUTPUT: 7.5e-6 },
            "azure/gpt-y": { INPUT: 1.0, OUTPUT: 1.0 },
        })
    }

    fn record(model: &str, counts: [i64; 5]) -> TokenRecord {
        let [input, output, cache_read, cache_write, cache_write_1h] = counts;
        TokenRecord { key: String::new(), at: 0, model: model.into(), input, output, cache_read, cache_write, cache_write_1h }
    }

    #[test]
    fn prices_cache_length_and_long_prompts() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("prices.json");
        fs::write(&file, serde_json::to_vec(&own_prices(&list())).unwrap()).unwrap();
        let prices = PriceList::new(file);
        let cost = |model, counts| {
            prices.cost(&record(model, counts)).map(|usd| (usd * 1e6).round() / 1e6)
        };
        const M: i64 = 1_000_000;
        // 4 + 20 + 0.2, then 0.6M written for five minutes and 0.4M for an hour.
        assert_eq!(cost("claude-x", [M, M, M, M, 400_000]), Some(24.2 + 3.0 + 3.2));
        assert_eq!(cost("gpt-x", [72_000, 1000, 200_000, 0, 0]), Some(0.576 + 0.04 + 0.08));
        assert_eq!(cost("gpt-x", [72_001, 0, 200_000, 0, 0]), Some(1.312016));
        assert_eq!(cost("gemini-x", [M, 0, 0, 0, 0]), Some(3.0));
        assert_eq!(cost("gemini-x-extra-low", [M, 0, 0, 0, 0]), Some(3.0));
        assert_eq!(cost("gemini-4-helium", [M, M, 0, 0, 0]), Some(9.0));
        assert_eq!(cost("gpt-x-high", [M, 0, 0, 0, 0]), None);
        assert_eq!(cost("gpt-y", [M, 0, 0, 0, 0]), None);
    }
}
