use crate::pack::{self, Pose, Result};
use reqwest::{header::RETRY_AFTER, Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::BTreeMap, path::PathBuf, sync::Mutex,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
};
use zeroize::Zeroizing;

const REQUEST_GAP: Duration = Duration::from_secs(10);
const MAX_RESPONSE: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    DeepSeek,
    KimiCn,
    KimiGlobal,
    OpenRouter,
}

impl Provider {
    pub const ALL: [Self; 4] = [Self::DeepSeek, Self::KimiCn, Self::KimiGlobal, Self::OpenRouter];

    fn endpoint(self) -> &'static str {
        match self {
            Self::DeepSeek => "https://api.deepseek.com/user/balance",
            Self::KimiCn => "https://api.moonshot.cn/v1/users/me/balance",
            Self::KimiGlobal => "https://api.moonshot.ai/v1/users/me/balance",
            Self::OpenRouter => "https://openrouter.ai/api/v1/key",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::DeepSeek => "DeepSeek",
            Self::KimiCn => "Kimi 国内站",
            Self::KimiGlobal => "Kimi 国际站",
            Self::OpenRouter => "OpenRouter",
        }
    }

    fn credential_name(self, namespace: &str) -> Vec<u16> {
        let suffix = match self {
            Self::DeepSeek => "deepseek",
            Self::KimiCn => "kimi-cn",
            Self::KimiGlobal => "kimi-global",
            Self::OpenRouter => "openrouter",
        };
        format!("{namespace}/quota/{suffix}\0").encode_utf16().collect()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Balance {
    currency: String,
    available: Option<f64>,
    cash: Option<f64>,
    gift: Option<f64>,
    limit: Option<f64>,
    used: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct Sample {
    balances: Vec<Balance>,
    available: Option<bool>,
    depleted: bool,
}

fn number(value: &Value) -> Option<f64> {
    value.as_f64().or_else(|| value.as_str()?.parse().ok()).filter(|n| n.is_finite())
}

fn amount(value: &Value, name: &str) -> Result<Option<f64>> {
    match value.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => number(value).map(Some).ok_or_else(|| "厂商返回了无效的金额".into()),
    }
}

fn parse(provider: Provider, root: Value) -> Result<Sample> {
    let invalid = || "厂商返回的额度格式暂不支持".to_string();
    let balances;
    let available;
    let depleted;
    match provider {
        Provider::DeepSeek => {
            let open = root["is_available"].as_bool().ok_or_else(invalid)?;
            balances = root["balance_infos"].as_array().ok_or_else(invalid)?.iter().map(|row| {
                let currency = row["currency"].as_str().filter(|s| {
                    s.len() == 3 && s.bytes().all(|c| c.is_ascii_uppercase())
                }).ok_or_else(invalid)?;
                Ok(Balance { currency: currency.into(),
                    available: Some(amount(row, "total_balance")?.ok_or_else(invalid)?),
                    gift: amount(row, "granted_balance")?, cash: amount(row, "topped_up_balance")?,
                    limit: None, used: None })
            }).collect::<Result<Vec<_>>>()?;
            available = Some(open);
            depleted = !open;
        }
        Provider::KimiCn | Provider::KimiGlobal => {
            let data = &root["data"];
            let left = amount(data, "available_balance")?.ok_or_else(invalid)?;
            available = Some(left > 0.0);
            depleted = left <= 0.0;
            balances = vec![Balance {
                currency: if provider == Provider::KimiCn { "CNY" } else { "USD" }.into(),
                available: Some(left), cash: amount(data, "cash_balance")?, gift: amount(data, "voucher_balance")?,
                limit: None, used: None,
            }];
        }
        Provider::OpenRouter => {
            let data = &root["data"];
            if data["is_management_key"].as_bool() == Some(true) {
                return Err("请使用 OpenRouter 普通 API Key".into());
            }
            let limit = amount(data, "limit")?;
            let remaining = amount(data, "limit_remaining")?;
            let used = amount(data, "usage")?.ok_or_else(invalid)?;
            let left = limit.and(remaining);
            depleted = limit == Some(0.0) || left.is_some_and(|n| n <= 0.0);
            available = left.map(|n| n > 0.0).or_else(|| depleted.then_some(false));
            balances = vec![Balance { currency: "USD".into(), available: left,
                cash: None, gift: None, limit, used: Some(used) }];
        }
    }
    Ok(Sample { balances, available, depleted })
}

fn normalized_key(raw: String) -> Result<Zeroizing<String>> {
    let raw = Zeroizing::new(raw);
    let trimmed = raw.trim();
    let key = trimmed.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
        .or_else(|| trimmed.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(trimmed).trim();
    if !(8..=512).contains(&key.len()) || !key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {
        return Err("请粘贴完整的单个 API Key，检查是否夹带多行内容".into());
    }
    Ok(Zeroizing::new(key.to_string()))
}

fn get_key(namespace: &str, provider: Provider) -> Result<Option<Zeroizing<String>>> {
    let target = provider.credential_name(namespace);
    let mut ptr = std::ptr::null_mut();
    // CredReadW allocates the returned credentials. Copy the blob before calling CredFree.
    unsafe {
        if CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) == 0 {
            if std::io::Error::last_os_error().raw_os_error() == Some(1168) {
                return Ok(None);
            }
            return Err("无法访问 Windows 凭据管理器".into());
        }
        let credential = &*ptr;
        let bytes = if credential.CredentialBlob.is_null() || credential.CredentialBlobSize > 512 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(credential.CredentialBlob, credential.CredentialBlobSize as usize).to_vec()
        };
        CredFree(ptr.cast());
        let bytes = Zeroizing::new(bytes);
        let key = std::str::from_utf8(&bytes).map_err(|_| "Windows 凭据内容无效")?;
        if key.is_empty() { return Err("Windows 凭据内容为空".into()); }
        Ok(Some(Zeroizing::new(key.to_owned())))
    }
}

fn write_key(namespace: &str, provider: Provider, key: &str) -> Result<()> {
    let mut target = provider.credential_name(namespace);
    let mut blob = Zeroizing::new(key.as_bytes().to_vec());
    let mut credential = CREDENTIALW::default();
    credential.Type = CRED_TYPE_GENERIC;
    credential.TargetName = target.as_mut_ptr();
    credential.CredentialBlob = blob.as_mut_ptr();
    credential.CredentialBlobSize = blob.len() as u32;
    credential.Persist = CRED_PERSIST_LOCAL_MACHINE;
    // The WinCred call copies the buffers before it returns.
    if unsafe { CredWriteW(&credential, 0) } == 0 { return Err("无法保存 Windows 凭据".into()); }
    Ok(())
}

fn erase_key(namespace: &str, provider: Provider) -> Result<()> {
    let name = provider.credential_name(namespace);
    if unsafe { CredDeleteW(name.as_ptr(), CRED_TYPE_GENERIC, 0) } == 0 &&
        std::io::Error::last_os_error().raw_os_error() != Some(1168) {
        return Err("无法删除 Windows 凭据".into());
    }
    Ok(())
}

struct RequestError {
    message: String,
    retry: Option<Duration>,
}

impl From<&str> for RequestError {
    fn from(message: &str) -> Self { Self { message: message.into(), retry: None } }
}

fn retry_delay(header: Option<&str>, now: SystemTime) -> Duration {
    let seconds = header.and_then(|value| {
        let value = value.trim();
        value.parse::<u64>().ok().or_else(|| {
            let delay = httpdate::parse_http_date(value).ok()?.duration_since(now).unwrap_or_default();
            Some(delay.as_secs().saturating_add(u64::from(delay.subsec_nanos() != 0)))
        })
    }).unwrap_or(60).clamp(REQUEST_GAP.as_secs(), u32::MAX.into());
    Duration::from_secs(seconds)
}

async fn query(client: &Client, provider: Provider, key: &str) -> std::result::Result<Sample, RequestError> {
    query_at(client, provider, provider.endpoint(), key).await
}

async fn query_at(client: &Client, provider: Provider, endpoint: &str, key: &str) -> std::result::Result<Sample, RequestError> {
    let mut response = client.get(endpoint).bearer_auth(key).send().await
        .map_err(|e| if e.is_timeout() { "连接超时，请重试" } else { "无法连接厂商。请检查网络或系统代理，暂不支持 PAC 自动代理。" })?;
    match response.status() {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => return Err("厂商拒绝了这个 Key，请确认 Key 和站点".into()),
        StatusCode::TOO_MANY_REQUESTS => {
            let retry = retry_delay(response.headers().get(RETRY_AFTER).and_then(|s| s.to_str().ok()), SystemTime::now());
            return Err(RequestError { message: format!("厂商限流，{} 秒后可重试", retry.as_secs()), retry: Some(retry) });
        }
        status if !status.is_success() => return Err("厂商服务暂不可用，请稍后重试".into()),
        _ => {}
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "额度响应未完整接收")? {
        if data.len() + chunk.len() > MAX_RESPONSE { return Err("额度响应大小超限".into()); }
        data.extend_from_slice(&chunk);
    }
    let value = serde_json::from_slice(&data).map_err(|_| "厂商返回了无法读取的额度")?;
    parse(provider, value).map_err(|message| RequestError { message, retry: None })
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Preferences {
    pub primary: Option<Provider>,
    pub references: BTreeMap<Provider, BTreeMap<String, f64>>,
}

#[derive(Default)]
struct Entry {
    configured: bool,
    sample: Option<Sample>,
    observed: Option<u64>,
    error: Option<String>,
    last_request: Option<Instant>,
    next: Option<Instant>,
    blocked_until: Option<Instant>,
    busy: bool,
    unchanged: u8,
    increase: Option<Instant>,
}

impl Entry {
    fn reserve(&mut self, now: Instant, manual: bool) -> bool {
        if self.busy || self.blocked_until.is_some_and(|until| now < until) ||
            self.last_request.is_some_and(|started| now < started + REQUEST_GAP) ||
            (!manual && self.next.is_some_and(|due| now < due)) {
            return false;
        }
        self.busy = true;
        self.last_request = Some(now);
        true
    }

    fn finish(&mut self, result: std::result::Result<Sample, RequestError>, first: bool) {
        self.busy = false;
        let now = Instant::now();
        match result {
            Ok(sample) => {
                let changed = self.sample.as_ref().is_some_and(|old| old != &sample);
                if !first && self.error.is_none() && self.sample.as_ref().is_some_and(|old| {
                    sample.balances.iter().any(|balance| {
                        old.balances.iter().find(|row| row.currency == balance.currency)
                            .and_then(|row| row.available.zip(balance.available))
                            .is_some_and(|(before, after)| after > before)
                    })
                }) {
                    self.increase = Some(now);
                } else if first {
                    self.increase = None;
                }
                self.unchanged = if changed || first { 0 } else { self.unchanged.saturating_add(1) };
                let delay = if changed { 10 } else if self.unchanged >= 10 { 300 }
                    else if self.unchanged >= 4 { 120 } else { 30 };
                self.next = Some(now + Duration::from_secs(delay));
                self.blocked_until = None;
                self.error = None;
                self.observed = Some(SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs());
                self.sample = Some(sample);
            }
            Err(failure) => {
                self.blocked_until = failure.retry.map(|delay| now + delay);
                self.next = self.blocked_until.or_else(|| Some(now + Duration::from_secs(30)));
                self.error = Some(failure.message);
            }
        }
    }
}

#[derive(Serialize)]
pub struct Row {
    provider: Provider,
    label: &'static str,
    configured: bool,
    busy: bool,
    status: &'static str,
    sample: Option<Sample>,
    observed: Option<u64>,
    error: Option<String>,
    health: Option<f64>,
}

#[derive(Serialize)]
pub struct Report {
    rows: Vec<Row>,
    preferences: Preferences,
}

struct Inner {
    entries: BTreeMap<Provider, Entry>,
    preferences: Preferences,
}

pub struct Quota {
    client: Client,
    location: PathBuf,
    namespace: String,
    can_save: bool,
    inner: Mutex<Inner>,
}

impl Quota {
    pub fn open(location: PathBuf, namespace: String, issues: &mut Vec<String>) -> Result<Self> {
        let mut can_save = true;
        let preferences = match std::fs::read(&location) {
            Ok(bytes) => serde_json::from_slice(&bytes).ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Preferences::default()),
            Err(_) => None,
        }.unwrap_or_else(|| {
            can_save = pack::preserve_bad(&location).is_ok();
            issues.push(format!("无法读取额度设置，暂用默认值。{}", if can_save { "原文件已备份" } else { "原文件保留，暂不能保存额度设置" }));
            Preferences::default()
        });
        let entries = Provider::ALL.into_iter().map(|provider| {
            let mut entry = Entry::default();
            match get_key(&namespace, provider) {
                Ok(value) => entry.configured = value.is_some(),
                Err(error) => entry.error = Some(error),
            }
            (provider, entry)
        }).collect();
        let client = Client::builder().https_only(true).redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(9)).connect_timeout(Duration::from_secs(5))
            .build().map_err(|_| "无法初始化额度网络客户端")?;
        Ok(Self { client, location, namespace, can_save, inner: Mutex::new(Inner { entries, preferences }) })
    }

    pub fn configure(&self, preferences: Preferences) -> Result<()> {
        for (provider, values) in &preferences.references {
            if *provider == Provider::OpenRouter || values.len() > 4 || values.iter().any(|(currency, value)| {
                currency.len() != 3 || !currency.bytes().all(|c| c.is_ascii_uppercase()) ||
                    !value.is_finite() || *value <= 0.0 || *value > 1e12
            }) {
                return Err("请填写大于 0 的有效参考额度和三字母币种".into());
            }
        }
        let mut inner = self.inner.lock().map_err(|_| "额度状态不可用")?;
        if !self.can_save { return Err("请先备份无法读取的额度设置".into()); }
        let bytes = serde_json::to_vec(&preferences).map_err(|_| "额度设置格式无效")?;
        pack::save_atomic(&self.location, &bytes)?;
        inner.preferences = preferences;
        Ok(())
    }

    pub fn report(&self) -> Result<Report> {
        let inner = self.inner.lock().map_err(|_| "额度状态不可用")?;
        let rows = inner.entries.iter().map(|(&provider, entry)| Row {
            provider, label: provider.label(), configured: entry.configured, busy: entry.busy,
            status: if entry.sample.is_none() { "unknown" } else if entry.error.is_some() { "stale" } else { "fresh" },
            sample: entry.sample.clone(), observed: entry.observed, error: entry.error.clone(),
            health: health(provider, entry, &inner.preferences),
        }).collect();
        Ok(Report { rows, preferences: inner.preferences.clone() })
    }

    pub fn connected(&self) -> Result<std::collections::BTreeSet<Provider>> {
        let inner = self.inner.lock().map_err(|_| "额度状态不可用")?;
        Ok(inner.entries.iter().filter_map(|(&id, entry)| entry.configured.then_some(id)).collect())
    }

    pub fn balance_text(&self, bound: Option<Provider>) -> Option<(String, String, bool)> {
        let inner = self.inner.lock().ok()?;
        let provider = bound.or_else(|| inner.preferences.primary.filter(|id| inner.entries[id].configured))
            .or_else(|| inner.entries.iter().find(|(_, entry)| entry.configured).map(|(id, _)| *id))?;
        let entry = &inner.entries[&provider];
        let values = entry.sample.as_ref().map(|sample| sample.balances.iter().filter_map(|balance| {
            if let Some(left) = balance.available {
                Some(format!("{left:.2} {}", balance.currency))
            } else {
                balance.used.map(|used| format!("已用 {used:.2} {}", balance.currency))
            }
        }).collect::<Vec<_>>().join(" / ")).filter(|text| !text.is_empty());
        Some((provider.label().to_owned(), values.unwrap_or_else(|| {
            if entry.configured { "暂无额度数据".into() } else { "未连接".into() }
        }), entry.sample.is_some() && entry.error.is_some()))
    }

    pub fn mood(&self, bound: Option<Provider>) -> (Option<Pose>, Option<String>) {
        let Ok(inner) = self.inner.lock() else { return (None, None); };
        let primary = bound.or_else(|| inner.preferences.primary.filter(|provider| inner.entries[provider].configured))
            .or_else(|| inner.entries.iter().find(|(_, entry)| entry.configured).map(|(provider, _)| *provider));
        let Some(provider) = primary else { return (None, None); };
        let entry = &inner.entries[&provider];
        if !entry.configured || entry.error.is_some() { return (None, None); }
        let depleted = entry.sample.as_ref().is_some_and(|sample| sample.depleted);
        let pose = if depleted { Some(Pose::Starving) }
            else { entry.increase.filter(|at| at.elapsed() <= Duration::from_secs(30)).map(|_| Pose::Happy) };
        let alert = (depleted || health(provider, entry, &inner.preferences).is_some_and(|n| n < 0.20))
            .then(|| format!("{} 额度告急", provider.label()));
        (pose, alert)
    }

    pub async fn refresh(&self, provider: Provider, manual: bool) -> Result<bool> {
        {
            let mut inner = self.inner.lock().map_err(|_| "额度状态不可用")?;
            let entry = inner.entries.get_mut(&provider).unwrap();
            if !entry.configured || !entry.reserve(Instant::now(), manual) { return Ok(false); }
        }
        let result = match get_key(&self.namespace, provider) {
            Ok(Some(key)) => query(&self.client, provider, &key).await,
            Ok(None) => Err("本机找不到对应的 Windows 凭据".into()),
            Err(message) => Err(RequestError { message, retry: None }),
        };
        let mut inner = self.inner.lock().map_err(|_| "额度状态不可用")?;
        inner.entries.get_mut(&provider).unwrap().finish(result, false);
        Ok(true)
    }

    pub async fn connect(&self, provider: Provider, key: String) -> Result<()> {
        let key = normalized_key(key)?;
        {
            let mut inner = self.inner.lock().map_err(|_| "额度状态不可用")?;
            if !inner.entries.get_mut(&provider).unwrap().reserve(Instant::now(), true) {
                return Err("此厂商正在查询或处于限流等待，请稍后重试".into());
            }
        }
        let result = query(&self.client, provider, &key).await;
        let mut inner = self.inner.lock().map_err(|_| "额度状态不可用")?;
        let entry = inner.entries.get_mut(&provider).unwrap();
        match result {
            Ok(sample) => {
                if let Err(error) = write_key(&self.namespace, provider, &key) {
                    entry.busy = false;
                    return Err(error);
                }
                entry.configured = true;
                entry.finish(Ok(sample), true);
                Ok(())
            }
            Err(error) => {
                let message = error.message.clone();
                // A rejected replacement must not invalidate a working cached key.
                if entry.configured {
                    entry.busy = false;
                    entry.blocked_until = error.retry.map(|delay| Instant::now() + delay);
                } else {
                    entry.finish(Err(error), false);
                }
                Err(message)
            }
        }
    }

    pub fn disconnect(&self, provider: Provider) -> Result<()> {
        let mut inner = self.inner.lock().map_err(|_| "额度状态不可用")?;
        let entry = inner.entries.get_mut(&provider).unwrap();
        if entry.busy { return Err("此厂商正在查询，请稍后断开".into()); }
        erase_key(&self.namespace, provider)?;
        entry.configured = false;
        entry.sample = None;
        entry.observed = None;
        entry.error = None;
        entry.increase = None;
        Ok(())
    }
}

#[test]
fn only_the_effective_provider_drives_the_pet() {
    let dir = tempfile::tempdir().unwrap();
    let quota = Quota::open(dir.path().join("quota.json"), "org.sharepet.quota-unit".into(), &mut Vec::new()).unwrap();
    {
        let mut state = quota.inner.lock().unwrap();
        state.preferences.primary = Some(Provider::DeepSeek);
        for (provider, depleted) in [(Provider::DeepSeek, false), (Provider::KimiCn, true)] {
            let entry = state.entries.get_mut(&provider).unwrap();
            entry.configured = true;
            entry.error = None;
            entry.sample = Some(Sample { balances: vec![], available: Some(!depleted), depleted });
        }
    }
    assert_eq!(quota.mood(None), (None, None));
    let (pose, alert) = quota.mood(Some(Provider::KimiCn));
    assert_eq!(pose, Some(Pose::Starving));
    assert!(alert.is_some());
}

fn health(provider: Provider, entry: &Entry, preferences: &Preferences) -> Option<f64> {
    if entry.error.is_some() { return None; }
    entry.sample.as_ref()?.balances.iter().filter_map(|balance| {
        let reference = balance.limit.or_else(|| preferences.references.get(&provider)?.get(&balance.currency).copied())?;
        if reference <= 0.0 { return None; }
        Some((balance.available? / reference).clamp(0.0, 1.0))
    }).reduce(f64::min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn providers_distinguish_unknown_zero_and_mixed_currency() {
        let open = parse(Provider::OpenRouter, json!({"data":{"limit":null,"limit_remaining":null,"usage":1.4}})).unwrap();
        assert!(!open.depleted);
        assert!(open.balances[0].available.is_none());
        let zero = parse(Provider::OpenRouter, json!({"data":{"limit":0,"limit_remaining":0,"usage":0}})).unwrap();
        assert!(zero.depleted);
        assert!(parse(Provider::OpenRouter, json!({"data":{"usage":0,"is_management_key":true}})).is_err());
        let kimi = parse(Provider::KimiCn, json!({"data":{"available_balance":"-0.1"}})).unwrap();
        assert!(kimi.depleted);
        let deep = parse(Provider::DeepSeek, json!({"is_available":true,"balance_infos":[
            {"currency":"CNY","total_balance":"0"},{"currency":"USD","total_balance":"1.25"}
        ]})).unwrap();
        assert!(!deep.depleted);
        assert_eq!(deep.balances.len(), 2);
    }

    #[test]
    fn refresh_is_coalesced_with_minimum_spacing_and_backoff() {
        let now = Instant::now();
        let mut entry = Entry::default();
        assert!(entry.reserve(now, true));
        assert!(!entry.reserve(now + Duration::from_secs(20), true));
        entry.busy = false;
        assert!(!entry.reserve(now + Duration::from_secs(9), true));
        entry.blocked_until = Some(now + Duration::from_secs(30));
        assert!(!entry.reserve(now + Duration::from_secs(29), true));
        assert!(entry.reserve(now + Duration::from_secs(30), true));
    }

    #[test]
    fn pasted_key_trims_only_outer_whitespace_and_pair() {
        assert_eq!(normalized_key(" 'sk-testkey-123' ".into()).unwrap().as_str(), "sk-testkey-123");
        assert!(normalized_key("sk-one-key\nsk-other-key".into()).is_err());
    }

    #[test]
    fn failure_keeps_latest_success_but_excludes_it_from_health() {
        let sample = parse(Provider::OpenRouter, json!({"data":{"limit":10,"limit_remaining":1,"usage":9}})).unwrap();
        let mut entry = Entry::default();
        entry.finish(Ok(sample.clone()), true);
        let observed = entry.observed;
        assert_eq!(health(Provider::OpenRouter, &entry, &Preferences::default()), Some(0.1));
        entry.finish(Err("无法连接厂商".into()), false);
        assert_eq!(entry.sample, Some(sample));
        assert_eq!(entry.observed, observed);
        assert_eq!(health(Provider::OpenRouter, &entry, &Preferences::default()), None);
    }

    #[test]
    fn retry_after_honors_delta_seconds_and_absolute_date() {
        let now = UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        let date = httpdate::fmt_http_date(now + Duration::from_secs(120_000));
        assert_eq!(retry_delay(Some(&date), now).as_secs(), 120_000);
        assert_eq!(retry_delay(Some(" 120 "), now).as_secs(), 120);
        assert_eq!(retry_delay(Some("1"), now), REQUEST_GAP);
        assert_eq!(retry_delay(Some("invalid"), now).as_secs(), 60);
    }

    #[tokio::test]
    async fn handles_http_errors_and_recovers_without_real_keys() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        async fn respond(client: &Client, status: &str, headers: &str, body: &str) -> std::result::Result<Sample, RequestError> {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let endpoint = format!("http://{}", listener.local_addr().unwrap());
            let response = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n{headers}\r\n{body}", body.len());
            listener.set_nonblocking(true).unwrap();
            let server = std::thread::spawn(move || {
                let deadline = Instant::now() + Duration::from_secs(5);
                let mut stream = loop {
                    match listener.accept() {
                        Ok((stream, _)) => break stream,
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(e) => panic!("fixture could not accept the loopback request: {e}"),
                    }
                };
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut request = Vec::new();
                let mut chunk = [0_u8; 512];
                while !request.ends_with(b"\r\n\r\n") {
                    let count = stream.read(&mut chunk).unwrap();
                    assert!(count > 0 && request.len() < 4096);
                    request.extend_from_slice(&chunk[..count]);
                }
                stream.write_all(response.as_bytes()).unwrap();
            });
            let result = query_at(client, Provider::KimiCn, &endpoint, "fixture-key").await;
            server.join().unwrap();
            result
        }

        let client = Client::builder().no_proxy().timeout(Duration::from_secs(3)).build().unwrap();
        let mut cache = Entry::default();
        let unreachable = TcpListener::bind("127.0.0.1:0").unwrap();
        let offline = format!("http://{}", unreachable.local_addr().unwrap());
        drop(unreachable);
        cache.finish(query_at(&client, Provider::KimiCn, &offline, "fixture-key").await, false);
        assert!(cache.sample.is_none() && cache.error.is_some());

        let denied = respond(&client, "401 Unauthorized", "", "private upstream details").await.err().unwrap();
        assert!(denied.message.contains("拒绝") && !denied.message.contains("upstream"));
        let limited = respond(&client, "429 Too Many Requests", "Retry-After: 180\r\n", "").await.err().unwrap();
        assert_eq!(limited.retry, Some(Duration::from_secs(180)));
        cache.finish(respond(&client, "200 OK", "", r#"{"data":{"available_balance":1}}"#).await, false);
        assert!(cache.sample.is_some() && cache.error.is_none());
        let observed = cache.observed;
        cache.finish(query_at(&client, Provider::KimiCn, &offline, "fixture-key").await, false);
        assert!(cache.sample.is_some() && cache.error.is_some() && cache.observed == observed);
    }
}
