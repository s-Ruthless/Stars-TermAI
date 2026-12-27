//! 应用层配置备份交互：导出选项、选择目录、导入预览、合并/覆盖导入与结果提示。

use gpui::{Context, PathPromptOptions};

use crate::app::StarsTermAiApp;
use crate::backup::{self, ImportMode, PreparedBackup};

/// 配置备份弹窗状态。
#[derive(Clone)]
pub enum BackupDialogState {
    Export {
        include_secrets: bool,
    },
    Import {
        prepared: Box<PreparedBackup>,
        mode: ImportMode,
    },
    Notice {
        title: String,
        message: String,
        error: bool,
    },
}

impl StarsTermAiApp {
    /// 从系统设置的「配置备份」打开导出选项弹窗。
    pub fn open_backup_export_dialog(&mut self, cx: &mut Context<Self>) {
        self.settings_dropdown = None;
        self.backup_dialog = Some(BackupDialogState::Export {
            include_secrets: false,
        });
        cx.notify();
    }

    /// 从系统设置的「配置备份」打开导入文件选择框。
    pub fn pick_backup_import_file(&mut self, cx: &mut Context<Self>) {
        self.settings_dropdown = None;
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择 Stars TermAI 配置文件".into()),
        });
        cx.spawn(async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let result = backup::prepare_import(&path);
                let _ = this.update(cx, |app, cx| {
                    match result {
                        Ok(prepared) => {
                            app.backup_dialog = Some(BackupDialogState::Import {
                                prepared: Box::new(prepared),
                                mode: ImportMode::Merge,
                            });
                        }
                        Err(err) => {
                            app.backup_dialog = Some(BackupDialogState::Notice {
                                title: "导入配置失败".to_string(),
                                message: err,
                                error: true,
                            });
                        }
                    }
                    cx.notify();
                });
            }
            Ok(Err(err)) => {
                let _ = this.update(cx, |app, cx| {
                    app.backup_dialog = Some(BackupDialogState::Notice {
                        title: "导入配置失败".to_string(),
                        message: format!("打开文件选择框失败：{err}"),
                        error: true,
                    });
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }

    pub fn close_backup_dialog(&mut self, cx: &mut Context<Self>) {
        if self.backup_dialog.take().is_some() {
            cx.notify();
        }
    }

    pub fn toggle_backup_include_secrets(&mut self, cx: &mut Context<Self>) {
        if let Some(BackupDialogState::Export { include_secrets }) = &mut self.backup_dialog {
            *include_secrets = !*include_secrets;
            cx.notify();
        }
    }

    /// 选择导出目录后在后台生成并写入 JSON 备份文件，完成后给出结果提示。
    pub fn confirm_backup_export(&mut self, cx: &mut Context<Self>) {
        let Some(BackupDialogState::Export { include_secrets }) = self.backup_dialog.clone() else {
            return;
        };
        let groups = self.groups.clone();
        let ai = self.ai.clone();
        let settings = self.settings.clone();
        let workspace = self.saved_workspace.clone();
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择配置导出目录".into()),
        });
        cx.spawn(async move |this, cx| match rx.await {
            Ok(Ok(Some(paths))) => {
                let Some(dir) = paths.into_iter().next() else {
                    return;
                };
                let result = backup::build_export(
                    &groups,
                    &ai,
                    &settings,
                    workspace.as_ref(),
                    include_secrets,
                )
                .and_then(|content| backup::write_backup_file(&dir, &content));
                let _ = this.update(cx, |app, cx| {
                    match result {
                        Ok(path) => {
                            app.status = format!("配置已导出：{}", path.display());
                            app.backup_dialog = Some(BackupDialogState::Notice {
                                title: "导出完成".to_string(),
                                message: export_success_message(&path, include_secrets),
                                error: false,
                            });
                        }
                        Err(err) => {
                            app.status = format!("导出配置失败：{err}");
                            app.backup_dialog = Some(BackupDialogState::Notice {
                                title: "导出配置失败".to_string(),
                                message: err,
                                error: true,
                            });
                        }
                    }
                    cx.notify();
                });
            }
            Ok(Err(err)) => {
                let _ = this.update(cx, |app, cx| {
                    app.backup_dialog = Some(BackupDialogState::Notice {
                        title: "导出配置失败".to_string(),
                        message: format!("打开目录选择框失败：{err}"),
                        error: true,
                    });
                    cx.notify();
                });
            }
            _ => {}
        })
        .detach();
    }

    pub fn set_import_mode(&mut self, mode: ImportMode, cx: &mut Context<Self>) {
        if let Some(BackupDialogState::Import { mode: slot, .. }) = &mut self.backup_dialog
            && *slot != mode
        {
            *slot = mode;
            cx.notify();
        }
    }

    /// 对已预览的备份执行合并或覆盖导入：先自动备份当前配置，再写入新配置并立即刷新界面。
    pub fn confirm_backup_import(&mut self, cx: &mut Context<Self>) {
        let Some(BackupDialogState::Import { prepared, mode }) = self.backup_dialog.clone() else {
            return;
        };
        let pre_backup = match backup::backup_current_config_before_import() {
            Ok(path) => path,
            Err(err) => {
                self.backup_dialog = Some(BackupDialogState::Notice {
                    title: "导入配置失败".to_string(),
                    message: format!("{err}。为避免丢失现有配置，本次未执行导入。"),
                    error: true,
                });
                cx.notify();
                return;
            }
        };

        let mut next_id = self.next_id;
        let outcome = backup::apply_import_mode(
            &self.groups,
            &self.ai,
            &self.settings,
            &prepared.file,
            mode,
            &mut next_id,
        );
        self.next_id = next_id;
        let prev_settings = self.settings.clone();
        self.groups = outcome.groups;
        self.ai = outcome.ai;
        self.settings = outcome.settings;
        if mode == ImportMode::Overwrite {
            self.saved_workspace = outcome.workspace;
            self.collapsed_groups = self.settings.collapsed_groups.iter().cloned().collect();
            self.left_panel_w = self.settings.left_panel_width;
            self.data_panel_w = self.settings.right_panel_width;
        }
        self.prefill_ai_settings_inputs(cx);
        self.on_settings_changed(&prev_settings, cx);
        self.close_settings_dropdown(cx);
        // 不经过 persist()：restore_sessions 开启时 persist() 会用当前空会话覆盖刚导入的布局。
        self.flush_persist_sync();

        let mut lines = Vec::new();
        lines.push(match mode {
            ImportMode::Merge => format!(
                "合并导入完成：新增 {} 个分组、{} 台主机，更新 {} 台主机，其余现有配置保持不变。",
                outcome.added_groups, outcome.added_hosts, outcome.updated_hosts
            ),
            ImportMode::Overwrite => format!(
                "覆盖导入完成：已替换为 {} 个分组、{} 台主机，并应用 AI 配置与全部设置。",
                outcome.added_groups, outcome.added_hosts
            ),
        });
        if let Some(saved) = &pre_backup {
            lines.push(format!("导入前的配置已自动备份到：{}", saved.display()));
        }
        for w in &outcome.warnings {
            lines.push(format!("提示：{w}"));
        }
        self.status = format!(
            "{}：{} 个分组 / {} 台主机",
            match mode {
                ImportMode::Merge => "合并导入完成",
                ImportMode::Overwrite => "覆盖导入完成",
            },
            outcome.added_groups,
            outcome.added_hosts
        );
        self.backup_dialog = Some(BackupDialogState::Notice {
            title: match mode {
                ImportMode::Merge => "合并导入完成".to_string(),
                ImportMode::Overwrite => "覆盖导入完成".to_string(),
            },
            message: lines.join("\n"),
            error: false,
        });
        cx.notify();
    }
}

pub(crate) fn export_success_message(path: &std::path::Path, include_secrets: bool) -> String {
    let mut lines = vec![
        format!("配置文件已导出到：\n{}", path.display()),
        if include_secrets {
            "已包含本机 DPAPI 加密凭据：仅当前 Windows 用户在本机可解密，换用户或换机器后需要重新填写密码与 API Key。"
                .to_string()
        } else {
            "未包含密码与 API Key：文件可安全用于迁移主机、分组、设置，导入后请按需重新填写凭据。"
                .to_string()
        },
    ];
    lines.push("请妥善保管该文件，避免上传到公开仓库或发给不可信的人。".to_string());
    lines.join("\n\n")
}
