//! What a script or an AI agent needs for platforms with their own fields
//! (YouTube's title, Pinterest's board): see the fields and their choices,
//! check a post, create it, read it back and change it. The channels are
//! put in the database directly, so nothing here signs in or goes online.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const YT: &str = "11111111-1111-4111-8111-111111111111";
const PIN: &str = "22222222-2222-4222-8222-222222222222";
const OAUTH: &str = "33333333-3333-4333-8333-333333333333";

struct T {
    dir: tempfile::TempDir,
    platform: String,
}

impl T {
    fn new() -> Self {
        let t = T {
            dir: tempfile::tempdir().unwrap(),
            platform: "http://127.0.0.1:9".into(),
        };
        t.ok(&["channels", "list"]); // makes the database
        let c = posta_core::db::open(&t.dir.path().join("posta.db")).unwrap();
        for (id, provider) in [(YT, "youtube"), (PIN, "pinterest"), (OAUTH, "mock-oauth")] {
            c.execute(
                "INSERT INTO channels (id, provider, external_id, name, created_at) \
                 VALUES (?1, ?2, ?2, ?2, '2026-12-01T00:00:00Z')",
                [id, provider],
            )
            .unwrap();
        }
        t
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_posta"))
            .args(args)
            .env("POSTA_DATA_DIR", self.dir.path())
            .env("POSTA_ENABLE_MOCK", "1")
            .env("POSTA_SECRETS", "file")
            .env("POSTA_MOCK_OAUTH_URL", &self.platform)
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let o = self.run(args);
        let out = String::from_utf8_lossy(&o.stdout).into_owned();
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(o.status.success(), "{args:?}\n{out}{err}");
        out
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.ok(&[&["--json"], args].concat())).unwrap()
    }

    /// Everything a refused command printed.
    fn refused(&self, args: &[&str]) -> String {
        let o = self.run(args);
        let all = [o.stdout, o.stderr].concat();
        let all = String::from_utf8_lossy(&all).into_owned();
        assert!(!o.status.success(), "{args:?} worked: {all}");
        all
    }

    fn video(&self) -> PathBuf {
        let mut b = vec![0, 0, 0, 24];
        b.extend(b"ftypisom\0\0\x02\0isomiso2");
        b.resize(5000, 7);
        self.file("cake.mp4", &b)
    }

    fn picture(&self) -> PathBuf {
        self.file("cake.png", PNG)
    }

    fn file(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let p = self.dir.path().join(name);
        std::fs::write(&p, bytes).unwrap();
        p
    }
}

/// A 1x1 picture.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

fn soon() -> String {
    (chrono::Utc::now() + chrono::Duration::days(2)).to_rfc3339()
}

/// `post create` for one channel.
fn create<'a>(channel: &'a str, media: &'a str, more: &[&'a str]) -> Vec<&'a str> {
    let mut v = vec!["post", "create", "--channel", channel, "--text", "Sour"];
    v.extend(["--media", media]);
    v.extend(more);
    v
}

#[test]
fn a_youtube_video_is_scheduled_with_its_fields() {
    let t = T::new();
    let (video, at) = (t.video(), soon());
    let set = ["--set", "title=Lemon cake", "--set", "madeForKids=no"];
    let more = [&["--at", &at, "--set", "ai=true"], &set[..]].concat();
    let made = t.json(&create(YT, s(&video), &more));
    assert_eq!(made[0]["status"], "scheduled");
    assert_eq!(
        made[0]["settings"],
        json!({ "title": "Lemon cake", "madeForKids": "no", "ai": true })
    );
}

#[test]
fn a_missing_field_is_refused_and_named() {
    let t = T::new();
    let (video, at) = (t.video(), soon());
    let said = t.refused(&create(YT, s(&video), &["--at", &at]));
    assert!(said.contains("Title"), "{said}");
    assert_eq!(t.json(&["post", "list"]), json!([]));
}

#[test]
fn each_channel_gets_the_fields_it_has() {
    let t = T::new();
    let (video, at) = (t.video(), soon());
    let pin_link = format!("{PIN}:link=https://example.com/a?b=c:d");
    let pin_title = format!("{PIN}:title=A pin");
    let more = [
        "--channel",
        PIN,
        "--at",
        &at,
        "--set",
        "title=Lemon cake",
        "--set",
        "madeForKids=no",
        "--set",
        "board=987654",
        "--set",
        &pin_title,
        "--set",
        &pin_link,
    ];
    let made = t.json(&create(YT, s(&video), &more));
    let of = |ch: &str| {
        let posts = made.as_array().unwrap();
        posts.iter().find(|p| p["channelId"] == ch).unwrap()["settings"].clone()
    };
    assert_eq!(
        of(YT),
        json!({ "title": "Lemon cake", "madeForKids": "no" })
    );
    let link = "https://example.com/a?b=c:d";
    assert_eq!(
        of(PIN),
        json!({ "board": "987654", "title": "A pin", "link": link })
    );
}

#[test]
fn a_field_no_channel_has_is_refused() {
    let t = T::new();
    let pic = t.picture();
    let said = t.refused(&create(PIN, s(&pic), &["--set", "bord=b1"]));
    assert!(
        said.contains("bord") && said.contains("board, title, link"),
        "{said}"
    );
    let other = format!("{YT}:title=x");
    let said = t.refused(&create(PIN, s(&pic), &["--set", &other]));
    assert!(said.contains(YT), "{said}");
    let said = t.refused(&create(YT, s(&pic), &["--set", "ai=maybe"]));
    assert!(said.contains("true or false"), "{said}");
    assert_eq!(t.json(&["post", "list"]), json!([]));
    assert_eq!(
        t.json(&["media", "list"]),
        json!([]),
        "nothing is left behind"
    );
}

#[test]
fn each_channel_can_have_its_own_text() {
    let t = T::new();
    let pic = t.picture();
    let own = format!("{PIN}=For Pinterest");
    let more = ["--channel", OAUTH, "--text-for", &own];
    let made = t.json(&create(PIN, s(&pic), &more));
    let texts: Vec<_> = made
        .as_array()
        .unwrap()
        .iter()
        .map(|p| &p["content"])
        .collect();
    assert_eq!(texts, ["For Pinterest", "Sour"]);
}

#[test]
fn check_says_every_problem_and_saves_nothing() {
    let t = T::new();
    let pic = t.picture();
    let mut args = create(YT, s(&pic), &["--channel", PIN, "--set", "board=987654"]);
    args[1] = "check";
    let o = t.run(&[&["--json"], &args[..]].concat());
    assert!(!o.status.success(), "a problem is an exit code too");
    let v: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["ok"], false, "{v}");
    let (yt, pin) = (&v["channels"][0], &v["channels"][1]);
    assert_eq!((&yt["channelId"], &yt["ok"]), (&json!(YT), &json!(false)));
    assert!(yt["problems"].to_string().contains("Title"), "{v}");
    assert_eq!(
        (&pin["channelId"], &pin["ok"]),
        (&json!(PIN), &json!(true)),
        "{v}"
    );
    assert_eq!(t.json(&["post", "list"]), json!([]));
    assert_eq!(t.json(&["media", "list"]), json!([]));

    let mut args = create(PIN, s(&pic), &["--set", "board=987654"]);
    args[1] = "check";
    assert_eq!(t.json(&args)["ok"], true);
}

#[test]
fn show_tells_the_whole_post() {
    let t = T::new();
    let pic = t.picture();
    let made = t.json(&create(
        PIN,
        s(&pic),
        &["--set", "board=987654", "--set", "title=A pin"],
    ));
    let id = made[0]["id"].as_str().unwrap();
    let v = t.json(&["post", "show", id]);
    assert_eq!(v["id"], id);
    assert_eq!(v["settings"]["title"], "A pin");
    let text = t.ok(&["post", "show", id]);
    for part in [
        "Sour",
        "board: 987654",
        "title: A pin",
        "image/png",
        "draft",
    ] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

#[test]
fn a_scheduled_post_is_changed_field_by_field() {
    let t = T::new();
    let (video, at) = (t.video(), soon());
    let set = [
        "--at",
        &at,
        "--set",
        "title=Lemon",
        "--set",
        "madeForKids=no",
        "--set",
        "tags=a",
    ];
    let made = t.json(&create(YT, s(&video), &set));
    let id = made[0]["id"].as_str().unwrap();
    // One field changes, one goes, the rest stays.
    let v = t.json(&[
        "post",
        "edit",
        id,
        "--set",
        "title=Lemon cake",
        "--unset",
        "tags",
    ]);
    assert_eq!(
        v["settings"],
        json!({ "title": "Lemon cake", "madeForKids": "no" })
    );
    assert_eq!(
        (&v["content"], &v["status"]),
        (&json!("Sour"), &json!("scheduled"))
    );
    assert_eq!(v["media"], made[0]["media"]);

    let later = (chrono::Utc::now() + chrono::Duration::days(9)).to_rfc3339();
    let v = t.json(&["post", "edit", id, "--text", "Sweet", "--at", &later]);
    assert_eq!(v["content"], "Sweet");
    assert_ne!(v["publishAt"], made[0]["publishAt"]);
    assert_eq!(v["settings"]["title"], "Lemon cake");

    // What the platform would refuse is refused, and changes nothing.
    let said = t.refused(&["post", "edit", id, "--unset", "title"]);
    assert!(said.contains("Title"), "{said}");
    assert_eq!(
        t.json(&["post", "show", id])["settings"]["title"],
        "Lemon cake"
    );
    let said = t.refused(&["post", "edit", id]);
    assert!(said.contains("Nothing to change"), "{said}");

    let v = t.json(&["post", "edit", id, "--draft"]);
    assert_eq!(v["status"], "draft");
    let v = t.json(&["post", "edit", id, "--schedule"]);
    assert_eq!(v["status"], "scheduled");
}

#[test]
fn a_video_gets_a_cover_and_a_file_is_used_again() {
    let t = T::new();
    let video = t.json(&["media", "add", s(&t.video())]);
    let cover = t.json(&["media", "add", s(&t.picture())]);
    let (vid, pic) = (video["id"].as_str().unwrap(), cover["id"].as_str().unwrap());
    let v = t.json(&["media", "details", vid, "--cover", pic, "--alt", "A cake"]);
    assert_eq!(
        (&v["thumbnailId"], &v["alt"]),
        (&cover["id"], &json!("A cake"))
    );
    // The library's id in place of a file.
    let made = t.json(&create(YT, vid, &["--set", "title=x"]));
    assert_eq!(made[0]["media"][0]["id"], video["id"]);
    assert_eq!(made[0]["media"][0]["thumbnailId"], cover["id"]);
    assert_eq!(t.json(&["media", "list"]).as_array().unwrap().len(), 2);

    let v = t.json(&["media", "details", vid, "--cover-at", "1.5"]);
    assert_eq!(
        (&v["thumbnailMs"], &v["thumbnailId"]),
        (&json!(1500), &Value::Null)
    );
    assert_eq!(v["alt"], "A cake");
    let v = t.json(&["media", "details", vid, "--no-cover"]);
    assert_eq!(v["thumbnailMs"], Value::Null);
}

#[tokio::test(flavor = "multi_thread")]
async fn settings_lists_the_fields_and_the_accounts_choices() {
    let server = MockServer::start().await;
    let boards = json!({ "data": [{ "id": "b1", "name": "Cakes" }] });
    Mock::given(method("GET"))
        .and(path("/accounts/a1/boards"))
        .respond_with(ResponseTemplate::new(200).set_body_json(boards))
        .mount(&server)
        .await;
    let mut t = T::new();
    t.platform = server.uri();
    let secrets = json!({ OAUTH: { "accessToken": "at", "accountId": "a1" } });
    t.file("secrets.json", secrets.to_string().as_bytes());

    let v = t.json(&["channels", "settings", PIN]);
    assert_eq!(v[0]["key"], "board");
    assert_eq!(v[0]["required"], true);
    let text = t.ok(&["channels", "settings", PIN]);
    assert!(
        text.contains("board") && text.contains("required"),
        "{text}"
    );
    let ask = format!("posta channels settings {PIN} board");
    assert!(text.contains(&ask), "it says how to see the boards: {text}");

    let v = t.json(&["channels", "settings", YT, "privacy"]);
    assert_eq!(v[2]["value"], "private");
    let v = t.json(&["channels", "settings", OAUTH, "board"]);
    assert!(v.is_array() && v.to_string().contains("Cakes"), "{v}");
    let said = t.refused(&["channels", "settings", YT, "title"]);
    assert!(said.contains("any text"), "{said}");
}

#[test]
fn a_draft_can_have_a_planned_time() {
    let t = T::new();
    let (pic, at) = (t.picture(), soon());
    let made = t.json(&create(PIN, s(&pic), &["--draft", "--at", &at]));
    assert_eq!(made[0]["status"], "draft");
    assert!(made[0]["publishAt"].is_string(), "{made}");
    // Now is now: no other time, and not a draft.
    t.refused(&create(PIN, s(&pic), &["--now", "--at", &at]));
    t.refused(&create(PIN, s(&pic), &["--now", "--draft"]));
    let weekly = ["--draft", "--at", &at, "--repeat", "weekly"];
    t.refused(&create(PIN, s(&pic), &weekly));
}
