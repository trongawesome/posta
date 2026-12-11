//! Tauri commands for the relay: "Publish while your computer is off"
//! (additions 0.19). Same rules as `commands.rs`: one `args` object each,
//! the work in [`ops`]. The Cloudflare token goes from the form to the core,
//! which keeps it in the OS keychain; no command returns it.

use posta_core::relay::{RelayCheck, RelayForget, RelayStatus, SetupGuide};
use posta_core::{Posta, SendFrom};
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::commands::{message, CmdResult, IdArgs, NoArgs};

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayConnectArgs {
    pub token: String,
    /// Which account, when the token can use several.
    #[serde(default)]
    pub account_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RelayAutoArgs {
    pub on: bool,
}

/// Where a saved post is sent from, and why when it is not the relay.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelayRoute {
    pub send_from: SendFrom,
    pub reason: Option<String>,
}

/// The command bodies, callable from tests.
pub mod ops {
    use super::*;

    pub async fn relay_status(p: &Posta) -> CmdResult<RelayStatus> {
        p.relay_status().await.map_err(message)
    }

    pub fn relay_setup_guide() -> SetupGuide {
        posta_core::relay::setup_guide()
    }

    pub async fn relay_connect(p: &Posta, a: RelayConnectArgs) -> CmdResult<RelayStatus> {
        p.relay_connect(&a.token, a.account_id.as_deref())
            .await
            .map_err(message)
    }

    pub async fn relay_update(p: &Posta) -> CmdResult<RelayStatus> {
        p.relay_update().await.map_err(message)
    }

    pub async fn relay_check(p: &Posta) -> CmdResult<RelayCheck> {
        p.relay_check().await.map_err(message)
    }

    pub async fn relay_remove(p: &Posta) -> CmdResult<()> {
        p.relay_remove().await.map_err(message)
    }

    pub async fn relay_forget(p: &Posta) -> CmdResult<RelayForget> {
        p.relay_forget().await.map_err(message)
    }

    pub async fn set_relay_auto(p: &Posta, a: RelayAutoArgs) -> CmdResult<()> {
        p.set_relay_auto(a.on).await.map_err(message)
    }

    pub async fn relay_route(p: &Posta, a: IdArgs) -> CmdResult<RelayRoute> {
        let (send_from, reason) = p.relay_route(&a.id).await.map_err(message)?;
        Ok(RelayRoute { send_from, reason })
    }
}

#[tauri::command]
pub async fn relay_status(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<RelayStatus> {
    let _ = args;
    ops::relay_status(&posta).await
}

#[tauri::command]
pub async fn relay_setup_guide(args: NoArgs) -> CmdResult<SetupGuide> {
    let _ = args;
    Ok(ops::relay_setup_guide())
}

#[tauri::command]
pub async fn relay_connect(
    posta: State<'_, Posta>,
    args: RelayConnectArgs,
) -> CmdResult<RelayStatus> {
    ops::relay_connect(&posta, args).await
}

#[tauri::command]
pub async fn relay_update(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<RelayStatus> {
    let _ = args;
    ops::relay_update(&posta).await
}

#[tauri::command]
pub async fn relay_check(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<RelayCheck> {
    let _ = args;
    ops::relay_check(&posta).await
}

#[tauri::command]
pub async fn relay_remove(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<()> {
    let _ = args;
    ops::relay_remove(&posta).await
}

/// "Forget this relay": the app asks first (Settings → Computer off).
#[tauri::command]
pub async fn relay_forget(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<RelayForget> {
    let _ = args;
    ops::relay_forget(&posta).await
}

#[tauri::command]
pub async fn set_relay_auto(posta: State<'_, Posta>, args: RelayAutoArgs) -> CmdResult<()> {
    ops::set_relay_auto(&posta, args).await
}

#[tauri::command]
pub async fn relay_route(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<RelayRoute> {
    ops::relay_route(&posta, args).await
}
