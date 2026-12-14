// L1-WP20 part c (planset v060, lanes/L1_AGENT_RUNTIME.md WP20): the agent avatar store,
// `<app data>/agent/avatar/<sha256>`. Included as `crate::lanes::l1::agent_avatar::tests`.

use super::*;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR-rest-of-a-small-picture";
const JPEG: &[u8] = b"\xff\xd8\xff\xe0\0\x10JFIF-rest";
const WEBP: &[u8] = b"RIFF\x10\0\0\0WEBPVP8 rest";

fn store(tag: &str) -> (AvatarStore, std::path::PathBuf) {
    let root = std::env::temp_dir().join(format!(
        "citrate-l1-avatar-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("agent").join("avatar");
    (AvatarStore::new(dir), root)
}

fn hex_sha(b: &[u8]) -> String {
    hex::encode(sha2::Sha256::digest(b))
}

#[test]
fn saves_a_picture_under_its_sha256_and_reads_it_back_as_a_data_url() {
    let (s, root) = store("roundtrip");
    for (bytes, mime) in [
        (PNG, "image/png"),
        (JPEG, "image/jpeg"),
        (WEBP, "image/webp"),
    ] {
        let name = s.save(bytes).unwrap();
        assert_eq!(name, hex_sha(bytes));
        assert_eq!(std::fs::read(s.dir().join(&name)).unwrap(), bytes);
        let url = s.data_url(&name).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
        assert_eq!(url, format!("data:{mime};base64,{b64}"));
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn avatar_rejects_non_image_and_over_1mb() {
    let (s, root) = store("reject");
    let svg = b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>";
    let gif = b"GIF89a\x01\0\x01\0";
    let mut big = PNG.to_vec();
    big.resize(MAX_AVATAR_BYTES + 1, 0);
    let mut edge = PNG.to_vec();
    edge.resize(MAX_AVATAR_BYTES, 0);
    for bad in [
        &b""[..],
        &svg[..],
        &gif[..],
        &big[..],
        b"RIFF\x10\0\0\0WAVEfmt ",
    ] {
        assert!(s.save(bad).is_err(), "{} bytes refused", bad.len());
    }
    // Nothing refused leaves a file behind.
    assert!(std::fs::read_dir(s.dir()).map(|d| d.count()).unwrap_or(0) == 0);
    // Exactly 1 MB is still a picture.
    assert_eq!(s.save(&edge).unwrap(), hex_sha(&edge));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn read_refuses_a_name_that_is_not_a_lowercase_sha256() {
    let (s, root) = store("names");
    let good = s.save(PNG).unwrap();
    for bad in [
        "".to_string(),
        "../../etc/passwd".to_string(),
        good.to_uppercase(),
        format!("{good}.png"),
        format!("../avatar/{good}"),
        good[..63].to_string(),
        format!("{}g", &good[..63]),
    ] {
        assert!(s.data_url(&bad).is_err(), "{bad:?}");
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn read_refuses_a_file_whose_bytes_no_longer_match_its_name() {
    let (s, root) = store("tamper");
    let name = s.save(PNG).unwrap();
    // Someone with disk access swaps the file for another picture, or for a script.
    std::fs::write(s.dir().join(&name), JPEG).unwrap();
    assert!(s.data_url(&name).is_err());
    std::fs::write(s.dir().join(&name), b"<svg/>").unwrap();
    assert!(s.data_url(&name).is_err());
    // A name nobody saved is simply absent.
    assert!(s.data_url(&hex_sha(WEBP)).is_err());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn saving_the_same_picture_twice_keeps_one_file() {
    let (s, root) = store("twice");
    let a = s.save(PNG).unwrap();
    let b = s.save(PNG).unwrap();
    assert_eq!(a, b);
    let names: Vec<_> = std::fs::read_dir(s.dir())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, vec![a]);
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn a_saved_picture_is_readable_by_the_member_only() {
    use std::os::unix::fs::PermissionsExt;
    let (s, root) = store("mode");
    let name = s.save(PNG).unwrap();
    let mode = std::fs::metadata(s.dir().join(name))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_upload_is_measured_before_it_is_decoded() {
    let b64 = base64::engine::general_purpose::STANDARD;
    assert_eq!(decode_upload(&b64.encode(PNG)).unwrap(), PNG);
    // Longer text than a 1 MB picture can encode to is refused without decoding it.
    let too_long = "A".repeat(MAX_UPLOAD_B64 + 4);
    assert!(decode_upload(&too_long).unwrap_err().contains("1 MB"));
    assert!(decode_upload("not base64!").is_err());
    // The largest picture still fits.
    let edge = vec![0u8; MAX_AVATAR_BYTES];
    assert_eq!(
        decode_upload(&b64.encode(&edge)).unwrap().len(),
        MAX_AVATAR_BYTES
    );
}
