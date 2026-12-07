// L8-WP11a follow-up: a round's terms are linked only when the document matches its pin.
// Written red-first against a check_terms that always answered Matches. The document server is a
// fake `TermsHttp`; no network.

use super::*;

const DOC: &[u8] = b"Citrate public round terms, version 1.";

fn pin(b: &[u8]) -> String {
    format!("0x{}", hex::encode(Sha256::digest(b)))
}

fn terms(url: &str, sha: &str) -> RoundTerms {
    RoundTerms { url: url.into(), sha256: sha.into() }
}

struct Fake(Result<Vec<u8>, String>, std::cell::Cell<usize>);
impl TermsHttp for Fake {
    fn get_terms(&self, _url: &str) -> Result<Vec<u8>, String> {
        self.1.set(self.1.get() + 1);
        self.0.clone()
    }
}
fn serves(b: &[u8]) -> Fake {
    Fake(Ok(b.to_vec()), std::cell::Cell::new(0))
}

const URL: &str = "https://citrate.example/rounds/public-1/terms.pdf";

#[test]
fn no_terms_is_not_published_and_nothing_is_fetched() {
    let f = serves(DOC);
    assert_eq!(check_terms(None, &f), TermsCheck::NotPublished);
    assert_eq!(f.1.get(), 0);
}

#[test]
fn a_document_matching_its_pin_is_linked() {
    let t = terms(URL, &pin(DOC).to_uppercase().replace("0X", "0x"));
    assert_eq!(
        check_terms(Some(&t), &serves(DOC)),
        TermsCheck::Matches { url: URL.into(), sha256: pin(DOC) }
    );
}

#[test]
fn a_document_that_differs_from_its_pin_is_never_linked() {
    let t = terms(URL, &pin(DOC));
    match check_terms(Some(&t), &serves(b"other terms")) {
        TermsCheck::Mismatch { expected, got, .. } => {
            assert_eq!(expected, pin(DOC));
            assert_eq!(got, pin(b"other terms"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_unread_oversized_or_non_https_document_is_unreadable() {
    let t = terms(URL, &pin(DOC));
    let down = Fake(Err("the terms document answered HTTP 404".into()), std::cell::Cell::new(0));
    assert!(matches!(check_terms(Some(&t), &down), TermsCheck::Unreadable { reason, .. } if reason.contains("404")));
    let big = vec![b'a'; MAX_TERMS_BYTES + 1];
    assert!(matches!(check_terms(Some(&terms(URL, &pin(&big))), &serves(&big)), TermsCheck::Unreadable { reason, .. } if reason.contains("larger")));
    let f = serves(DOC);
    assert!(matches!(check_terms(Some(&terms("http://citrate.example/t.pdf", &pin(DOC))), &f), TermsCheck::Unreadable { .. }));
    assert_eq!(f.1.get(), 0, "a non-https address is never fetched");
}

#[test]
fn a_pin_that_is_not_a_sha256_is_refused_before_any_fetch() {
    let f = serves(DOC);
    for bad in ["", "0x1234", "zz".repeat(32).as_str()] {
        assert!(matches!(check_terms(Some(&terms(URL, bad)), &f), TermsCheck::Unreadable { .. }), "{bad}");
    }
    assert_eq!(f.1.get(), 0);
}

#[test]
fn the_wire_shape_is_tagged_camel_case() {
    let v = serde_json::to_value(TermsCheck::Matches { url: URL.into(), sha256: pin(DOC) }).expect("json");
    assert_eq!(v["state"], "matches");
    assert_eq!(v["sha256"], pin(DOC));
    let v = serde_json::to_value(TermsCheck::NotPublished).expect("json");
    assert_eq!(v["state"], "notPublished");
}
