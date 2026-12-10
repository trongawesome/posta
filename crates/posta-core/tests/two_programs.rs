//! Two programs on one workspace (the app and `posta daemon`, say) doing
//! their periodic work at the same moment: sends, recurring posts, plugs,
//! feeds and edits, each `Posta` on its own thread with its own SQLite
//! connection. Nothing may fail with "database is locked", nothing is sent
//! twice and nothing is made twice. Repeated a few times; a second or two.

mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::Duration as D;
use common::{env, open_at, t0};
use posta_core::*;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, Request, Respond, ResponseTemplate};

const ROUNDS: usize = 12;
const DUE_POSTS: usize = 16;

/// A feed with one more item at every read.
struct GrowingFeed(AtomicUsize);

impl Respond for GrowingFeed {
    fn respond(&self, _: &Request) -> ResponseTemplate {
        let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        let items: String = (1..=n)
            .map(|i| {
                format!(
                    "<item><title>Item {i}</title><link>https://blog.example/{i}</link>\
                     <guid>g{i}</guid></item>"
                )
            })
            .collect();
        ResponseTemplate::new(200)
            .insert_header("content-type", "application/rss+xml")
            .set_body_string(format!(
                r#"<?xml version="1.0"?><rss version="2.0"><channel><title>Blog</title>{items}</channel></rss>"#
            ))
    }
}

/// One program's turns; every error is returned as text.
fn turns(p: Posta, who: &str, feed: &str, series: &str) -> Vec<String> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let mut errors = Vec::new();
        let mut note = |what: &str, r: Result<()>| {
            if let Err(e) = r {
                errors.push(format!("{who} {what}: {e}"));
            }
        };
        for i in 0..ROUNDS {
            note("tick", p.tick().await.map(drop));
            note("plugs", p.run_plugs_once().await.map(drop));
            note("feed", p.check_feed(feed).await.map(drop));
            note(
                "series",
                p.update_series(
                    series,
                    SeriesPatch {
                        tags: Some(vec![format!("{who}-{i}")]),
                        ..Default::default()
                    },
                )
                .await
                .map(drop),
            );
            note(
                "tag",
                p.save_tag(TagInput {
                    id: None,
                    name: format!("{who} {i}"),
                    color: None,
                })
                .await
                .map(drop),
            );
        }
        errors
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_programs_doing_their_rounds_at_once() {
    for _ in 0..3 {
        once().await;
    }
}

async fn once() {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/feed"))
        .respond_with(GrowingFeed(AtomicUsize::new(0)))
        .mount(&server)
        .await;
    let e = env();
    let ch = e.channel("alice").await;
    let feed = e
        .posta
        .save_feed(FeedInput {
            url: format!("{}/feed", server.uri()),
            channel_ids: vec![ch.id.clone()],
            ..Default::default()
        })
        .await
        .unwrap();
    let series = e
        .posta
        .create_series(
            NewPost {
                channel_ids: vec![ch.id.clone()],
                content: "Daily".into(),
                publish_at: Some(t0() + D::hours(1)),
                mode: PostMode::Schedule,
                ..Default::default()
            },
            Repeat::Days { every: 1 },
            vec![],
        )
        .await
        .unwrap()
        .series;
    let mut due = Vec::new();
    for i in 0..DUE_POSTS {
        due.extend(
            e.posta
                .create_post(NewPost {
                    channel_ids: vec![ch.id.clone()],
                    content: format!("Now {i}"),
                    mode: PostMode::Now,
                    ..Default::default()
                })
                .await
                .unwrap(),
        );
    }
    // A plug rule on the channel (made directly: the mock platform has no
    // plugs), so each run records what to watch for every sent post.
    {
        let c = posta_core::db::open(&e.dir.path().join("posta.db")).unwrap();
        let since = posta_core::db::ts(t0() - D::days(1));
        c.execute(
            "INSERT INTO plug_rules (id, channel_id, plug, likes, enabled, since, created_at, \
             updated_at) VALUES ('rule', ?1, 'repost', 5, 1, ?2, ?2, ?2)",
            [&ch.id, &since],
        )
        .unwrap();
    }
    let other = open_at(
        e.dir.path(),
        e.clock.clone(),
        e.mock.clone(),
        SchedulerConfig::default(),
    );

    let errors: Vec<String> = std::thread::scope(|s| {
        let a = s.spawn(|| turns(e.posta.clone(), "a", &feed.id, &series.id));
        let b = s.spawn(|| turns(other.clone(), "b", &feed.id, &series.id));
        let mut errors = a.join().unwrap();
        errors.extend(b.join().unwrap());
        errors
    });
    assert!(errors.is_empty(), "{}", errors.join("\n"));

    // Every due post went out once.
    let mut sent: HashMap<String, usize> = HashMap::new();
    for call in e.mock.published() {
        *sent.entry(call.post_id).or_default() += 1;
    }
    for p in &due {
        assert_eq!(
            sent.get(&p.id),
            Some(&1),
            "post {} sent {:?} times",
            p.content,
            sent.get(&p.id)
        );
        let p = e.posta.get_post(&p.id).await.unwrap();
        assert_eq!(p.status, PostStatus::Published, "{:?}", p.error);
    }
    // Each feed item made one post (draft), and is remembered once.
    let c = posta_core::db::open(&e.dir.path().join("posta.db")).unwrap();
    let made: Vec<(String, i64)> = c
        .prepare(
            "SELECT content, COUNT(*) FROM posts WHERE content LIKE '%Item %' \
             GROUP BY content",
        )
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert!(!made.is_empty());
    for (content, n) in &made {
        assert_eq!(*n, 1, "{content} made {n} times");
    }
    // One watch per sent post.
    let watched: i64 = c
        .query_row(
            "SELECT COUNT(*) FROM plug_watch WHERE rule_id = 'rule'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(watched as usize, DUE_POSTS);
}
