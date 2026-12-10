//! Tauri commands for appearance, notifications and the time zone
//! (Additions 0.12). Same rules as `commands.rs`: one `args` object each,
//! the work in [`ops`] so tests can call it without a window.

use posta_core::{EmailSettings, NotificationSettings, Posta, Theme, TimeZoneSetting};
use serde::Deserialize;
use tauri::{AppHandle, Manager, Runtime, State};

use crate::commands::{message, CmdResult, NoArgs};

#[derive(Debug, Clone, Default, Deserialize)]
pub struct SetTimeZoneArgs {
    /// An IANA name; `null` or blank follows the computer again.
    #[serde(default)]
    pub zone: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetThemeArgs {
    pub theme: Theme,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetInterfaceLanguageArgs {
    /// A language code from `src/i18n/languages.ts`, or "system".
    pub language: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetNotificationSettingsArgs {
    pub settings: NotificationSettings,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetEmailSettingsArgs {
    pub settings: EmailSettings,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TestEmailArgs {
    /// Settings being edited; `null` tests the saved ones.
    #[serde(default)]
    pub settings: Option<EmailSettings>,
}

/// The command bodies, callable from tests.
pub mod ops {
    use super::*;

    pub fn time_zone(p: &Posta) -> CmdResult<TimeZoneSetting> {
        p.time_zone().map_err(message)
    }

    pub fn set_time_zone(p: &Posta, a: SetTimeZoneArgs) -> CmdResult<TimeZoneSetting> {
        p.set_time_zone(a.zone.as_deref()).map_err(message)
    }

    pub fn time_zones() -> Vec<&'static str> {
        posta_core::zone::zone_names()
    }

    pub fn theme(p: &Posta) -> CmdResult<Theme> {
        p.theme().map_err(message)
    }

    pub fn set_theme(p: &Posta, a: SetThemeArgs) -> CmdResult<Theme> {
        p.set_theme(a.theme).map_err(message)
    }

    pub fn notification_settings(p: &Posta) -> CmdResult<NotificationSettings> {
        p.notification_settings().map_err(message)
    }

    pub fn set_notification_settings(
        p: &Posta,
        a: SetNotificationSettingsArgs,
    ) -> CmdResult<NotificationSettings> {
        p.set_notification_settings(a.settings).map_err(message)
    }

    pub fn email_settings(p: &Posta) -> CmdResult<Option<EmailSettings>> {
        p.email_settings().map_err(message)
    }

    pub fn set_email_settings(p: &Posta, a: SetEmailSettingsArgs) -> CmdResult<EmailSettings> {
        p.set_email_settings(a.settings).map_err(message)
    }

    pub fn clear_email_settings(p: &Posta) -> CmdResult<()> {
        p.clear_email_settings().map_err(message)
    }

    pub async fn send_test_email(p: &Posta, a: TestEmailArgs) -> CmdResult<String> {
        p.send_test_email(a.settings).await.map_err(message)
    }
}

/// Window colours for a theme, so the window does not flash white before
/// the page paints in dark mode. `System` leaves it to the computer.
pub fn apply_theme<R: Runtime>(app: &AppHandle<R>, theme: Theme) {
    let Some(w) = app.get_webview_window("main") else {
        return;
    };
    let (native, bg) = match theme {
        Theme::System => (None, None),
        Theme::Light => (
            Some(tauri::Theme::Light),
            Some(tauri::window::Color(255, 255, 255, 255)),
        ),
        Theme::Dark => (
            Some(tauri::Theme::Dark),
            Some(tauri::window::Color(25, 25, 24, 255)),
        ),
    };
    let _ = w.set_theme(native);
    if bg.is_some() {
        let _ = w.set_background_color(bg);
    }
}

#[tauri::command]
pub async fn time_zone(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<TimeZoneSetting> {
    let _ = args;
    ops::time_zone(&posta)
}

#[tauri::command]
pub async fn set_time_zone(
    posta: State<'_, Posta>,
    args: SetTimeZoneArgs,
) -> CmdResult<TimeZoneSetting> {
    ops::set_time_zone(&posta, args)
}

#[tauri::command]
pub async fn time_zones(args: NoArgs) -> CmdResult<Vec<&'static str>> {
    let _ = args;
    Ok(ops::time_zones())
}

#[tauri::command]
pub async fn theme(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<Theme> {
    let _ = args;
    ops::theme(&posta)
}

#[tauri::command]
pub async fn set_theme<R: Runtime>(
    app: AppHandle<R>,
    posta: State<'_, Posta>,
    args: SetThemeArgs,
) -> CmdResult<Theme> {
    let t = ops::set_theme(&posta, args)?;
    apply_theme(&app, t);
    crate::workspace_commands::share_theme(&app, t);
    Ok(t)
}

/// Keeps the interface language the page chose where Rust can read it at the
/// next start (the data folder), and translates the tray menu now. Returns
/// the language in use ("system" resolved).
#[tauri::command]
pub async fn set_interface_language<R: Runtime>(
    app: AppHandle<R>,
    args: SetInterfaceLanguageArgs,
) -> CmdResult<String> {
    let root = posta_core::Workspaces::from_env().root().to_path_buf();
    let code = crate::lang::save_choice(&root, &args.language).map_err(|e| {
        message(posta_core::Error::Invalid(format!(
            "Could not save the interface language: {e}"
        )))
    })?;
    crate::retranslate_tray(&app);
    Ok(code.to_string())
}

#[tauri::command]
pub async fn notification_settings(
    posta: State<'_, Posta>,
    args: NoArgs,
) -> CmdResult<NotificationSettings> {
    let _ = args;
    ops::notification_settings(&posta)
}

#[tauri::command]
pub async fn set_notification_settings(
    posta: State<'_, Posta>,
    args: SetNotificationSettingsArgs,
) -> CmdResult<NotificationSettings> {
    ops::set_notification_settings(&posta, args)
}

/// Shows one sample notification, so the computer asks for permission
/// right after the person turns notifications on (macOS asks at the first
/// one) and they see what one looks like.
#[tauri::command]
pub async fn send_test_notification<R: Runtime>(app: AppHandle<R>, args: NoArgs) -> CmdResult<()> {
    use tauri_plugin_notification::NotificationExt;
    let _ = args;
    app.notification()
        .builder()
        .title(crate::lang::t("notifications.test.title", &[]))
        .body(crate::lang::t("notifications.test.body", &[]))
        .show()
        .map_err(|e| crate::commands::CmdError {
            code: "notification".into(),
            message: format!("Could not show a notification: {e}"),
            coded: None,
        })
}

#[tauri::command]
pub async fn email_settings(
    posta: State<'_, Posta>,
    args: NoArgs,
) -> CmdResult<Option<EmailSettings>> {
    let _ = args;
    ops::email_settings(&posta)
}

#[tauri::command]
pub async fn set_email_settings(
    posta: State<'_, Posta>,
    args: SetEmailSettingsArgs,
) -> CmdResult<EmailSettings> {
    ops::set_email_settings(&posta, args)
}

#[tauri::command]
pub async fn clear_email_settings(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<()> {
    let _ = args;
    ops::clear_email_settings(&posta)
}

#[tauri::command]
pub async fn send_test_email(posta: State<'_, Posta>, args: TestEmailArgs) -> CmdResult<String> {
    ops::send_test_email(&posta, args).await
}
