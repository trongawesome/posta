//! The channel organization commands (rename, picture, time slots, next free
//! slot, customer groups) against a real `Posta` on a temp data dir.

use posta_desktop_lib::channel_commands::{
    ops, NameArgs, NextSlotArgs, RenameCustomerArgs, SetCustomerArgs, SetNameArgs, SetPictureArgs,
    SetSlotsArgs,
};
use posta_desktop_lib::commands::{ops as core_ops, AddChannelArgs, IdArgs};
use serde_json::json;

/// A 1x1 red PNG that decodes (checked CRCs and zlib stream).
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

#[tokio::test]
async fn channel_organization_commands() {
    std::env::set_var("POSTA_ENABLE_MOCK", "1");
    std::env::set_var("POSTA_SECRETS", "file");
    let dir = tempfile::tempdir().unwrap();
    let posta = posta_core::Posta::open(dir.path()).unwrap();
    let fields = json!({ "name": "Alice" }).as_object().unwrap().clone();
    let ch = core_ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields: fields.clone(),
        },
    )
    .await
    .unwrap();

    // The frontend's JSON shapes.
    let a: SetNameArgs = serde_json::from_value(json!({ "id": ch.id, "name": "Brand" })).unwrap();
    let r = ops::set_channel_name(&posta, a).await.unwrap();
    assert_eq!(
        (r.name.as_str(), r.platform_name.as_str()),
        ("Brand", "Alice")
    );
    let a: SetNameArgs = serde_json::from_value(json!({ "id": ch.id, "name": null })).unwrap();
    assert_eq!(
        ops::set_channel_name(&posta, a).await.unwrap().name,
        "Alice"
    );

    let png = dir.path().join("p.png");
    std::fs::write(&png, PNG).unwrap();
    let a: SetPictureArgs = serde_json::from_value(json!({ "id": ch.id, "path": png })).unwrap();
    let r = ops::set_channel_picture(&posta, a).await.unwrap();
    assert!(r.custom_picture);
    assert!(r.avatar_url.unwrap().starts_with("data:image/png;base64,"));
    let bad = dir.path().join("x.txt");
    std::fs::write(&bad, "x").unwrap();
    let a: SetPictureArgs = serde_json::from_value(json!({ "id": ch.id, "path": bad })).unwrap();
    let err = ops::set_channel_picture(&posta, a).await.unwrap_err();
    assert_eq!(err.code, "invalid");
    assert!(err.message.starts_with("The file x.txt"), "{}", err.message);

    let a: SetSlotsArgs =
        serde_json::from_value(json!({ "id": ch.id, "slots": [600, 540] })).unwrap();
    assert_eq!(
        ops::set_time_slots(&posta, a).await.unwrap().time_slots,
        [540, 600]
    );
    let a: NextSlotArgs = serde_json::from_value(json!({ "channelIds": [ch.id] })).unwrap();
    let at = ops::next_free_slot(&posta, a).await.unwrap();
    assert!(at > chrono::Utc::now());
    // An RFC 3339 UTC string for `new Date(...)`, on a whole minute.
    let s = serde_json::to_value(at).unwrap();
    assert!(s.as_str().unwrap().ends_with(":00Z"), "{s}");
    let a: NextSlotArgs = serde_json::from_value(json!({})).unwrap();
    ops::next_free_slot(&posta, a).await.unwrap();

    let g = ops::create_customer(
        &posta,
        NameArgs {
            name: "Acme".into(),
        },
    )
    .await
    .unwrap();
    let a: SetCustomerArgs =
        serde_json::from_value(json!({ "id": ch.id, "customerId": g.id })).unwrap();
    assert_eq!(
        ops::set_channel_customer(&posta, a)
            .await
            .unwrap()
            .customer_id,
        Some(g.id.clone())
    );
    let g2 = ops::rename_customer(
        &posta,
        RenameCustomerArgs {
            id: g.id.clone(),
            name: "Acme Co".into(),
        },
    )
    .await
    .unwrap();
    assert_eq!(g2.channel_count, 1);
    assert_eq!(ops::customers(&posta).await.unwrap().len(), 1);
    ops::delete_customer(&posta, IdArgs { id: g.id.clone() })
        .await
        .unwrap();
    let err = ops::delete_customer(&posta, IdArgs { id: g.id })
        .await
        .unwrap_err();
    assert_eq!(err.code, "not_found");
    assert!(
        err.message.starts_with("Could not find group"),
        "{}",
        err.message
    );
    let chans = core_ops::channels(&posta).await.unwrap();
    assert_eq!(chans[0].customer_id, None);
    assert_eq!(chans[0].time_slots, [540, 600]);
}
