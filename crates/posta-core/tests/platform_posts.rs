//! Each provider's listing of the account's posts, live edits and their
//! refusals, and TikTok's lookup of a provisional id (addition 0.18),
//! against local mock servers. Every server also answers the publish
//! endpoints with `expect(0)`: none of these paths may publish.

use std::sync::Arc;

use posta_core::providers::bluesky::Bluesky;
use posta_core::providers::facebook::{Facebook, Hosts};
use posta_core::providers::http::HttpClient;
use posta_core::providers::instagram::Instagram;
use posta_core::providers::instagram_facebook::InstagramFacebook;
use posta_core::providers::linkedin::Linkedin;
use posta_core::providers::mastodon::Mastodon;
use posta_core::providers::threads::Threads;
use posta_core::providers::tiktok::TikTok;
use posta_core::providers::x::X;
use posta_core::providers::{
    OutgoingPost, PROVISIONAL, Provider, ProviderContext, ProviderError, Release, ReleaseCheck,
    Secrets,
};
use posta_core::*;
use serde_json::{Value, json};
use wiremock::matchers::{body_json, header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn http() -> HttpClient {
    HttpClient::new(Arc::new(RecordingSleeper::new()))
}

fn ctx() -> ProviderContext {
    ProviderContext::new(http())
}

fn secrets(v: Value) -> Secrets {
    v.as_object().unwrap().clone()
}

fn ok(v: Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(v)
}

fn out(text: &str) -> OutgoingPost {
    OutgoingPost {
        post_id: "p1".into(),
        content: text.into(),
        media: Vec::new(),
        settings: json!({}),
    }
}

fn release(id: &str, meta: Value) -> Release {
    Release {
        id: id.into(),
        url: String::new(),
        meta,
    }
}

/// Any POST to `p` fails the test when the server is dropped.
async fn never_post(s: &MockServer, p: &str) {
    Mock::given(method("POST"))
        .and(path(p))
        .respond_with(ResponseTemplate::new(500))
        .expect(0)
        .mount(s)
        .await;
}

// ------------------------------------------------------------- Mastodon

async fn mastodon() -> (MockServer, Mastodon, Secrets) {
    let s = MockServer::start().await;
    never_post(&s, "/api/v1/statuses").await;
    let sec = secrets(json!({ "instanceUrl": s.uri(), "accessToken": "tok" }));
    (s, Mastodon::new(http()), sec)
}

#[tokio::test]
async fn mastodon_lists_statuses_as_plain_text() {
    let (s, p, sec) = mastodon().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/accounts/verify_credentials"))
        .and(header("authorization", "Bearer tok"))
        .respond_with(ok(json!({ "id": "42" })))
        .mount(&s)
        .await;
    Mock::given(method("GET"))
        .and(path("/api/v1/accounts/42/statuses"))
        .and(query_param("exclude_reblogs", "true"))
        .and(query_param("exclude_replies", "true"))
        .and(query_param("limit", "20"))
        .respond_with(ok(json!([{
            "id": "111",
            "url": "https://m.example/@me/111",
            "content": "<p>Hello <a href=\"https://x.co\">world</a></p>",
            "created_at": "2026-06-01T12:00:00.000Z",
            "media_attachments": [{ "preview_url": "https://m.example/t.jpg" }]
        }])))
        .mount(&s)
        .await;
    assert!(p.platform_posts().available);
    let got = p.recent_posts(&ctx(), &sec, 20).await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, "111");
    assert_eq!(got[0].url, "https://m.example/@me/111");
    assert_eq!(got[0].text, "Hello world");
    assert_eq!(got[0].created_at, Some(common_t("2026-06-01T12:00:00Z")));
    assert_eq!(
        got[0].media_thumb.as_deref(),
        Some("https://m.example/t.jpg")
    );
}

#[tokio::test]
async fn mastodon_says_when_the_token_cannot_read() {
    let (s, p, sec) = mastodon().await;
    Mock::given(method("GET"))
        .and(path("/api/v1/accounts/verify_credentials"))
        .respond_with(
            ResponseTemplate::new(403)
                .set_body_json(json!({ "error": "This action is outside the authorized scopes" })),
        )
        .mount(&s)
        .await;
    let err = p.recent_posts(&ctx(), &sec, 20).await.unwrap_err();
    assert!(
        matches!(&err, ProviderError::BadBody(m) if m.contains("did not let Posta read")),
        "{err:?}"
    );
}

#[tokio::test]
async fn mastodon_changes_a_status_once() {
    let (s, p, sec) = mastodon().await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/statuses/111"))
        .and(body_json(json!({ "status": "New words" })))
        .respond_with(ok(json!({ "id": "111" })))
        .expect(1)
        .mount(&s)
        .await;
    let info = p.live_edit();
    assert!(info.available && info.replies);
    p.edit_live(
        &ctx(),
        &sec,
        &release("111", Value::Null),
        &out("New words"),
    )
    .await
    .unwrap();
}

#[tokio::test]
async fn mastodon_edit_with_an_unclear_answer_is_not_sent_again() {
    let (s, p, sec) = mastodon().await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/statuses/111"))
        .respond_with(ResponseTemplate::new(502))
        .expect(1)
        .mount(&s)
        .await;
    let err = p
        .edit_live(&ctx(), &sec, &release("111", Value::Null), &out("x"))
        .await
        .unwrap_err();
    assert!(matches!(err, ProviderError::Unknown(_)), "{err:?}");
}

#[tokio::test]
async fn mastodon_without_edit_support_says_so() {
    let (s, p, sec) = mastodon().await;
    Mock::given(method("PUT"))
        .and(path("/api/v1/statuses/111"))
        .respond_with(ResponseTemplate::new(404).set_body_json(json!({ "error": "Not found" })))
        .expect(1)
        .mount(&s)
        .await;
    let err = p
        .edit_live(&ctx(), &sec, &release("111", Value::Null), &out("x"))
        .await
        .unwrap_err();
    assert!(
        matches!(&err, ProviderError::BadBody(m) if m.contains("Mastodon 3.5")),
        "{err:?}"
    );
}

fn common_t(s: &str) -> chrono::DateTime<chrono::Utc> {
    chrono::DateTime::parse_from_rfc3339(s)
        .unwrap()
        .with_timezone(&chrono::Utc)
}

// -------------------------------------------------------------- Bluesky

#[tokio::test]
async fn bluesky_lists_own_posts_from_the_public_appview() {
    let s = MockServer::start().await;
    never_post(&s, "/xrpc/com.atproto.repo.createRecord").await;
    Mock::given(method("GET"))
        .and(path("/xrpc/app.bsky.feed.getAuthorFeed"))
        .and(query_param("actor", "did:plc:me"))
        .and(query_param("filter", "posts_no_replies"))
        .respond_with(ok(json!({ "feed": [
            { "post": {
                "uri": "at://did:plc:me/app.bsky.feed.post/3abc",
                "cid": "bafy1",
                "author": { "did": "did:plc:me", "handle": "me.bsky.social" },
                "record": { "text": "Launch day", "createdAt": "2026-06-01T12:00:00.000Z" },
                "embed": { "images": [{ "thumb": "https://cdn.example/t.jpg" }] }
            }},
            // A repost of someone else's post: not the account's own.
            { "reason": { "$type": "app.bsky.feed.defs#reasonRepost" }, "post": {
                "uri": "at://did:plc:other/app.bsky.feed.post/9zz",
                "author": { "did": "did:plc:other", "handle": "o.bsky.social" },
                "record": { "text": "Not mine" }
            }}
        ]})))
        .mount(&s)
        .await;
    let p = Bluesky::new(http())
        .with_appview(&s.uri())
        .with_app_url("https://bsky.example");
    let sec = secrets(json!({ "did": "did:plc:me", "service": s.uri() }));
    let got = p.recent_posts(&ctx(), &sec, 20).await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].id, "at://did:plc:me/app.bsky.feed.post/3abc");
    assert_eq!(
        got[0].url,
        "https://bsky.example/profile/me.bsky.social/post/3abc"
    );
    assert_eq!(got[0].text, "Launch day");
    assert_eq!(got[0].meta["cid"], "bafy1");
    assert_eq!(
        got[0].media_thumb.as_deref(),
        Some("https://cdn.example/t.jpg")
    );
    // No edit on Bluesky: refused without a request.
    assert!(!p.live_edit().available);
    assert!(
        p.edit_live(&ctx(), &sec, &release("at://x", Value::Null), &out("x"))
            .await
            .is_err()
    );
}

// -------------------------------------------------------------------- X

#[tokio::test]
async fn x_lists_posts_with_a_cost_note_and_cannot_edit() {
    let s = MockServer::start().await;
    never_post(&s, "/2/tweets").await;
    Mock::given(method("GET"))
        .and(path("/2/users/u1/tweets"))
        .and(header("authorization", "Bearer tok"))
        .and(query_param("exclude", "replies,retweets"))
        .and(query_param("max_results", "5"))
        .respond_with(ok(json!({
            "data": [{
                "id": "1800", "text": "Hello X", "created_at": "2026-06-01T12:00:00.000Z",
                "attachments": { "media_keys": ["3_1"] }
            }],
            "includes": { "media": [{ "media_key": "3_1", "url": "https://pbs.example/1.jpg" }] }
        })))
        .expect(1)
        .mount(&s)
        .await;
    let p = X::new(http(), &s.uri(), &s.uri());
    let info = p.platform_posts();
    assert!(info.available);
    assert!(info.cost_note.unwrap().contains("charges"));
    let sec = secrets(json!({ "accessToken": "tok", "userId": "u1", "username": "me" }));
    let got = p.recent_posts(&ctx(), &sec, 3).await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].url, "https://x.com/me/status/1800");
    assert_eq!(
        got[0].media_thumb.as_deref(),
        Some("https://pbs.example/1.jpg")
    );
    assert!(!p.live_edit().available);
}

// ------------------------------------------------------------- LinkedIn

#[tokio::test]
async fn linkedin_cannot_list_but_changes_a_post_once() {
    let s = MockServer::start().await;
    never_post(&s, "/rest/posts").await;
    Mock::given(method("POST"))
        .and(path("/rest/posts/urn%3Ali%3Ashare%3A7"))
        .and(header("x-restli-method", "PARTIAL_UPDATE"))
        .and(header("authorization", "Bearer tok"))
        .and(body_json(
            json!({ "patch": { "$set": { "commentary": "New \\(words\\)" } } }),
        ))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&s)
        .await;
    let p = Linkedin::new(http()).with_urls(&s.uri(), &s.uri());
    let info = p.platform_posts();
    assert!(!info.available);
    assert_eq!(info.permissions, ["r_member_social"]);
    let edit = p.live_edit();
    assert!(edit.available && !edit.replies);
    let sec = secrets(json!({ "accessToken": "tok" }));
    p.edit_live(
        &ctx(),
        &sec,
        &release("urn:li:share:7", Value::Null),
        &out("New (words)"),
    )
    .await
    .unwrap();
    // A comment is not changed.
    assert!(
        p.edit_live(
            &ctx(),
            &sec,
            &release("urn:li:comment:(urn:li:share:7,9)", Value::Null),
            &out("x"),
        )
        .await
        .is_err()
    );
}

// ------------------------------------------------------------- Facebook

fn facebook(s: &MockServer) -> Facebook {
    Facebook::new(
        http(),
        Hosts {
            www: s.uri(),
            graph: s.uri(),
            graph_video: s.uri(),
        },
        "https://bounce.example",
    )
}

#[tokio::test]
async fn facebook_lists_page_posts_and_changes_a_feed_post() {
    let s = MockServer::start().await;
    never_post(&s, "/v27.0/page1/feed").await;
    never_post(&s, "/v27.0/page1/photos").await;
    Mock::given(method("GET"))
        .and(path("/v27.0/page1/published_posts"))
        .and(query_param("access_token", "ptok"))
        .respond_with(ok(json!({ "data": [{
            "id": "page1_55", "message": "Open today",
            "created_time": "2026-06-01T12:00:00+0000",
            "permalink_url": "https://www.facebook.com/page1/posts/55",
            "full_picture": "https://fb.example/p.jpg"
        }]})))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/v27.0/page1_55"))
        .and(query_param("access_token", "ptok"))
        .and(body_json(json!({ "message": "Open until 6" })))
        .respond_with(ok(json!({ "success": true })))
        .expect(1)
        .mount(&s)
        .await;
    let p = facebook(&s);
    let sec = secrets(json!({ "accessToken": "ptok", "pageId": "page1" }));
    let got = p.recent_posts(&ctx(), &sec, 20).await.unwrap();
    assert_eq!(got[0].id, "page1_55");
    assert_eq!(got[0].created_at, Some(common_t("2026-06-01T12:00:00Z")));
    assert_eq!(got[0].url, "https://www.facebook.com/page1/posts/55");
    p.edit_live(
        &ctx(),
        &sec,
        &release("page1_55", Value::Null),
        &out("Open until 6"),
    )
    .await
    .unwrap();
    // A video (no Page post id) is refused without a request.
    assert!(
        p.edit_live(&ctx(), &sec, &release("9876", Value::Null), &out("x"))
            .await
            .is_err()
    );
}

// ------------------------------------------------------------ Instagram

#[tokio::test]
async fn instagram_lists_media_on_both_sign_in_routes_and_cannot_edit() {
    let s = MockServer::start().await;
    never_post(&s, "/v27.0/ig1/media").await;
    never_post(&s, "/v27.0/ig1/media_publish").await;
    let body = json!({ "data": [
        { "id": "m1", "caption": "Sunset", "media_type": "IMAGE",
          "media_url": "https://ig.example/m1.jpg", "permalink": "https://www.instagram.com/p/A/",
          "timestamp": "2026-06-01T12:00:00+0000" },
        { "id": "m2", "media_type": "VIDEO", "media_url": "https://ig.example/m2.mp4",
          "thumbnail_url": "https://ig.example/m2.jpg", "permalink": "https://www.instagram.com/reel/B/",
          "timestamp": "2026-06-01T13:00:00+0000" }
    ]});
    Mock::given(method("GET"))
        .and(path("/v27.0/ig1/media"))
        .respond_with(ok(body))
        .mount(&s)
        .await;
    let direct = Instagram::new(http(), "https://bounce.example").with_base(&s.uri());
    let sec = secrets(json!({ "accessToken": "tok", "userId": "ig1", "username": "me" }));
    let got = direct.recent_posts(&ctx(), &sec, 20).await.unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0].text, "Sunset");
    assert_eq!(
        got[0].media_thumb.as_deref(),
        Some("https://ig.example/m1.jpg")
    );
    assert_eq!(
        got[1].media_thumb.as_deref(),
        Some("https://ig.example/m2.jpg")
    );
    assert!(!direct.live_edit().available);

    let via_fb = InstagramFacebook::new(
        http(),
        Hosts {
            www: s.uri(),
            graph: s.uri(),
            graph_video: s.uri(),
        },
        "https://bounce.example",
    );
    let got = via_fb.recent_posts(&ctx(), &sec, 20).await.unwrap();
    assert_eq!(got[1].url, "https://www.instagram.com/reel/B/");
    assert!(!via_fb.live_edit().available);
}

// -------------------------------------------------------------- Threads

#[tokio::test]
async fn threads_lists_posts_and_cannot_edit() {
    let s = MockServer::start().await;
    never_post(&s, "/v1.0/t1/threads").await;
    never_post(&s, "/v1.0/t1/threads_publish").await;
    Mock::given(method("GET"))
        .and(path("/v1.0/t1/threads"))
        .and(query_param("access_token", "tok"))
        .respond_with(ok(json!({ "data": [
            { "id": "th1", "text": "Morning", "timestamp": "2026-06-01T12:00:00+0000",
              "permalink": "https://www.threads.com/@me/post/A", "media_type": "TEXT_POST" },
            { "id": "th0", "media_type": "REPOST_FACADE" }
        ]})))
        .mount(&s)
        .await;
    let p = Threads::new(http()).with_base(&s.uri());
    let sec = secrets(json!({ "accessToken": "tok", "userId": "t1" }));
    let got = p.recent_posts(&ctx(), &sec, 20).await.unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].url, "https://www.threads.com/@me/post/A");
    assert!(!p.live_edit().available);
}

// --------------------------------------------------------------- TikTok

async fn tiktok() -> (MockServer, TikTok, Secrets) {
    let s = MockServer::start().await;
    never_post(&s, "/v2/post/publish/video/init/").await;
    never_post(&s, "/v2/post/publish/inbox/video/init/").await;
    never_post(&s, "/v2/post/publish/content/init/").await;
    let p = TikTok::with_base(http(), &s.uri(), &s.uri());
    let sec = secrets(json!({ "accessToken": "tok", "username": "me" }));
    (s, p, sec)
}

fn tiktok_ok(data: Value) -> ResponseTemplate {
    ok(json!({ "data": data, "error": { "code": "ok", "message": "" } }))
}

#[tokio::test]
async fn tiktok_lists_videos_with_the_statistics_permission() {
    let (s, p, sec) = tiktok().await;
    Mock::given(method("POST"))
        .and(path("/v2/video/list/"))
        .and(body_json(json!({ "max_count": 20 })))
        .respond_with(tiktok_ok(json!({ "videos": [{
            "id": "7300000000000000001", "title": "", "video_description": "Dance #fun",
            "create_time": 1780315200, "cover_image_url": "https://tt.example/c.jpg",
            "share_url": "https://www.tiktok.com/@me/video/7300000000000000001?utm=x"
        }]})))
        .mount(&s)
        .await;
    let info = p.platform_posts();
    assert_eq!(info.permissions, ["video.list"]);
    assert_eq!(info.option.as_deref(), Some("analytics"));
    let got = p.recent_posts(&ctx(), &sec, 50).await.unwrap();
    assert_eq!(got[0].id, "7300000000000000001");
    assert_eq!(
        got[0].url,
        "https://www.tiktok.com/@me/video/7300000000000000001"
    );
    assert_eq!(got[0].text, "Dance #fun");
    assert!(got[0].created_at.is_some());
    assert!(!p.live_edit().available);
}

fn provisional(publish_id: &str) -> Release {
    release(
        publish_id,
        json!({ "publishId": publish_id, "username": "me", PROVISIONAL: true }),
    )
}

#[tokio::test]
async fn tiktok_finds_the_video_id_once_moderation_is_done() {
    let (s, p, sec) = tiktok().await;
    Mock::given(method("POST"))
        .and(path("/v2/post/publish/status/fetch/"))
        .and(body_json(json!({ "publish_id": "v_pub_1" })))
        .respond_with(tiktok_ok(
            json!({ "status": "PUBLISH_COMPLETE", "publicaly_available_post_id": [7300000000000000009u64] }),
        ))
        .expect(1)
        .mount(&s)
        .await;
    let got = p
        .resolve_release(&ctx(), &sec, &provisional("v_pub_1"), &json!({}))
        .await
        .unwrap();
    let ReleaseCheck::Resolved(r) = got else {
        panic!("{got:?}")
    };
    assert_eq!(r.id, "7300000000000000009");
    assert_eq!(
        r.url,
        "https://www.tiktok.com/@me/video/7300000000000000009"
    );
    assert!(r.meta.get(PROVISIONAL).is_none());
}

#[tokio::test]
async fn tiktok_waits_while_there_is_no_id_and_stops_for_private_or_failed_posts() {
    let (s, p, sec) = tiktok().await;
    Mock::given(method("POST"))
        .and(path("/v2/post/publish/status/fetch/"))
        .and(body_json(json!({ "publish_id": "v_pub_2" })))
        .respond_with(tiktok_ok(json!({ "status": "PUBLISH_COMPLETE" })))
        .mount(&s)
        .await;
    Mock::given(method("POST"))
        .and(path("/v2/post/publish/status/fetch/"))
        .and(body_json(json!({ "publish_id": "v_pub_3" })))
        .respond_with(tiktok_ok(
            json!({ "status": "FAILED", "fail_reason": "spam_risk" }),
        ))
        .mount(&s)
        .await;
    let r = p
        .resolve_release(&ctx(), &sec, &provisional("v_pub_2"), &json!({}))
        .await
        .unwrap();
    assert_eq!(r, ReleaseCheck::NotYet);
    let r = p
        .resolve_release(&ctx(), &sec, &provisional("v_pub_3"), &json!({}))
        .await
        .unwrap();
    assert!(matches!(r, ReleaseCheck::Never(m) if m.contains("spam_risk")));
    // Only me: never a public id, and no request.
    let r = p
        .resolve_release(
            &ctx(),
            &sec,
            &provisional("v_pub_4"),
            &json!({ "privacy_level": "SELF_ONLY" }),
        )
        .await
        .unwrap();
    assert!(matches!(r, ReleaseCheck::Never(_)));
}
