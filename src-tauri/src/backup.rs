//! 本地备份：把全部连接与应用配置导出为单个 JSON 文件，并支持从该文件恢复。
//!
//! 导出范围：账号连接（含凭证）、应用设置、Git 同步配置、MCP 服务配置。
//! 用量快照与本地台账属于运行数据，不进入备份。

use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::models::{AppSettings, McpConfig, ProviderConfig, SyncConfig};
use crate::storage::AppStore;

const BACKUP_FORMAT: &str = "tokensonar-backup";
const BACKUP_VERSION: u32 = 1;

/// 备份文件内容。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupBundle {
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub exported_at: String,
    #[serde(default)]
    pub providers: Vec<ProviderConfig>,
    #[serde(default)]
    pub settings: Option<AppSettings>,
    /// 仓库地址为空时省略，避免导入时把本机同步配置清空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync: Option<SyncConfig>,
    /// 未启用且没有令牌时省略，避免导入时把本机 MCP 配置清空
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mcp: Option<McpConfig>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSummary {
    pub path: String,
    pub providers: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportSummary {
    /// 备份文件里的连接数
    pub providers: usize,
    /// 导入后本机的连接总数
    pub total: usize,
    pub settings: bool,
    pub sync: bool,
    pub mcp: bool,
    /// 备份里的界面语言（用于导入后立即切换）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
}

pub struct ImportOutcome {
    pub summary: ImportSummary,
    /// 导入的 MCP 配置，由调用方决定是否立即应用
    pub mcp_config: Option<McpConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImportMode {
    /// 保留本机已有连接，同 id 用备份覆盖，其余追加
    Merge,
    /// 清空本机连接，完全恢复备份内容
    Replace,
}

impl ImportMode {
    pub fn parse(raw: Option<&str>) -> Self {
        match raw.unwrap_or_default().trim().to_ascii_lowercase().as_str() {
            "replace" => ImportMode::Replace,
            _ => ImportMode::Merge,
        }
    }
}

pub fn default_file_name() -> String {
    format!(
        "TokenSonar-backup-{}.json",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    )
}

fn now_str() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

/// 写出备份文件；路径没有扩展名时自动补 `.json`。
pub fn export(store: &AppStore, path: &Path) -> Result<ExportSummary, String> {
    let providers = store.load_providers();
    let sync = store.load_sync_config();
    let mcp = store.load_mcp_config();

    let bundle = BackupBundle {
        app: "TokenSonar".to_string(),
        format: BACKUP_FORMAT.to_string(),
        version: BACKUP_VERSION,
        exported_at: now_str(),
        providers: providers.clone(),
        settings: Some(store.load_settings()),
        sync: if sync.repo_url.trim().is_empty() {
            None
        } else {
            Some(sync)
        },
        mcp: if !mcp.enabled && mcp.token.trim().is_empty() {
            None
        } else {
            Some(mcp)
        },
    };

    let content =
        serde_json::to_string_pretty(&bundle).map_err(|e| format!("序列化备份失败：{e}"))?;
    let path = if path.extension().is_none() {
        path.with_extension("json")
    } else {
        path.to_path_buf()
    };
    fs::write(&path, content).map_err(|e| format!("写入备份文件失败：{e}"))?;

    Ok(ExportSummary {
        path: path.to_string_lossy().to_string(),
        providers: providers.len(),
    })
}

/// 读取备份并写入本机；`mode` 只影响连接列表，设置 / 同步 / MCP 配置按备份恢复。
pub fn import(store: &AppStore, path: &Path, mode: ImportMode) -> Result<ImportOutcome, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("读取备份文件失败：{e}"))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("备份文件不是有效的 JSON：{e}"))?;

    // 兼容 Git 同步仓库里直接导出的 providers.json（顶层数组）
    let mut bundle = if value.is_array() {
        let providers: Vec<ProviderConfig> = serde_json::from_value(value)
            .map_err(|e| format!("无法解析连接列表：{e}"))?;
        BackupBundle {
            app: "TokenSonar".to_string(),
            format: BACKUP_FORMAT.to_string(),
            version: 0,
            exported_at: String::new(),
            providers,
            settings: None,
            sync: None,
            mcp: None,
        }
    } else {
        let bundle: BackupBundle =
            serde_json::from_value(value).map_err(|e| format!("无法解析备份文件：{e}"))?;
        if bundle.format != BACKUP_FORMAT && bundle.app != "TokenSonar" {
            return Err("该文件不是 TokenSonar 备份".to_string());
        }
        bundle
    };

    for p in &mut bundle.providers {
        if p.id.trim().is_empty() {
            p.id = format!("pv_{}", uuid::Uuid::new_v4().simple());
        }
        p.normalize();
    }

    let provider_count = bundle.providers.len();

    let total = match mode {
        ImportMode::Merge => {
            let mut all = store.load_providers();
            for provider in bundle.providers.drain(..) {
                match all.iter_mut().find(|p| p.id == provider.id) {
                    Some(existing) => *existing = provider,
                    None => all.push(provider),
                }
            }
            let total = all.len();
            store.save_providers(&all)?;
            total
        }
        ImportMode::Replace => {
            store.save_providers(&bundle.providers)?;
            provider_count
        }
    };

    let summary = ImportSummary {
        providers: provider_count,
        total,
        settings: bundle.settings.is_some(),
        sync: bundle.sync.is_some(),
        mcp: bundle.mcp.is_some(),
        language: bundle
            .settings
            .as_ref()
            .map(|s| s.language.clone())
            .filter(|s| !s.is_empty()),
    };

    if let Some(settings) = bundle.settings {
        store.save_settings(&settings)?;
    }
    if let Some(sync) = bundle.sync {
        store.save_sync_config(&sync)?;
    }
    if let Some(mcp) = bundle.mcp.as_ref() {
        store.save_mcp_config(mcp)?;
    }

    Ok(ImportOutcome {
        summary,
        mcp_config: bundle.mcp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    fn temp_store() -> (AppStore, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "tokensonar-backup-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();
        (AppStore::for_test(dir.clone()), dir)
    }

    fn sample() -> ProviderConfig {
        serde_json::from_value(json!({
            "id": "pv_1",
            "name": "Test",
            "kind": "deepseek",
            "token": "sk-test",
            "enabled": true
        }))
        .unwrap()
    }

    #[test]
    fn export_then_import_round_trip() {
        let (src, src_dir) = temp_store();
        src.save_providers(&[sample()]).unwrap();
        src.save_settings(&AppSettings::default()).unwrap();

        let file = src_dir.join("backup.json");
        let exported = export(&src, &file).unwrap();
        assert_eq!(exported.providers, 1);
        assert!(file.exists());

        let (dst, dst_dir) = temp_store();
        let outcome = import(&dst, &file, ImportMode::Merge).unwrap();
        assert_eq!(outcome.summary.providers, 1);
        assert_eq!(outcome.summary.total, 1);
        assert_eq!(dst.load_providers()[0].token.as_deref(), Some("sk-test"));

        let _ = fs::remove_dir_all(&src_dir);
        let _ = fs::remove_dir_all(&dst_dir);
    }

    #[test]
    fn replace_mode_removes_local_only_connections() {
        let (src, src_dir) = temp_store();
        src.save_providers(&[sample()]).unwrap();
        let file = src_dir.join("backup.json");
        export(&src, &file).unwrap();

        let (dst, dst_dir) = temp_store();
        let mut local = sample();
        local.id = "pv_local".into();
        dst.save_providers(&[local]).unwrap();

        let outcome = import(&dst, &file, ImportMode::Replace).unwrap();
        assert_eq!(outcome.summary.total, 1);
        let providers = dst.load_providers();
        assert_eq!(providers.len(), 1);
        assert_eq!(providers[0].id, "pv_1");

        let _ = fs::remove_dir_all(&src_dir);
        let _ = fs::remove_dir_all(&dst_dir);
    }
}