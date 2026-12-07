//! Check that the compatibility guide points to existing repository paths.

use std::{fs, path::Path};

#[test]
fn compatibility_document_links_to_existing_paths() {
    let guide = Path::new(env!("CARGO_MANIFEST_DIR")).join("../COMPATIBILITY.md");
    let markdown = fs::read_to_string(&guide).expect("read COMPATIBILITY.md");
    let root = guide.parent().unwrap();

    // The guide uses inline links with bare destinations.
    let mut local_links = 0;
    for (start, _) in markdown.match_indices("](") {
        let (destination, _) = markdown[start + 2..]
            .split_once(')')
            .expect("closing parenthesis for Markdown link");
        let path = destination.split('#').next().unwrap();
        let has_url_scheme = path.split_once(':').is_some_and(|(scheme, _)| {
            scheme.starts_with(|ch: char| ch.is_ascii_alphabetic())
                && scheme
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'-' | b'.'))
        });
        if !path.is_empty() && !path.starts_with("//") && !has_url_scheme {
            local_links += 1;
            assert!(
                root.join(path).exists(),
                "COMPATIBILITY.md links to missing path: {destination}"
            );
        }
    }
    assert!(local_links > 0, "guide should link to local evidence paths");
}
