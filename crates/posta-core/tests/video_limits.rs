//! A video over a platform's published size or length is refused while the
//! post is written, not when it is sent.

use std::fs::File;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use posta_core::providers::{
    MediaFile, OutgoingPost, Provider, ProviderRegistry, ValidationContext, check_post,
    http::HttpClient,
};
use posta_core::video_length::video_length;
use serde_json::{Value, json};

fn provider(id: &str) -> Arc<dyn Provider> {
    let all = ProviderRegistry::with_defaults(HttpClient::default());
    all.get(id).unwrap_or_else(|| panic!("no {id}"))
}

fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    b.extend(kind);
    b.extend(body);
    b
}

fn moov(seconds: u32, version: u8) -> Vec<u8> {
    let mut h = vec![version, 0, 0, 0];
    if version == 1 {
        h.extend([0; 16]);
        h.extend(600u32.to_be_bytes());
        h.extend((u64::from(seconds) * 600).to_be_bytes());
    } else {
        h.extend([0; 8]);
        h.extend(600u32.to_be_bytes());
        h.extend((seconds * 600).to_be_bytes());
    }
    h.extend([0; 80]);
    let mut inner = atom(b"free", &[0; 5]);
    inner.extend(atom(b"mvhd", &h));
    atom(b"moov", &inner)
}

/// An MP4 of `size` bytes (sparse: it takes no room) that is `seconds` long.
/// `last`: the header follows the pictures, as cameras write it.
fn mp4(dir: &Path, size: u64, seconds: u32, last: bool) -> PathBuf {
    let path = dir.join(format!("{size}-{seconds}-{last}.mp4"));
    let mut f = File::create(&path).unwrap();
    let mut head = atom(b"ftyp", b"isom\0\0\0\0isom");
    let moov = moov(seconds, 0);
    if !last {
        head.extend(&moov);
    }
    let tail = if last { moov.len() as u64 } else { 0 };
    let data = size - head.len() as u64 - tail;
    // The 64-bit size form, which large files use.
    head.extend(1u32.to_be_bytes());
    head.extend(b"mdat");
    head.extend(data.to_be_bytes());
    f.write_all(&head).unwrap();
    f.set_len(size).unwrap();
    if last {
        f.seek(SeekFrom::Start(size - tail)).unwrap();
        f.write_all(&moov).unwrap();
    }
    path
}

fn check(p: &dyn Provider, path: &Path, settings: Value) -> Result<(), String> {
    let post = OutgoingPost {
        post_id: String::new(),
        content: "Hello".into(),
        media: vec![MediaFile {
            path: path.into(),
            mime: "video/mp4".into(),
            ..Default::default()
        }],
        settings,
    };
    check_post(p, &ValidationContext::default(), &post)
}

const MB: u64 = 1_000_000;

#[test]
fn the_length_is_read_wherever_the_header_is() {
    let d = tempfile::tempdir().unwrap();
    for last in [false, true] {
        let l = video_length(&mp4(d.path(), 5 * MB, 201, last));
        assert_eq!(l.map(|l| l.as_secs()), Some(201), "header last: {last}");
    }
    let long = d.path().join("v1.mp4");
    std::fs::write(&long, moov(4000, 1)).unwrap();
    assert_eq!(video_length(&long).map(|l| l.as_secs()), Some(4000));
}

#[test]
fn a_file_that_does_not_say_has_no_length() {
    let d = tempfile::tempdir().unwrap();
    let cut = moov(10, 0);
    let mut huge = atom(b"moov", &[]);
    huge[..4].copy_from_slice(&u32::MAX.to_be_bytes());
    for (i, bytes) in [
        &b""[..],
        b"not a video at all",
        &cut[..30],
        &[0; 64],
        &huge,
        &moov(0, 0),
    ]
    .iter()
    .enumerate()
    {
        let p = d.path().join(format!("{i}.mp4"));
        std::fs::write(&p, bytes).unwrap();
        assert_eq!(video_length(&p), None, "case {i}");
    }
    assert_eq!(video_length(&d.path().join("missing.mp4")), None);
}

#[test]
fn threads_refuses_what_it_would_not_take() {
    let d = tempfile::tempdir().unwrap();
    let p = provider("threads");
    // The video that was accepted on 22 Dec: 1,057,508,838 bytes.
    let e = check(
        p.as_ref(),
        &mp4(d.path(), 1_057_508_838, 201, true),
        json!({}),
    )
    .unwrap_err();
    assert!(e.contains("1000 MB") && e.contains("1058 MB"), "{e}");
    assert_eq!(
        check(p.as_ref(), &mp4(d.path(), 1000 * MB, 300, true), json!({})),
        Ok(())
    );
    let e = check(p.as_ref(), &mp4(d.path(), 5 * MB, 302, false), json!({})).unwrap_err();
    assert!(e.contains("5 min") && e.contains("5:02"), "{e}");
}

#[test]
fn a_length_posta_cannot_read_is_not_refused() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("odd.mp4");
    std::fs::write(&f, b"odd").unwrap();
    assert_eq!(check(provider("threads").as_ref(), &f, json!({})), Ok(()));
    assert_eq!(
        check(
            provider("threads").as_ref(),
            &d.path().join("gone.mp4"),
            json!({})
        ),
        Ok(())
    );
}

#[test]
fn instagram_reels_and_stories_have_their_own_limits() {
    let d = tempfile::tempdir().unwrap();
    let ps = ["instagram", "instagram-facebook", "instagram-unified"].map(provider);
    let story = json!({"post_type": "story"});
    for p in &ps {
        let p = p.as_ref();
        assert_eq!(
            check(p, &mp4(d.path(), 300 * MB, 900, false), json!({})),
            Ok(())
        );
        assert!(check(p, &mp4(d.path(), 301 * MB, 60, false), json!({})).is_err());
        assert!(check(p, &mp4(d.path(), 5 * MB, 902, false), json!({})).is_err());
        assert_eq!(
            check(p, &mp4(d.path(), 100 * MB, 60, false), story.clone()),
            Ok(())
        );
        assert!(check(p, &mp4(d.path(), 101 * MB, 30, false), story.clone()).is_err());
        assert!(check(p, &mp4(d.path(), 5 * MB, 62, false), story.clone()).is_err());
    }
}

#[test]
fn x_premium_takes_more() {
    let d = tempfile::tempdir().unwrap();
    let premium = json!({"verified": true});
    let big = mp4(d.path(), 600 * MB, 60, false);
    let long = mp4(d.path(), 5 * MB, 1300, false);
    for v in [&big, &long] {
        assert!(check(provider("x").as_ref(), v, json!({})).is_err());
        assert_eq!(check(provider("x").as_ref(), v, premium.clone()), Ok(()));
    }
}

#[test]
fn tiktok_and_linkedin_lengths() {
    let d = tempfile::tempdir().unwrap();
    let limits = |p: &dyn Provider| {
        let post = OutgoingPost {
            post_id: String::new(),
            content: String::new(),
            media: vec![],
            settings: json!({}),
        };
        p.video_limits(&ValidationContext::default(), &post).minutes
    };
    assert_eq!(limits(provider("tiktok").as_ref()), Some(10));
    assert_eq!(limits(provider("linkedin").as_ref()), Some(30));
    let e = check(
        provider("linkedin").as_ref(),
        &mp4(d.path(), 5 * MB, 1900, false),
        json!({}),
    );
    assert!(e.is_err());
}
