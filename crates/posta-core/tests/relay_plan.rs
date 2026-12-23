//! Relay plan compilers (`Provider::relay_plan`) and Mastodon's
//! platform-held scheduling (addition 0.19).

mod common;

use std::sync::Arc;

use chrono::Duration;
use posta_core::providers::Provider;
use posta_core::providers::bluesky::Bluesky;
use posta_core::providers::http::HttpClient;
use posta_core::providers::mastodon::Mastodon;
use posta_core::providers::pinterest::Pinterest;
use posta_core::providers::x::X;
use posta_core::relay::plan::*;
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn post(id: &str, text: &str, delay: u32) -> RelayPost {
    RelayPost {
        post_id: id.into(),
        content: text.into(),
        media: vec![],
        settings: json!({}),
        delay_minutes: delay,
    }
}

fn with_media(mut p: RelayPost, mimes: &[&str]) -> RelayPost {
    p.media = mimes
        .iter()
        .map(|m| RelayMedia {
            mime: (*m).into(),
            size: 1000,
            alt: Some("alt".into()),
            ..Default::default()
        })
        .collect();
    p
}

fn input(posts: Vec<RelayPost>, secrets: &providers::Secrets) -> RelayInput<'_> {
    RelayInput {
        posts,
        secrets,
        publish_at: common::t0() + Duration::hours(5),
        now: common::t0(),
        media: Ok(()),
        handles: Default::default(),
        public_media: None,
    }
}

/// The plan the core would send (media keys as the hand-over sets them).
fn full(parts: RelayParts) -> Plan {
    let mut plan = Plan {
        v: PLAN_VERSION,
        plan_id: "p1".into(),
        channel_id: "c1".into(),
        publish_at: common::t0(),
        late_until: common::t0(),
        auth: parts.auth,
        segments: parts.segments,
        secrets: parts.secrets,
        media: parts
            .media
            .iter()
            .enumerate()
            .map(|(i, _)| PlanMedia {
                key: format!("posta/relay/p1/{i}.jpg"),
                mime: "image/jpeg".into(),
                size: None,
            })
            .collect(),
        media_base: None,
    };
    if !plan.media.is_empty() {
        plan.media_base = Some("https://relay.test".into());
    }
    plan.v = needed_version(&plan);
    plan
}

fn names(steps: &[Step]) -> Vec<&str> {
    steps.iter().map(|s| s.name.as_str()).collect()
}

fn secrets(v: Value) -> providers::Secrets {
    v.as_object().unwrap().clone()
}

#[test]
fn x_threads_chain_on_the_previous_id_under_a_lease() {
    let x = X::new(
        HttpClient::default(),
        "https://api.x.test",
        "https://x.test",
    );
    let s = secrets(json!({
        "accessToken": "at", "refreshToken": "rt", "username": "me",
        "app": {"client_id": "cid", "client_secret": "csec"}
    }));
    let parts = x
        .relay_plan(&input(vec![post("a", "one", 0), post("b", "two", 3)], &s))
        .unwrap();
    let plan = full(parts);
    check(&plan).unwrap();
    // The refresh token is never in the plan: the lease carries it.
    let text = serde_json::to_string(&plan).unwrap();
    assert!(!text.contains("\"rt\"") && !text.contains("\"at\""));
    assert_eq!(plan.secrets.get("clientSecret").unwrap(), "csec");
    let Auth::Lease { refresh, .. } = &plan.auth else {
        panic!("X needs a lease")
    };
    assert_eq!(refresh.url, "https://api.x.test/2/oauth2/token");
    let first = &plan.segments[0].steps[0];
    assert_eq!(first.effect, StepEffect::Publish);
    let Body::Json { value } = &first.request.body else {
        panic!()
    };
    assert_eq!(value["text"], "one");
    let Body::Json { value } = &plan.segments[1].steps[0].request.body else {
        panic!()
    };
    assert_eq!(value["reply"]["in_reply_to_tweet_id"], "{{s0.id}}");
    assert_eq!(plan.segments[1].delay_minutes, 3);
    assert_eq!(
        plan.segments[0].release.url,
        "https://x.com/me/status/{{v.id}}"
    );
}

#[test]
fn media_stays_on_this_computer_when_the_relay_cannot_serve_it() {
    let x = X::new(
        HttpClient::default(),
        "https://api.x.test",
        "https://x.test",
    );
    let s = secrets(json!({"app": {"client_id": "cid"}}));
    let mut i = input(vec![with_media(post("a", "pic", 0), &["image/png"])], &s);
    i.media = Err(posta_core::messages::Msg::RelayMediaNeedsR2.to_string());
    let e = x.relay_plan(&i).unwrap_err();
    assert!(e.contains("R2 media bucket"), "{e}");
    // Text-only posts don't depend on the bucket.
    let mut i = input(vec![post("a", "text", 0)], &s);
    i.media = Err("no bucket".into());
    assert!(x.relay_plan(&i).is_ok());
}

#[test]
fn x_sends_pictures_with_one_upload_each_and_refuses_video_and_big_files() {
    let x = X::new(
        HttpClient::default(),
        "https://api.x.test",
        "https://x.test",
    );
    let s = secrets(json!({"app": {"client_id": "cid"}, "username": "me"}));
    let parts = x
        .relay_plan(&input(
            vec![with_media(
                post("a", "pics", 0),
                &["image/png", "image/jpeg"],
            )],
            &s,
        ))
        .unwrap();
    assert_eq!(parts.media.len(), 2);
    let plan = full(parts);
    check(&plan).unwrap();
    assert_eq!(plan.v, PLAN_VERSION_MEDIA);
    let steps = &plan.segments[0].steps;
    assert_eq!(names(steps), ["upload 0", "upload 1", "tweet"]);
    assert_eq!(steps[0].effect, StepEffect::Safe);
    let Body::Multipart { parts } = &steps[1].request.body else {
        panic!()
    };
    assert_eq!(parts[1].media, Some(1));
    let Body::Json { value } = &steps[2].request.body else {
        panic!()
    };
    assert_eq!(value["media"]["media_ids"], json!(["{{v.m0}}", "{{v.m1}}"]));
    let e = x
        .relay_plan(&input(
            vec![with_media(post("a", "v", 0), &["video/mp4"])],
            &s,
        ))
        .unwrap_err();
    assert!(e.contains("not video"), "{e}");
    let mut big = with_media(post("a", "big", 0), &["image/jpeg"]);
    big.media[0].size = 6 * 1024 * 1024;
    let e = x.relay_plan(&input(vec![big], &s)).unwrap_err();
    assert!(e.contains("5 MB"), "{e}");
}

#[test]
fn bluesky_bakes_mentions_resolved_at_hand_over_and_uploads_blobs() {
    let b = Bluesky::new(HttpClient::default());
    let s = secrets(json!({"service": "https://bsky.test", "identifier": "me", "password": "pw"}));
    let text = "hi @friend.bsky.social and @gone.bsky.social";
    let mut i = input(vec![with_media(post("a", text, 0), &["image/png"])], &s);
    i.handles
        .insert("friend.bsky.social".into(), "did:plc:friend".into());
    let parts = b.relay_plan(&i).unwrap();
    assert_eq!(
        parts.media,
        [MediaUse {
            post: 0,
            item: 0,
            convert: MediaConvert::BlueskyShrink,
            cover: false,
        }]
    );
    let plan = full(parts);
    check(&plan).unwrap();
    let steps = &plan.segments[0].steps;
    assert_eq!(names(steps), ["session", "existing", "upload 0", "create"]);
    assert_eq!(steps[2].request.body, Body::media(0));
    let Body::Json { value } = &steps[3].request.body else {
        panic!()
    };
    let facets = value["record"]["facets"].as_array().unwrap();
    let mentions: Vec<&Value> = facets
        .iter()
        .filter(|f| f["features"][0]["did"].is_string())
        .collect();
    // The handle that resolved is a mention; the other stays text.
    assert_eq!(mentions.len(), 1);
    assert_eq!(mentions[0]["features"][0]["did"], "did:plc:friend");
    assert_eq!(value["record"]["embed"]["images"][0]["image"], "{{v.b0}}");
    let e = b
        .relay_plan(&input(
            vec![with_media(post("a", "v", 0), &["video/mp4"])],
            &s,
        ))
        .unwrap_err();
    assert!(e.contains("not video"), "{e}");
}

#[test]
fn mastodon_threads_with_media_upload_then_wait_for_processing() {
    let m = Mastodon::new(HttpClient::default());
    let s = secrets(json!({"instanceUrl": "https://m.test", "accessToken": "tok"}));
    let plan = full(
        m.relay_plan(&input(
            vec![
                post("a", "one", 0),
                with_media(post("b", "two", 0), &["video/mp4"]),
            ],
            &s,
        ))
        .unwrap(),
    );
    check(&plan).unwrap();
    let steps = &plan.segments[1].steps;
    assert_eq!(names(steps), ["upload 0", "upload 0 ready", "status"]);
    let poll = steps[1].poll.as_ref().unwrap();
    assert!(poll.until.present && poll.runs == 30 && poll.run_wait_seconds >= 60);
    let Body::Json { value } = &steps[2].request.body else {
        panic!()
    };
    assert_eq!(value["media_ids"], json!(["{{v.m0}}"]));
}

fn ig_secrets() -> providers::Secrets {
    secrets(json!({
        "accessToken": "page-tok", "userAccessToken": "user-tok",
        "userId": "1784", "username": "me", "expiresAt": "2099-01-01T00:00:00Z"
    }))
}

#[test]
fn instagram_single_image_container_waits_then_publishes_once() {
    let ig =
        posta_core::providers::instagram::Instagram::new(HttpClient::default(), "https://b.test")
            .with_base("https://graph.ig.test");
    let s = ig_secrets();
    let parts = ig
        .relay_plan(&input(
            vec![with_media(post("a", "cap", 0), &["image/png"])],
            &s,
        ))
        .unwrap();
    // Instagram takes JPEG only: converted before it goes to the bucket.
    assert_eq!(parts.media[0].convert, MediaConvert::Jpeg);
    assert!(parts.wait_minutes > 0);
    let plan = full(parts);
    check(&plan).unwrap();
    let steps = &plan.segments[0].steps;
    assert_eq!(
        names(steps),
        ["container 0", "container 0 ready", "publish", "permalink"]
    );
    let effects: Vec<StepEffect> = steps.iter().map(|s| s.effect).collect();
    assert_eq!(
        effects,
        [
            StepEffect::Safe,
            StepEffect::Safe,
            StepEffect::Publish,
            StepEffect::Safe
        ]
    );
    let Body::Json { value } = &steps[0].request.body else {
        panic!()
    };
    assert_eq!(value["image_url"], "{{media.0.url}}");
    assert_eq!(value["caption"], "cap");
    assert!(
        steps[0]
            .request
            .headers
            .contains(&("Authorization".into(), "Bearer {{auth.accessToken}}".into()))
    );
    let poll = steps[1].poll.as_ref().unwrap();
    assert_eq!(poll.until.values, [json!("FINISHED")]);
    assert_eq!(poll.runs, 5);
    let Body::Json { value } = &steps[2].request.body else {
        panic!()
    };
    assert_eq!(value["creation_id"], "{{v.c0}}");
    assert!(steps[3].optional);
    assert_eq!(
        plan.segments[0].release.url_fallback.as_deref(),
        Some("https://www.instagram.com/me")
    );
}

#[test]
fn instagram_carousels_videos_stories_and_comments() {
    let ig =
        posta_core::providers::instagram::Instagram::new(HttpClient::default(), "https://b.test")
            .with_base("https://graph.ig.test");
    let s = ig_secrets();
    let plan = full(
        ig.relay_plan(&input(
            vec![
                with_media(post("a", "cap", 0), &["image/jpeg", "video/mp4"]),
                post("b", "first comment", 0),
            ],
            &s,
        ))
        .unwrap(),
    );
    check(&plan).unwrap();
    let steps = &plan.segments[0].steps;
    assert_eq!(
        names(steps),
        [
            "container 0",
            "container 0 ready",
            "container 1",
            "container 1 ready",
            "carousel",
            "carousel ready",
            "publish",
            "permalink"
        ]
    );
    // A video gets half an hour of runs.
    assert_eq!(steps[3].poll.as_ref().unwrap().runs, 30);
    let Body::Json { value } = &steps[2].request.body else {
        panic!()
    };
    assert_eq!(value["media_type"], "VIDEO");
    assert_eq!(value["is_carousel_item"], true);
    let Body::Json { value } = &steps[4].request.body else {
        panic!()
    };
    assert_eq!(value["children"], "{{v.c0}},{{v.c1}}");
    let comment = &plan.segments[1].steps[0];
    assert_eq!(comment.effect, StepEffect::Publish);
    assert!(comment.request.url.ends_with("/{{s0.mediaId}}/comments"));
}

/// Both sign-in routes compile Instagram plans with the same code.
fn ig_both() -> Vec<(&'static str, Box<dyn Provider>)> {
    vec![
        (
            "instagram",
            Box::new(
                posta_core::providers::instagram::Instagram::new(
                    HttpClient::default(),
                    "https://b.test",
                )
                .with_base("https://graph.ig.test"),
            ),
        ),
        (
            "instagram-facebook",
            Box::new(
                posta_core::providers::instagram_facebook::InstagramFacebook::new(
                    HttpClient::default(),
                    posta_core::providers::facebook::Hosts {
                        www: "https://www.fb.test".into(),
                        graph: "https://graph.fb.test".into(),
                        graph_video: "https://video.fb.test".into(),
                    },
                    "https://b.test",
                ),
            ),
        ),
    ]
}

#[test]
fn instagram_story_sets_make_every_container_then_publish_each_story_once_in_order() {
    let s = ig_secrets();
    for (name, ig) in ig_both() {
        let mut story = with_media(
            post("a", "words", 0),
            &["image/png", "video/mp4", "image/jpeg"],
        );
        story.settings =
            json!({"post_type": "story", "made_with_ai": true, "collaborators": "ana.b"});
        let parts = ig.relay_plan(&input(vec![story], &s)).unwrap();
        // Every file goes through the bucket; pictures as JPEG.
        let converts: Vec<MediaConvert> = parts.media.iter().map(|u| u.convert).collect();
        assert_eq!(
            converts,
            [MediaConvert::Jpeg, MediaConvert::None, MediaConvert::None],
            "{name}"
        );
        assert!(parts.media.iter().all(|u| !u.cover));
        // Long enough for the video's container (30 runs).
        assert!(parts.wait_minutes >= 30, "{name}");
        let plan = full(parts);
        check(&plan).unwrap();
        // No new plan language: an older relay with media takes it.
        assert_eq!(plan.v, PLAN_VERSION_MEDIA, "{name}");
        assert_eq!(plan.segments.len(), 1);
        let seg = &plan.segments[0];
        assert_eq!(
            names(&seg.steps),
            [
                "container 0",
                "container 0 ready",
                "container 1",
                "container 1 ready",
                "container 2",
                "container 2 ready",
                "publish 0",
                "publish 1",
                "publish 2",
                "permalink"
            ],
            "{name}"
        );
        for (k, step) in seg.steps[..6].iter().enumerate() {
            assert_eq!(step.effect, StepEffect::Safe, "{name} step {k}");
        }
        for k in 0..3 {
            let Body::Json { value } = &seg.steps[2 * k].request.body else {
                panic!()
            };
            // Stories as Instagram takes them from a local send: no carousel,
            // no caption on a set, no collaborators, the AI label on each.
            assert_eq!(value["media_type"], "STORIES", "{name}");
            assert!(value.get("is_carousel_item").is_none(), "{name}");
            assert!(value.get("caption").is_none(), "{name}");
            assert!(value.get("collaborators").is_none(), "{name}");
            assert_eq!(value["is_ai_generated"], true, "{name}");
            let field = if k == 1 { "video_url" } else { "image_url" };
            assert_eq!(value[field], format!("{{{{media.{k}.url}}}}"), "{name}");
            assert_eq!(
                seg.steps[2 * k + 1].poll.as_ref().unwrap().runs,
                if k == 1 { 30 } else { 5 },
                "{name}"
            );
            let publish = &seg.steps[6 + k];
            assert_eq!(publish.effect, StepEffect::Publish, "{name}");
            assert!(
                publish.request.url.contains("/1784/media_publish"),
                "{name}"
            );
            let Body::Json { value } = &publish.request.body else {
                panic!()
            };
            assert_eq!(value["creation_id"], format!("{{{{v.c{k}}}}}"), "{name}");
            assert_eq!(publish.extract[&format!("m{k}")], "/id");
            // After the first story is out, every answer that is not a
            // success leaves the post partly live: unclear, so unknown and
            // never sent again, on any relay.
            let catch_all = publish
                .classify
                .iter()
                .any(|r| r.status.is_none() && r.contains.is_none() && r.class == ClassAs::Unclear);
            assert_eq!(catch_all, k > 0, "{name} publish {k}");
            assert!(
                publish
                    .classify
                    .iter()
                    .any(|r| r.contains.as_deref() == Some("blocked")),
                "{name}"
            );
        }
        // The release is the last story, as a local send stores it.
        assert_eq!(seg.steps[8].extract["mediaId"], "/id");
        assert!(seg.steps[9].optional);
        assert!(
            seg.steps[9]
                .request
                .url
                .contains("{{v.mediaId}}?fields=permalink")
        );
        assert_eq!(seg.release.id, "{{v.mediaId}}");
        assert_eq!(seg.release.url, "{{v.permalink}}");
    }
    // One story still compiles as before.
    let (_, ig) = &ig_both()[0];
    let mut one = with_media(post("a", "words", 0), &["image/jpeg"]);
    one.settings = json!({"post_type": "story"});
    let plan = full(ig.relay_plan(&input(vec![one], &s)).unwrap());
    assert_eq!(
        names(&plan.segments[0].steps),
        ["container 0", "container 0 ready", "publish", "permalink"]
    );
}

#[test]
fn instagram_reel_cover_picture_goes_to_the_bucket_and_instagram_fetches_it_from_the_relay() {
    let s = ig_secrets();
    for (name, ig) in ig_both() {
        for (mime, convert) in [
            ("image/jpeg", MediaConvert::None),
            ("image/png", MediaConvert::Jpeg),
        ] {
            let mut reel = with_media(post("a", "cap", 0), &["video/mp4"]);
            reel.media[0].cover = Some(mime.into());
            reel.media[0].thumbnail_ms = Some(1500);
            let parts = ig.relay_plan(&input(vec![reel], &s)).unwrap();
            assert_eq!(
                parts.media,
                [
                    MediaUse {
                        post: 0,
                        item: 0,
                        convert: MediaConvert::None,
                        cover: false
                    },
                    MediaUse {
                        post: 0,
                        item: 0,
                        convert,
                        cover: true
                    }
                ],
                "{name} {mime}"
            );
            let plan = full(parts);
            check(&plan).unwrap();
            assert_eq!(plan.v, PLAN_VERSION_MEDIA);
            let Body::Json { value } = &plan.segments[0].steps[0].request.body else {
                panic!()
            };
            assert_eq!(value["media_type"], "REELS");
            assert_eq!(value["video_url"], "{{media.0.url}}");
            assert_eq!(value["cover_url"], "{{media.1.url}}", "{name}");
            // The picture wins over the frame, as in a local send.
            assert!(value.get("thumb_offset").is_none(), "{name}");
        }
        // A carousel video takes the frame only (a local send does the same).
        let mut carousel = with_media(post("a", "cap", 0), &["video/mp4", "image/jpeg"]);
        carousel.media[0].cover = Some("image/jpeg".into());
        carousel.media[0].thumbnail_ms = Some(700);
        let parts = ig.relay_plan(&input(vec![carousel], &s)).unwrap();
        assert!(parts.media.iter().all(|u| !u.cover), "{name}");
        let plan = full(parts);
        let Body::Json { value } = &plan.segments[0].steps[0].request.body else {
            panic!()
        };
        assert!(value.get("cover_url").is_none());
        assert_eq!(value["thumb_offset"], 700);
        // A story video takes neither.
        let mut story = with_media(post("a", "", 0), &["video/mp4"]);
        story.settings = json!({"post_type": "story"});
        story.media[0].cover = Some("image/jpeg".into());
        let parts = ig.relay_plan(&input(vec![story], &s)).unwrap();
        assert_eq!(parts.media.len(), 1, "{name}");
    }
}

#[test]
fn instagram_through_facebook_puts_the_tokens_in_the_query() {
    let ig = posta_core::providers::instagram_facebook::InstagramFacebook::new(
        HttpClient::default(),
        posta_core::providers::facebook::Hosts {
            www: "https://www.fb.test".into(),
            graph: "https://graph.fb.test".into(),
            graph_video: "https://video.fb.test".into(),
        },
        "https://b.test",
    );
    let s = ig_secrets();
    let plan = full(
        ig.relay_plan(&input(
            vec![with_media(post("a", "cap", 0), &["image/jpeg"])],
            &s,
        ))
        .unwrap(),
    );
    check(&plan).unwrap();
    let steps = &plan.segments[0].steps;
    assert!(
        steps[0]
            .request
            .url
            .ends_with("/1784/media?access_token={{auth.accessToken}}")
    );
    // Reads with the user's token, as a local publish does.
    assert!(
        steps[1]
            .request
            .url
            .contains("access_token={{secret.userAccessToken}}")
    );
    assert_eq!(plan.secrets.get("userAccessToken").unwrap(), "user-tok");
}

#[test]
fn threads_text_media_carousels_and_replies() {
    let t = posta_core::providers::threads::Threads::new(HttpClient::default())
        .with_base("https://graph.threads.test");
    let s = secrets(json!({"accessToken": "tok", "userId": "77", "username": "me"}));
    let plan = full(
        t.relay_plan(&input(
            vec![
                post("a", "just text", 0),
                with_media(post("b", "pic", 2), &["image/png"]),
                with_media(post("c", "two", 0), &["image/png", "video/mp4"]),
            ],
            &s,
        ))
        .unwrap(),
    );
    check(&plan).unwrap();
    assert_eq!(
        names(&plan.segments[0].steps),
        ["container", "container ready", "publish", "permalink"]
    );
    let publish = &plan.segments[0].steps[2];
    assert_eq!(publish.effect, StepEffect::PublishDedup);
    let Body::Form { fields } = &plan.segments[1].steps[0].request.body else {
        panic!()
    };
    assert!(fields.contains(&("reply_to_id".into(), "{{s0.mediaId}}".into())));
    assert!(fields.contains(&("image_url".into(), "{{media.0.url}}".into())));
    assert_eq!(plan.segments[1].delay_minutes, 2);
    assert_eq!(
        names(&plan.segments[2].steps),
        [
            "container 0",
            "container 0 ready",
            "container 1",
            "container 1 ready",
            "carousel",
            "carousel ready",
            "publish",
            "permalink"
        ]
    );
}

fn tiktok_video(settings: Value, size: u64) -> RelayPost {
    let mut p = with_media(post("a", "my video", 0), &["video/mp4"]);
    p.media[0].size = size;
    p.media[0].thumbnail_ms = Some(1500);
    p.settings = settings;
    p
}

#[test]
fn tiktok_video_inits_once_uploads_from_the_bucket_then_polls_under_a_lease() {
    use posta_core::providers::tiktok::{RELAY_MAX_VIDEO, RELAY_SINGLE_PUT, TikTok};
    let tk = TikTok::with_base(
        HttpClient::default(),
        "https://tt.test",
        "https://auth.tt.test",
    );
    let s = secrets(json!({
        "accessToken": "at", "refreshToken": "rt", "username": "ursula",
        "app": {"client_id": "ck", "client_secret": "cs"}
    }));
    let settings = json!({"privacy_level": "SELF_ONLY", "comment": true});
    let parts = tk
        .relay_plan(&input(vec![tiktok_video(settings, 1_000_000)], &s))
        .unwrap();
    assert_eq!(parts.media.len(), 1);
    assert!(parts.wait_minutes >= 30);
    let plan = full(parts);
    check(&plan).unwrap();
    assert_eq!(
        plan.v, PLAN_VERSION_UPLOAD,
        "only a relay of version 3 reads it"
    );
    // The refresh token is never in the plan: the lease carries it (TikTok
    // rotates refresh tokens, as X does).
    let text = serde_json::to_string(&plan).unwrap();
    assert!(!text.contains("\"rt\"") && !text.contains("\"at\""));
    let Auth::Lease { refresh, map } = &plan.auth else {
        panic!("TikTok needs a lease")
    };
    assert_eq!(refresh.url, "https://tt.test/v2/oauth/token/");
    assert_eq!(map.refresh_token, "/refresh_token");
    let Body::Form { fields } = &refresh.body else {
        panic!()
    };
    assert!(fields.contains(&("client_key".into(), "{{secret.clientId}}".into())));
    assert_eq!(plan.secrets.get("clientSecret").unwrap(), "cs");

    let steps = &plan.segments[0].steps;
    assert_eq!(names(steps), ["init", "upload", "status"]);
    // Init: creating, sent once; its publish id and upload address are kept.
    assert_eq!(steps[0].effect, StepEffect::Publish);
    assert_eq!(
        steps[0].request.url,
        "https://tt.test/v2/post/publish/video/init/"
    );
    assert_eq!(steps[0].extract["publish_id"], "/data/publish_id");
    assert_eq!(steps[0].extract["upload_url"], "/data/upload_url");
    let Body::Json { value } = &steps[0].request.body else {
        panic!()
    };
    assert_eq!(
        value["source_info"],
        json!({"source": "FILE_UPLOAD", "video_size": "{{media.0.size}}",
               "chunk_size": "{{media.0.size}}", "total_chunk_count": 1})
    );
    assert_eq!(value["post_info"]["privacy_level"], "SELF_ONLY");
    assert_eq!(value["post_info"]["title"], "my video");
    assert_eq!(value["post_info"]["disable_comment"], false);
    assert_eq!(value["post_info"]["video_cover_timestamp_ms"], 1500);
    assert!(steps[0].classify.iter().any(|r| r.contains.as_deref()
        == Some("unaudited_client_can_only_post_to_private_accounts")
        && r.message.as_deref().is_some_and(|m| m.contains("private"))));
    // One PUT of the whole file, from the bucket, to the address init gave.
    assert_eq!(steps[1].effect, StepEffect::Upload);
    assert_eq!(steps[1].request.method, "PUT");
    assert_eq!(steps[1].request.url, "{{v.upload_url}}");
    assert_eq!(
        steps[1].request.headers,
        [(
            "Content-Range".to_string(),
            "bytes 0-{{media.0.lastByte}}/{{media.0.size}}".to_string()
        )]
    );
    assert_eq!(steps[1].request.body, Body::media(0));
    // The status, polled over runs; FAILED fails with TikTok's reason.
    assert_eq!(steps[2].effect, StepEffect::Safe);
    let poll = steps[2].poll.as_ref().unwrap();
    assert_eq!(poll.runs, 30);
    assert_eq!(poll.until.values, [json!("PUBLISH_COMPLETE")]);
    assert_eq!(poll.fail_if.as_ref().unwrap().values, [json!("FAILED")]);
    assert_eq!(poll.fail_detail.as_deref(), Some("/data/fail_reason"));
    // Released as a local send stores it: provisional until TikTok names
    // the public post.
    let r = &plan.segments[0].release;
    assert_eq!(r.id, "{{v.publish_id}}");
    assert_eq!(r.url, "https://www.tiktok.com/@ursula");
    assert_eq!(r.meta["provisional"], true);
    assert_eq!(r.meta["publishId"], "{{v.publish_id}}");

    // A draft for the inbox: its own endpoint and final status.
    let parts = tk
        .relay_plan(&input(
            vec![tiktok_video(
                json!({"content_posting_method": "UPLOAD"}),
                1000,
            )],
            &s,
        ))
        .unwrap();
    let plan = full(parts);
    check(&plan).unwrap();
    let steps = &plan.segments[0].steps;
    assert_eq!(
        steps[0].request.url,
        "https://tt.test/v2/post/publish/inbox/video/init/"
    );
    assert_eq!(
        steps[2].poll.as_ref().unwrap().until.values,
        [json!("SEND_TO_USER_INBOX")]
    );

    // Exactly 64,000,000 bytes goes in one PUT (version 3, so a version 3
    // relay still sends it); above that in chunks (version 4).
    let one = |size: u64| {
        let parts = tk
            .relay_plan(&input(
                vec![tiktok_video(json!({"privacy_level": "SELF_ONLY"}), size)],
                &s,
            ))
            .unwrap();
        let mut plan = full(parts);
        plan.media[0].size = Some(size);
        plan
    };
    let plan = one(RELAY_SINGLE_PUT);
    check(&plan).unwrap();
    assert_eq!(plan.v, PLAN_VERSION_UPLOAD);
    assert_eq!(plan.segments[0].steps[1].chunks, None);
    for size in [RELAY_SINGLE_PUT + 1, 104_857_601, RELAY_MAX_VIDEO] {
        let plan = one(size);
        check(&plan).unwrap();
        assert_eq!(
            plan.v, PLAN_VERSION_CHUNKS,
            "only a relay of version 4 reads it"
        );
        let steps = &plan.segments[0].steps;
        let c = steps[1].chunks.as_ref().unwrap();
        // TikTok's rules, in either reading of "MB": each chunk at least
        // 5 MB and at most 64 MB, the last (with the rest) at most 128 MB,
        // floor(size / chunk) chunks, 1,000 at most, more than one above
        // 64 MB; all within the upload address's hour.
        assert!(c.size >= 5 * 1024 * 1024 && c.size <= 64_000_000, "{c:?}");
        assert_eq!(c.count, size / c.size);
        assert!(c.count >= 2 && c.count <= 1000, "{c:?}");
        assert!(size - (c.count - 1) * c.size <= 128_000_000);
        assert_eq!(c.within_seconds, 3600);
        let Body::Json { value } = &steps[0].request.body else {
            panic!()
        };
        assert_eq!(
            value["source_info"],
            json!({"source": "FILE_UPLOAD", "video_size": "{{media.0.size}}",
                   "chunk_size": c.size, "total_chunk_count": c.count})
        );
        assert_eq!(
            steps[1].request.headers,
            [(
                "Content-Range".to_string(),
                "bytes {{chunk.first}}-{{chunk.last}}/{{media.0.size}}".to_string()
            )]
        );
        assert_eq!(steps[1].request.body, Body::media(0));
        assert_eq!(steps[1].effect, StepEffect::Upload);
        assert!(steps[2].poll.is_some(), "the status settles an unclear end");
    }
    // The plan is checked against its file before it leaves.
    let mut plan = one(RELAY_SINGLE_PUT + 1);
    plan.media[0].size = Some(RELAY_SINGLE_PUT * 2);
    assert!(check(&plan).unwrap_err().contains("do not match"));
    plan.media[0].size = None;
    assert!(check(&plan).is_err(), "a chunked file needs its size");
    let mut plan = one(RELAY_SINGLE_PUT);
    plan.segments[0].steps[1].request.headers[0].1 =
        "bytes {{chunk.first}}-{{chunk.last}}/{{media.0.size}}".into();
    plan.v = needed_version(&plan);
    assert!(check(&plan).unwrap_err().contains("not sent in chunks"));

    // Up to 1 GB goes; one byte more stays here, with the reason.
    let e = tk
        .relay_plan(&input(
            vec![tiktok_video(
                json!({"privacy_level": "SELF_ONLY"}),
                RELAY_MAX_VIDEO + 1,
            )],
            &s,
        ))
        .unwrap_err();
    assert_eq!(
        posta_core::messages::recognise(&e).unwrap().code,
        "relay_media_too_big"
    );
    assert!(e.contains("TikTok") && e.contains("1 GB"), "{e}");
}

#[test]
fn tiktok_photos_and_videos_the_relay_cannot_send_stay_here_with_a_reason() {
    let tk = posta_core::providers::tiktok::TikTok::new(HttpClient::default());
    let s = secrets(json!({"app": {"client_id": "ck", "client_secret": "cs"}}));
    let code = |e: String| posta_core::messages::recognise(&e).unwrap().code;
    // Photos without a bucket address on the person's own domain: TikTok
    // takes them only from a verified domain.
    let e = tk
        .relay_plan(&input(
            vec![with_media(post("a", "p", 0), &["image/jpeg", "image/png"])],
            &s,
        ))
        .unwrap_err();
    assert_eq!(code(e), "relay_tiktok_photos");
    // A video without the bucket bound, or with an older relay.
    let mut i = input(
        vec![tiktok_video(json!({"privacy_level": "SELF_ONLY"}), 10)],
        &s,
    );
    i.media = Err(posta_core::messages::Msg::RelayMediaNeedsR2.to_string());
    assert_eq!(code(tk.relay_plan(&i).unwrap_err()), "relay_media_needs_r2");
    // No audience chosen: refused here, as a local send would be.
    let e = tk
        .relay_plan(&input(vec![tiktok_video(json!({}), 10)], &s))
        .unwrap_err();
    assert!(e.contains("who can see"), "{e}");
}

#[test]
fn tiktok_photos_are_pulled_from_the_buckets_own_domain_under_a_lease() {
    use posta_core::providers::tiktok::TikTok;
    let tk = TikTok::with_base(
        HttpClient::default(),
        "https://tt.test",
        "https://auth.tt.test",
    );
    let s = secrets(json!({
        "accessToken": "at", "refreshToken": "rt", "username": "ursula",
        "app": {"client_id": "ck", "client_secret": "cs"}
    }));
    let mut p = with_media(post("a", "my photos", 0), &["image/jpeg", "image/png"]);
    p.settings = json!({"privacy_level": "SELF_ONLY", "title": "Trip", "autoAddMusic": "yes"});
    let mut i = input(vec![p], &s);
    i.public_media = Some("https://media.example.com".into());
    let parts = tk.relay_plan(&i).unwrap();
    assert_eq!(parts.media.len(), 2);
    assert!(
        parts
            .media
            .iter()
            .all(|m| m.convert == MediaConvert::TiktokPhoto)
    );
    let mut plan = full(parts);
    check(&plan).unwrap();
    assert!(matches!(plan.auth, Auth::Lease { .. }));
    let steps = &plan.segments[0].steps;
    assert_eq!(names(steps), vec!["init", "status"]);
    assert_eq!(steps[0].effect, StepEffect::Publish);
    assert_eq!(
        steps[0].request.url,
        "https://tt.test/v2/post/publish/content/init/"
    );

    // The core fills in each photo's address once the keys are set.
    fill_public_urls(&mut plan, Some("https://media.example.com/")).unwrap();
    let body = match &plan.segments[0].steps[0].request.body {
        Body::Json { value } => value.clone(),
        b => panic!("init is JSON: {b:?}"),
    };
    assert_eq!(body["media_type"], "PHOTO");
    assert_eq!(body["post_mode"], "DIRECT_POST");
    assert_eq!(
        body["source_info"],
        json!({
            "source": "PULL_FROM_URL",
            "photo_cover_index": 0,
            "photo_images": [
                "https://media.example.com/posta/relay/p1/0.jpg",
                "https://media.example.com/posta/relay/p1/1.jpg"
            ]
        })
    );
    assert_eq!(body["post_info"]["title"], "Trip");
    assert_eq!(body["post_info"]["privacy_level"], "SELF_ONLY");
    assert!(!serde_json::to_string(&plan).unwrap().contains("publicUrl"));
    check(&plan).unwrap();
    // Without an address to give, nothing is sent.
    let mut p = with_media(post("a", "p", 0), &["image/jpeg"]);
    p.settings = json!({"privacy_level": "SELF_ONLY"});
    let mut i = input(vec![p], &s);
    i.public_media = Some("https://media.example.com".into());
    let mut plan = full(tk.relay_plan(&i).unwrap_or_else(|e| panic!("{e}")));
    assert!(fill_public_urls(&mut plan, None).is_err());
}

#[test]
fn bluesky_plans_create_once_under_the_fixed_key() {
    let b = Bluesky::new(HttpClient::default());
    let s = secrets(
        json!({"service": "https://bsky.test", "identifier": "me", "password": "pw", "did": "did:x"}),
    );
    let plan = full(
        b.relay_plan(&input(
            vec![
                post("a", "see https://example.com #tag", 0),
                post("b", "reply", 0),
            ],
            &s,
        ))
        .unwrap(),
    );
    check(&plan).unwrap();
    let rkey = posta_core::providers::bluesky::record_key("app.bsky.feed.post", "a");
    let steps = &plan.segments[0].steps;
    assert_eq!(
        steps.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["session", "existing", "create"]
    );
    assert!(steps[1].optional && steps[1].done_if.is_some());
    assert_eq!(steps[2].effect, StepEffect::PublishDedup);
    let Body::Json { value } = &steps[2].request.body else {
        panic!()
    };
    assert_eq!(value["rkey"], rkey);
    assert_eq!(value["record"]["createdAt"], "{{now}}");
    assert!(value["record"]["facets"].as_array().unwrap().len() >= 2);
    let Body::Json { value } = &plan.segments[1].steps[2].request.body else {
        panic!()
    };
    assert_eq!(value["record"]["reply"]["root"]["uri"], "{{s0.uri}}");
    assert_eq!(value["record"]["reply"]["parent"]["cid"], "{{s0.cid}}");
    assert_eq!(plan.secrets.len(), 2, "identifier and app password only");
}

#[test]
fn mastodon_single_posts_are_held_by_mastodon_and_threads_are_relayed() {
    let m = Mastodon::new(HttpClient::default());
    let s = secrets(json!({"instanceUrl": "https://m.test", "accessToken": "tok"}));
    let e = m
        .relay_plan(&input(vec![post("a", "one", 0)], &s))
        .unwrap_err();
    assert_eq!(e, "Mastodon holds this post itself until its time");
    let plan = full(
        m.relay_plan(&input(vec![post("a", "one", 0), post("b", "two", 0)], &s))
            .unwrap(),
    );
    check(&plan).unwrap();
    let st = &plan.segments[1].steps[0];
    assert!(
        st.request
            .headers
            .contains(&("Idempotency-Key".into(), "{{postId}}".into()))
    );
    let Body::Json { value } = &st.request.body else {
        panic!()
    };
    assert_eq!(value["in_reply_to_id"], "{{s0.id}}");
}

#[test]
fn a_plan_naming_a_missing_secret_or_a_later_post_is_refused() {
    let m = Mastodon::new(HttpClient::default());
    let s = secrets(json!({"instanceUrl": "https://m.test", "accessToken": "tok"}));
    let mut plan = full(
        m.relay_plan(&input(vec![post("a", "one", 0), post("b", "two", 0)], &s))
            .unwrap(),
    );
    plan.secrets.clear();
    assert!(check(&plan).is_err());
    let mut plan = full(
        m.relay_plan(&input(vec![post("a", "one", 0), post("b", "two", 0)], &s))
            .unwrap(),
    );
    plan.segments[0].release.id = "{{s1.id}}".into();
    assert!(check(&plan).unwrap_err().contains("later post"));
}

#[tokio::test]
async fn mastodon_holds_a_single_scheduled_post_with_scheduled_at() {
    let srv = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/accounts/verify_credentials"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "42", "username": "me", "acct": "me", "display_name": "Me"
        })))
        .mount(&srv)
        .await;
    Mock::given(method("POST"))
        .and(path("/api/v1/statuses"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "id": "sched-1", "scheduled_at": "2030-01-01T00:00:00.000Z", "params": {}
        })))
        .expect(1)
        .mount(&srv)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(MockClock::new(common::t0()));
    let mut registry = ProviderRegistry::new();
    registry.register(Arc::new(
        Mastodon::new(HttpClient::default()).allow_local_servers_for_tests(),
    ));
    let p = Posta::open_with(
        dir.path(),
        PostaOptions {
            clock: clock.clone(),
            secrets: Box::new(MemorySecretStore::default()),
            registry,
            config: SchedulerConfig::default(),
        },
    )
    .unwrap();
    let mut f = Fields::new();
    f.insert("instanceUrl".into(), json!(srv.uri()));
    f.insert("accessToken".into(), json!("tok"));
    let ch = p.add_channel("mastodon", f).await.unwrap();
    let at = common::t0() + Duration::hours(2);
    let posts = p
        .create_post(NewPost {
            channel_ids: vec![ch.id.clone()],
            content: "later".into(),
            publish_at: Some(at),
            mode: PostMode::Schedule,
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(posts[0].send_from, SendFrom::Platform);
    p.tick().await.unwrap();
    let reqs = srv.received_requests().await.unwrap();
    let sent: Value = reqs
        .iter()
        .find(|r| r.url.path() == "/api/v1/statuses")
        .unwrap()
        .body_json()
        .unwrap();
    assert_eq!(
        sent["scheduled_at"],
        at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
    );
    let got = p.get_post(&posts[0].id).await.unwrap();
    assert_eq!(got.status, PostStatus::Scheduled);
    clock.set(at + Duration::minutes(1));
    p.tick().await.unwrap();
    let got = p.get_post(&posts[0].id).await.unwrap();
    assert_eq!(got.status, PostStatus::Published);
}

#[test]
fn linkedin_text_posts_read_their_id_from_a_header_and_replies_are_comments() {
    use posta_core::providers::linkedin::Linkedin;
    let li =
        Linkedin::new(HttpClient::default()).with_urls("https://api.li.test", "https://li.test");
    let s = secrets(json!({"accessToken": "tok", "personId": "abc"}));
    let plan = full(
        li.relay_plan(&input(
            vec![
                post("a", "Hi @[Org](urn:li:organization:1) (yes)", 0),
                post("b", "more (x)", 4),
            ],
            &s,
        ))
        .unwrap(),
    );
    check(&plan).unwrap();
    assert_eq!(plan.v, PLAN_VERSION_HEADERS);
    assert!(matches!(plan.auth, Auth::Static));
    let first = &plan.segments[0].steps[0];
    assert_eq!(first.effect, StepEffect::Publish);
    assert_eq!(first.request.url, "https://api.li.test/rest/posts");
    assert!(first.request.headers.contains(&(
        "LinkedIn-Version".into(),
        providers::linkedin::API_VERSION.into()
    )));
    let Body::Json { value } = &first.request.body else {
        panic!()
    };
    // The same body as a post from this computer: mentions kept, the rest escaped.
    assert_eq!(
        *value,
        providers::linkedin::post_payload("abc", "Hi @[Org](urn:li:organization:1) (yes)", &[])
    );
    assert_eq!(first.extract_headers["id"].header, "x-restli-id");
    assert!(first.extract_headers["idUri"].uri);
    let reply = &plan.segments[1];
    assert_eq!(reply.delay_minutes, 4);
    assert_eq!(
        reply.steps[0].request.url,
        "https://api.li.test/rest/socialActions/{{s0.idUri}}/comments"
    );
    let Body::Json { value } = &reply.steps[0].request.body else {
        panic!()
    };
    assert_eq!(value["object"], "{{s0.id}}");
    assert_eq!(
        value["message"]["text"], "more (x)",
        "comments are not escaped"
    );
    assert_eq!(
        plan.segments[0].release.url,
        "https://www.linkedin.com/feed/update/{{v.id}}"
    );
}

#[test]
fn linkedin_images_upload_in_safe_steps_then_the_post_waits_and_carries_them() {
    use posta_core::providers::linkedin::Linkedin;
    let li =
        Linkedin::new(HttpClient::default()).with_urls("https://api.li.test", "https://li.test");
    let s = secrets(json!({"accessToken": "tok", "personId": "abc"}));
    let parts = li
        .relay_plan(&input(
            vec![
                with_media(
                    post("a", "two pics https://example.com", 0),
                    &["image/jpeg", "image/webp"],
                ),
                post("b", "a comment", 0),
            ],
            &s,
        ))
        .unwrap();
    // Each image as LinkedIn takes it (WebP becomes JPEG at hand-over).
    assert!(
        parts
            .media
            .iter()
            .all(|u| u.convert == MediaConvert::LinkedinImage)
    );
    let plan = full(parts);
    check(&plan).unwrap();
    assert_eq!(plan.v, PLAN_VERSION_PARTS);
    let steps = &plan.segments[0].steps;
    assert_eq!(
        names(steps),
        ["image0", "imagePut0", "image1", "imagePut1", "post"]
    );
    // Nothing before the post creates anything people see.
    assert!(steps[..4].iter().all(|s| s.effect == StepEffect::Safe));
    assert_eq!(
        steps[0].request.url,
        "https://api.li.test/rest/images?action=initializeUpload"
    );
    assert_eq!(steps[0].extract["imageUrl0"], "/value/uploadUrl");
    assert_eq!(steps[1].request.method, "PUT");
    assert_eq!(steps[1].request.url, "{{v.imageUrl0}}");
    assert_eq!(steps[1].request.body, Body::media(0));
    assert_eq!(steps[3].request.body, Body::media(1));
    let post = &steps[4];
    assert_eq!(post.effect, StepEffect::Publish);
    assert!(
        post.wait_seconds >= 30,
        "LinkedIn processes the images first"
    );
    let Body::Json { value } = &post.request.body else {
        panic!()
    };
    // A link in a post with pictures stays text, as from this computer.
    assert_eq!(
        *value,
        providers::linkedin::post_payload(
            "abc",
            "two pics https://example.com",
            &[
                json!({"id": "{{v.image0}}", "altText": "alt"}),
                json!({"id": "{{v.image1}}", "altText": "alt"}),
            ]
        )
    );
    assert_eq!(names(&plan.segments[1].steps), ["comment"]);
}

#[test]
fn linkedin_video_goes_up_in_the_parts_linkedin_names_then_waits_until_available() {
    use posta_core::providers::linkedin::Linkedin;
    let li =
        Linkedin::new(HttpClient::default()).with_urls("https://api.li.test", "https://li.test");
    let s = secrets(json!({"accessToken": "tok", "personId": "abc"}));
    let mut p = with_media(post("a", "watch", 0), &["video/mp4"]);
    p.media[0].size = 9_000_000; // three 4 MiB parts
    let parts = li.relay_plan(&input(vec![p], &s)).unwrap();
    assert_eq!(parts.media[0].convert, MediaConvert::None);
    assert!(parts.wait_minutes >= 30);
    let plan = full(parts);
    check(&plan).unwrap();
    assert_eq!(plan.v, PLAN_VERSION_PARTS);
    let steps = &plan.segments[0].steps;
    assert_eq!(
        names(steps),
        [
            "video",
            "part0",
            "part1",
            "part2",
            "finalize",
            "processed",
            "post"
        ]
    );
    assert!(steps[..6].iter().all(|s| s.effect == StepEffect::Safe));
    let Body::Json { value } = &steps[0].request.body else {
        panic!()
    };
    assert_eq!(
        value["initializeUploadRequest"]["fileSizeBytes"],
        "{{media.0.size}}"
    );
    assert_eq!(
        steps[0].extract["url2"],
        "/value/uploadInstructions/2/uploadUrl"
    );
    assert_eq!(
        steps[0].extract["last2"],
        "/value/uploadInstructions/2/lastByte"
    );
    let part = &steps[2];
    assert_eq!(
        (part.request.method.as_str(), part.request.url.as_str()),
        ("PUT", "{{v.url1}}")
    );
    assert_eq!(
        part.request.body,
        Body::Media {
            index: 0,
            range: Some(MediaRange {
                first: "{{v.first1}}".into(),
                last: "{{v.last1}}".into()
            })
        }
    );
    assert!(part.extract_headers["etag1"].unquote);
    let Body::Json { value } = &steps[4].request.body else {
        panic!()
    };
    assert_eq!(
        value["finalizeUploadRequest"]["uploadedPartIds"],
        json!(["{{v.etag0}}", "{{v.etag1}}", "{{v.etag2}}"])
    );
    let processed = &steps[5];
    assert_eq!(processed.request.method, "GET");
    assert_eq!(
        processed.request.url,
        "https://api.li.test/rest/videos/{{v.video|uri}}"
    );
    let poll = processed.poll.as_ref().unwrap();
    assert_eq!(poll.until, Match::any_of("/status", &["AVAILABLE"]));
    assert_eq!(
        poll.fail_if,
        Some(Match::any_of("/status", &["PROCESSING_FAILED"]))
    );
    let Body::Json { value } = &steps[6].request.body else {
        panic!()
    };
    assert_eq!(value["content"]["media"]["id"], "{{v.video}}");
}

#[test]
fn linkedin_carousels_text_links_and_big_videos_stay_on_this_computer_with_their_reason() {
    use posta_core::providers::linkedin::Linkedin;
    let li = Linkedin::new(HttpClient::default());
    let s = secrets(json!({"accessToken": "tok", "personId": "abc"}));
    let mut c = with_media(post("a", "slides", 0), &["image/jpeg", "image/png"]);
    c.settings = json!({"post_as_images_carousel": true});
    assert_eq!(
        li.relay_plan(&input(vec![c], &s)).unwrap_err(),
        messages::Msg::RelayLinkedinCarousel.to_string()
    );
    let mut v = with_media(post("a", "big", 0), &["video/mp4"]);
    v.media[0].size = providers::linkedin::RELAY_MAX_VIDEO + 1;
    assert!(
        li.relay_plan(&input(vec![v], &s))
            .unwrap_err()
            .contains("LinkedIn")
    );
    // Without a bucket the relay can't send the pictures.
    let mut no_bucket = input(vec![with_media(post("a", "pic", 0), &["image/jpeg"])], &s);
    no_bucket.media = Err("no bucket".into());
    assert_eq!(li.relay_plan(&no_bucket).unwrap_err(), "no bucket");
    let e = li
        .relay_plan(&input(vec![post("a", "read https://example.com/x", 0)], &s))
        .unwrap_err();
    assert_eq!(e, messages::Msg::RelayLinkedinLink.to_string());
    // A link in a reply is plain text in a comment, as from this computer.
    li.relay_plan(&input(
        vec![post("a", "one", 0), post("b", "see https://example.com", 0)],
        &s,
    ))
    .unwrap();
    // A sign-in without a member id can't be sent anywhere.
    let s = secrets(json!({"accessToken": "tok"}));
    assert!(
        li.relay_plan(&input(vec![post("a", "one", 0)], &s))
            .is_err()
    );
}

// ------------------------------------------------------------- Pinterest

fn pinterest_plan(p: &Pinterest, mimes: &[&str], change: impl Fn(&mut RelayPost)) -> Plan {
    let s = secrets(json!({
        "accessToken": "at", "refreshToken": "rt",
        "app": {"client_id": "cid", "client_secret": "csec"}
    }));
    let mut one = with_media(post("a", "Sour and soft.", 0), mimes);
    one.settings = json!({"board": "9001", "title": "Lemon cake", "link": ""});
    change(&mut one);
    let plan = full(p.relay_plan(&input(vec![one], &s)).unwrap());
    check(&plan).unwrap();
    assert!(plan.v <= 3, "no relay update is needed: {}", plan.v);
    plan
}

fn json_body(s: &Step) -> &Value {
    match &s.request.body {
        Body::Json { value } => value,
        other => panic!("{other:?}"),
    }
}

#[test]
fn pinterest_picture_plan() {
    let p = Pinterest::new(HttpClient::default());
    let plan = pinterest_plan(&p, &["image/jpeg"], |_| ());
    let steps = &plan.segments[0].steps;
    assert_eq!(names(steps), ["pin"]);
    assert_eq!(steps[0].effect, StepEffect::Publish);
    assert_eq!(steps[0].request.url, "https://api.pinterest.com/v5/pins");
    assert_eq!(
        *json_body(&steps[0]),
        json!({
            "board_id": "9001", "title": "Lemon cake", "description": "Sour and soft.",
            "alt_text": "alt",
            "media_source": {"source_type": "image_url", "url": "{{media.0.url}}"}
        })
    );
    assert_eq!(
        plan.segments[0].release.url,
        "https://www.pinterest.com/pin/{{v.id}}/"
    );
    // The app's secret goes in the header; the sign-in only in the lease.
    let Auth::Lease { refresh, .. } = &plan.auth else {
        panic!("Pinterest needs a lease")
    };
    assert_eq!(refresh.url, "https://api.pinterest.com/v5/oauth/token");
    assert_eq!(
        refresh.headers,
        [("Authorization".into(), "Basic {{secret.basic}}".into())]
    );
    assert_eq!(plan.secrets["basic"], "Y2lkOmNzZWM=");
    let text = serde_json::to_string(&plan).unwrap();
    assert!(!text.contains("\"rt\"") && !text.contains("\"at\""));
}

#[test]
fn pinterest_carousel_plan() {
    let p = Pinterest::new(HttpClient::default());
    let s = secrets(json!({
        "accessToken": "at", "refreshToken": "rt",
        "app": {"client_id": "cid", "client_secret": "csec"}
    }));
    let mut one = with_media(post("a", "x", 0), &["image/png", "image/webp"]);
    one.settings = json!({"board": "9001"});
    let parts = p.relay_plan(&input(vec![one], &s)).unwrap();
    // Pinterest lists JPEG and PNG only.
    let how: Vec<_> = parts.media.iter().map(|m| m.convert).collect();
    assert_eq!(how, [MediaConvert::None, MediaConvert::Jpeg]);
    let plan = full(parts);
    check(&plan).unwrap();
    assert!(plan.v <= 3);
    assert_eq!(
        json_body(&plan.segments[0].steps[0])["media_source"],
        json!({
            "source_type": "multiple_image_urls",
            "items": [{"url": "{{media.0.url}}"}, {"url": "{{media.1.url}}"}]
        })
    );
}

#[test]
fn pinterest_video_plan() {
    let p = Pinterest::new(HttpClient::default());
    let plan = pinterest_plan(&p, &["video/mp4"], |p| p.media[0].thumbnail_ms = Some(4200));
    let steps = &plan.segments[0].steps;
    assert_eq!(names(steps), ["register", "upload", "processed", "pin"]);
    let safe = |s: &Step| s.effect == StepEffect::Safe;
    assert!(steps[..3].iter().all(safe));
    assert_eq!(steps[3].effect, StepEffect::Publish);
    assert_eq!(steps[1].request.url, "{{v.upload_url}}");
    assert!(steps[1].request.headers.is_empty(), "no sign-in");
    let Body::Multipart { parts } = &steps[1].request.body else {
        panic!()
    };
    let fields: Vec<_> = parts.iter().map(|p| &*p.name).collect();
    assert_eq!(
        fields,
        [
            "Content-Type",
            "key",
            "policy",
            "x-amz-algorithm",
            "x-amz-credential",
            "x-amz-date",
            "x-amz-security-token",
            "x-amz-signature",
            "file"
        ]
    );
    assert_eq!(steps[2].poll.as_ref().unwrap().runs, 30);
    assert_eq!(
        json_body(&steps[3])["media_source"],
        json!({
            "source_type": "video_id", "media_id": "{{v.media_id}}",
            "cover_image_key_frame_time": 4
        })
    );
    // A picture chosen as the cover wins over the frame.
    let plan = pinterest_plan(&p, &["video/mp4"], |p| {
        p.media[0].cover = Some("image/png".into())
    });
    assert_eq!(
        json_body(&plan.segments[0].steps[3])["media_source"],
        json!({
            "source_type": "video_id", "media_id": "{{v.media_id}}",
            "cover_image_url": "{{media.1.url}}"
        })
    );
}

#[test]
fn pinterest_video_over_40_mb_stays_here() {
    let p = Pinterest::new(HttpClient::default());
    let s = secrets(json!({
        "accessToken": "at", "refreshToken": "rt",
        "app": {"client_id": "cid", "client_secret": "csec"}
    }));
    let mut one = with_media(post("a", "x", 0), &["video/mp4"]);
    one.settings = json!({"board": "9001"});
    one.media[0].size = 40 * 1024 * 1024 + 1;
    let e = p.relay_plan(&input(vec![one], &s)).unwrap_err();
    assert!(e.contains("40 MB"), "{e}");
}

#[test]
fn pinterest_test_area_plan_uses_the_test_address() {
    let p = Pinterest::sandbox(HttpClient::default());
    let plan = pinterest_plan(&p, &["image/jpeg"], |_| ());
    let text = serde_json::to_string(&plan).unwrap();
    assert!(text.contains("https://api-sandbox.pinterest.com/v5/oauth/token"));
    assert!(text.contains("https://api-sandbox.pinterest.com/v5/pins"));
    assert!(!text.contains("https://api.pinterest.com"));
}
