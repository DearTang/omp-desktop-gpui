//! 配额快照仓库：后台轮询 `quota-sources.json` 里的启用源，供悬浮球与面板展示。
//!
//! 轮询统一 30 秒（Tauri 的失败退避 5 分钟不搬）；首次打开悬浮球时立即查询一次。
//! 所有网络请求都在后台线程执行，UI 线程只读快照。

use std::time::Duration;

use my_gpui_kit::Context;
use omp_core::host::AppDirs;
use omp_core::quota::{self, QuotaSnapshot, QuotaSource};

/// 配额刷新间隔。
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(30);

pub struct QuotaStore {
    dirs: AppDirs,
    sources: Vec<QuotaSource>,
    snapshots: Vec<QuotaSnapshot>,
    loading: bool,
    started: bool,
    /// 启动代际：stop 后旧轮询循环醒来即退出，避免关闭悬浮球后继续每 30 秒发请求。
    epoch: u64,
    error: Option<String>,
}

impl QuotaStore {
    pub fn new(dirs: AppDirs) -> Self {
        Self {
            dirs,
            sources: Vec::new(),
            snapshots: Vec::new(),
            loading: false,
            started: false,
            epoch: 0,
            error: None,
        }
    }

    /// 启动轮询（幂等）：立即刷新一次，之后每 30 秒刷新。
    pub fn start(&mut self, cx: &mut Context<Self>) {
        if self.started {
            return;
        }
        self.started = true;
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        self.refresh(cx);
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(REFRESH_INTERVAL).await;
            let keep = this.update(cx, |store, cx| {
                if store.started && store.epoch == epoch {
                    store.refresh(cx);
                    true
                } else {
                    false
                }
            });
            if !keep.unwrap_or(false) {
                break;
            }
        })
        .detach();
    }

    /// 停止后台轮询（关闭悬浮球时调用）。
    pub fn stop(&mut self) {
        self.started = false;
        self.epoch = self.epoch.wrapping_add(1);
    }

    /// 重新读取配额源并在后台刷新全部启用源；进行中时忽略重复触发。
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.loading {
            return;
        }
        let sources = match quota::load_sources(&self.dirs) {
            Ok(sources) => sources,
            Err(error) => {
                self.error = Some(error);
                self.sources.clear();
                self.snapshots.clear();
                cx.notify();
                return;
            }
        };
        // 配置里已禁用或删除的源立即从旧快照剔除，避免面板展示过期条目。
        self.snapshots.retain(|snapshot| {
            sources.iter().any(|source| {
                source.enabled && source.provider_id == snapshot.provider_id
            })
        });
        self.sources = sources;
        self.error = None;
        self.loading = true;
        cx.notify();
        let dirs = self.dirs.clone();
        cx.spawn(async move |this, cx| {
            let snapshots = cx
                .background_executor()
                .spawn(async move { quota::refresh_all(&dirs) })
                .await;
            let _ = this.update(cx, |store, cx| {
                store.loading = false;
                store.snapshots = snapshots;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// 启用且配置了 provider_id 的配额源。
    pub fn enabled_sources(&self) -> Vec<&QuotaSource> {
        self.sources
            .iter()
            .filter(|source| source.enabled && !source.provider_id.trim().is_empty())
            .collect()
    }

    /// 按主供应商优先排序的当前快照：主供应商匹配 `default_model` 的 provider 前缀，
    /// 否则取配置顺序第一个启用源。
    pub fn ordered_snapshots(&self, default_model: &str) -> Vec<&QuotaSnapshot> {
        let enabled = self.enabled_sources();
        let primary = primary_provider_id(&enabled, default_model);
        let mut ordered: Vec<&QuotaSnapshot> = Vec::new();
        if let Some(primary) = primary.as_deref() {
            if let Some(snapshot) = self
                .snapshots
                .iter()
                .find(|snapshot| snapshot.provider_id == primary)
            {
                ordered.push(snapshot);
            }
        }
        for source in enabled {
            if Some(source.provider_id.as_str()) == primary.as_deref() {
                continue;
            }
            if let Some(snapshot) = self
                .snapshots
                .iter()
                .find(|snapshot| snapshot.provider_id == source.provider_id)
            {
                ordered.push(snapshot);
            }
        }
        ordered
    }
}

/// 主供应商：优先 `default_model`（`provider/model`）的 provider 前缀，其次启用源顺序第一个。
pub fn primary_provider_id(sources: &[&QuotaSource], default_model: &str) -> Option<String> {
    let default_model = default_model.trim();
    if !default_model.is_empty() {
        let provider = default_model
            .split_once('/')
            .map(|(provider, _)| provider)
            .unwrap_or(default_model)
            .trim();
        if !provider.is_empty()
            && sources
                .iter()
                .any(|source| source.provider_id.trim() == provider)
        {
            return Some(provider.to_string());
        }
    }
    sources
        .iter()
        .map(|source| source.provider_id.trim())
        .find(|id| !id.is_empty())
        .map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(id: &str, enabled: bool) -> QuotaSource {
        QuotaSource {
            provider_id: id.into(),
            enabled,
            ..Default::default()
        }
    }

    fn snapshot(id: &str) -> QuotaSnapshot {
        QuotaSnapshot::new(id, id)
    }

    #[test]
    fn primary_provider_prefers_default_model_provider_then_first_enabled() {
        let a = source("a", true);
        let b = source("b", true);
        let disabled = source("c", false);
        let empty = source("", true);
        let sources: Vec<&QuotaSource> = vec![&a, &b, &disabled, &empty];
        assert_eq!(primary_provider_id(&sources, "b/model-x").as_deref(), Some("b"));
        assert_eq!(primary_provider_id(&sources, "unknown/model").as_deref(), Some("a"));
        assert_eq!(primary_provider_id(&sources, "").as_deref(), Some("a"));
        assert_eq!(primary_provider_id(&[], "b/model").as_deref(), None);
    }

    #[test]
    fn ordered_snapshots_puts_primary_first_and_filters_disabled() {
        let mut store = QuotaStore::new(AppDirs::new(
            "quota-store-test",
            std::path::PathBuf::from("data"),
            std::path::PathBuf::from("config"),
            std::path::PathBuf::from("local"),
            None,
        ));
        store.sources = vec![source("a", true), source("b", true), source("c", false)];
        store.snapshots = vec![snapshot("c"), snapshot("b"), snapshot("a")];
        let ids: Vec<&str> = store
            .ordered_snapshots("b/model")
            .iter()
            .map(|snapshot| snapshot.provider_id.as_str())
            .collect();
        assert_eq!(ids, ["b", "a"]);
        let ids: Vec<&str> = store
            .ordered_snapshots("")
            .iter()
            .map(|snapshot| snapshot.provider_id.as_str())
            .collect();
        assert_eq!(ids, ["a", "b"]);
    }
}
