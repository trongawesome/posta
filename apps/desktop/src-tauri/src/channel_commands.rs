//! Tauri commands for organizing channels (posta-core 0.5): a local name and
//! picture, time slots and the next free slot, customer groups. Same rules
//! as `commands.rs`: one `args` object each, the work in [`ops`].

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use posta_core::{Channel, Customer, Posta};
use serde::Deserialize;
use tauri::State;

use crate::commands::{message, CmdResult, IdArgs, NoArgs};

#[derive(Debug, Clone, Deserialize)]
pub struct SetNameArgs {
    pub id: String,
    /// `null` or blank: the platform's name again.
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetPictureArgs {
    pub id: String,
    /// A picture file; `null`: the platform's picture again.
    #[serde(default)]
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetSlotsArgs {
    pub id: String,
    /// Minutes after local midnight; `null`: the defaults.
    #[serde(default)]
    pub slots: Option<Vec<u16>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NextSlotArgs {
    /// Empty: every channel that is on.
    #[serde(default)]
    pub channel_ids: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NameArgs {
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RenameCustomerArgs {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetCustomerArgs {
    /// The channel.
    pub id: String,
    /// `null`: no group.
    #[serde(default)]
    pub customer_id: Option<String>,
}

/// The command bodies, callable from tests.
pub mod ops {
    use super::*;

    pub async fn set_channel_name(p: &Posta, a: SetNameArgs) -> CmdResult<Channel> {
        p.set_channel_name(&a.id, a.name.as_deref())
            .await
            .map_err(message)
    }

    pub async fn set_channel_picture(p: &Posta, a: SetPictureArgs) -> CmdResult<Channel> {
        p.set_channel_picture(&a.id, a.path.as_deref())
            .await
            .map_err(message)
    }

    pub async fn set_time_slots(p: &Posta, a: SetSlotsArgs) -> CmdResult<Channel> {
        p.set_time_slots(&a.id, a.slots).await.map_err(message)
    }

    pub async fn next_free_slot(p: &Posta, a: NextSlotArgs) -> CmdResult<DateTime<Utc>> {
        p.next_free_slot(&a.channel_ids).await.map_err(message)
    }

    pub async fn customers(p: &Posta) -> CmdResult<Vec<Customer>> {
        p.customers().await.map_err(message)
    }

    pub async fn create_customer(p: &Posta, a: NameArgs) -> CmdResult<Customer> {
        p.create_customer(&a.name).await.map_err(message)
    }

    pub async fn rename_customer(p: &Posta, a: RenameCustomerArgs) -> CmdResult<Customer> {
        p.rename_customer(&a.id, &a.name).await.map_err(message)
    }

    pub async fn delete_customer(p: &Posta, a: IdArgs) -> CmdResult<()> {
        p.delete_customer(&a.id).await.map_err(message)
    }

    pub async fn set_channel_customer(p: &Posta, a: SetCustomerArgs) -> CmdResult<Channel> {
        p.set_channel_customer(&a.id, a.customer_id.as_deref())
            .await
            .map_err(message)
    }
}

#[tauri::command]
pub async fn set_channel_name(posta: State<'_, Posta>, args: SetNameArgs) -> CmdResult<Channel> {
    ops::set_channel_name(&posta, args).await
}

#[tauri::command]
pub async fn set_channel_picture(
    posta: State<'_, Posta>,
    args: SetPictureArgs,
) -> CmdResult<Channel> {
    ops::set_channel_picture(&posta, args).await
}

#[tauri::command]
pub async fn set_time_slots(posta: State<'_, Posta>, args: SetSlotsArgs) -> CmdResult<Channel> {
    ops::set_time_slots(&posta, args).await
}

#[tauri::command]
pub async fn next_free_slot(
    posta: State<'_, Posta>,
    args: NextSlotArgs,
) -> CmdResult<DateTime<Utc>> {
    ops::next_free_slot(&posta, args).await
}

#[tauri::command]
pub async fn customers(posta: State<'_, Posta>, args: NoArgs) -> CmdResult<Vec<Customer>> {
    let _ = args;
    ops::customers(&posta).await
}

#[tauri::command]
pub async fn create_customer(posta: State<'_, Posta>, args: NameArgs) -> CmdResult<Customer> {
    ops::create_customer(&posta, args).await
}

#[tauri::command]
pub async fn rename_customer(
    posta: State<'_, Posta>,
    args: RenameCustomerArgs,
) -> CmdResult<Customer> {
    ops::rename_customer(&posta, args).await
}

#[tauri::command]
pub async fn delete_customer(posta: State<'_, Posta>, args: IdArgs) -> CmdResult<()> {
    ops::delete_customer(&posta, args).await
}

#[tauri::command]
pub async fn set_channel_customer(
    posta: State<'_, Posta>,
    args: SetCustomerArgs,
) -> CmdResult<Channel> {
    ops::set_channel_customer(&posta, args).await
}
