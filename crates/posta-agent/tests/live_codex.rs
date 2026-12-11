//! A real turn with the Codex signed in on this computer. Not run by
//! default: `cargo test -p posta-agent --test live_codex -- --ignored --nocapture`.

use std::sync::Arc;

use posta_agent::{Agent, ImportRules, Item, PostaServer};
use posta_core::providers::mock::MockProvider;
use posta_core::{
    AiProvider, AiSettingsInput, FileSecretStore, Posta, PostaOptions, ProviderRegistry,
    SchedulerConfig,
};
use serde_json::json;

#[tokio::test]
#[ignore = "runs the real Codex"]
async fn codex_proposes_a_scheduled_post() {
    let dir = tempfile::tempdir().unwrap();
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(MockProvider::new()));
    let posta = Posta::open_with(
        dir.path(),
        PostaOptions {
            clock: Arc::new(posta_core::SystemClock),
            secrets: Box::new(FileSecretStore::new(dir.path().join("secrets.json"))),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap();
    let mut f = posta_core::Fields::new();
    f.insert("name".into(), json!("Shop"));
    posta.add_channel("mock", f).await.unwrap();
    posta
        .set_ai_settings(AiSettingsInput {
            provider: AiProvider::Codex,
            ..Default::default()
        })
        .await
        .unwrap();

    let agent = Agent::start(PostaServer::new(posta.clone(), ImportRules::default()))
        .await
        .unwrap();
    let zone = posta.zone();
    let now = chrono::Utc::now().with_timezone(&zone);
    let context = format!(
        "NOW\n{} ({}), time zone {}.",
        now.format("%A %-d %B %Y, %H:%M"),
        now.format("%Y-%m-%dT%H:%M:%S%:z"),
        zone.name()
    );
    let later = (now + chrono::Duration::hours(2))
        .format("%-I%P")
        .to_string();
    let history = vec![Item::User {
        text: format!(
            "Write this and schedule it on Shop later today at {later}: This portfolio is awesome https://pafolios.com/pablo-martinez-diaz"
        ),
    }];
    let new = agent
        .turn(&posta, &history, &context, &|p| {
            eprintln!("progress: {}", serde_json::to_string(&p).unwrap())
        })
        .await
        .unwrap();
    for it in &new {
        eprintln!("ITEM {}", serde_json::to_string(it).unwrap());
    }
    assert!(
        new.iter()
            .any(|i| matches!(i, Item::Proposal { name, .. } if name == "create_post")),
        "{new:#?}"
    );
}
