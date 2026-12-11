//! The comment reply commands (0.22) against a real `Posta` on a temp data
//! dir, with the frontend's JSON shapes. The mock platform has no comment
//! replies, so saving a rule is refused; nothing is read or sent.

use posta_desktop_lib::commands::{ops as core_ops, AddChannelArgs, IdArgs};
use posta_desktop_lib::reply_commands::{
    ops, ReplyActivityArgs, ReplyRulesArgs, ReplyStatusArgs, SaveReplyRuleArgs,
};
use serde_json::json;

#[tokio::test]
async fn reply_commands() {
    std::env::set_var("POSTA_ENABLE_MOCK", "1");
    std::env::set_var("POSTA_SECRETS", "file");
    let dir = tempfile::tempdir().unwrap();
    let posta = posta_core::Posta::open(dir.path()).unwrap();
    let fields = json!({ "name": "Alice" }).as_object().unwrap().clone();
    let ch = core_ops::add_channel(
        &posta,
        AddChannelArgs {
            provider: "mock".into(),
            fields,
        },
    )
    .await
    .unwrap();

    let support = serde_json::to_value(ops::reply_support(&posta)).unwrap();
    let ids: Vec<&str> = support["platforms"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["provider"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&"instagram") && ids.contains(&"instagram-facebook"));
    assert_eq!(support["limits"]["perHour"], 20);
    assert_eq!(support["limits"]["checkEveryMinutes"], 5);

    let a: SaveReplyRuleArgs = serde_json::from_value(json!({ "rule": {
        "channelId": ch.id, "keywords": ["price"], "reply": "In our bio"
    }}))
    .unwrap();
    let e = ops::save_reply_rule(&posta, a).await.unwrap_err();
    assert!(
        e.message.contains("can't reply to comments"),
        "{}",
        e.message
    );

    let rules = ops::reply_rules(&posta, ReplyRulesArgs::default()).unwrap();
    assert!(rules.is_empty());
    let a: ReplyActivityArgs =
        serde_json::from_value(json!({ "query": { "channelId": ch.id, "openOnly": true } }))
            .unwrap();
    assert!(ops::reply_activity(&posta, a).unwrap().is_empty());
    let s = ops::reply_status(
        &posta,
        ReplyStatusArgs {
            channel_id: ch.id.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(s.state, "unsupported");
    let e = ops::remove_reply_rule(&posta, IdArgs { id: "nope".into() })
        .await
        .unwrap_err();
    assert!(e.message.contains("Could not find"), "{}", e.message);
    let r = ops::run_replies(&posta).await.unwrap();
    assert_eq!((r.checked, r.sent), (0, 0));
}
