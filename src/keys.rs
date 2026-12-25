//! A key of another shape passes, so a text without a match is not proven safe.

use std::sync::LazyLock;

use fancy_regex::Regex;

// `\b` sends fancy-regex to its backtracking engine, which gives up on a long
// text, and a text that it gives up on counts as one with a key.
const SHAPES: &[&str] = &[
    r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY",
    r"(?:^|\W)(?:AKIA|ASIA)[0-9A-Z]{16}(?:\W|$)",
    r"(?:^|\W)gh[pousr]_[A-Za-z0-9]{36}",
    r"(?:^|\W)github_pat_[A-Za-z0-9_]{22}",
    r"(?:^|\W)glpat-[A-Za-z0-9_-]{20}",
    r"(?:^|\W)xox[abeoprs]-[A-Za-z0-9-]{10}",
    r"(?:^|\W)xapp-[A-Za-z0-9-]{10}",
    r"(?:^|\W)sk-[A-Za-z0-9_-]{20}",
    r"(?:^|\W)[rs]k_live_[A-Za-z0-9]{16}",
    r"(?:^|\W)AIza[A-Za-z0-9_-]{35}",
    r"(?:^|\W)GOCSPX-[A-Za-z0-9_-]{20}",
    r"(?:^|\W)ya29\.[A-Za-z0-9_-]{20}",
    r"(?:^|\W)npm_[A-Za-z0-9]{36}",
    r"(?:^|\W)pypi-[A-Za-z0-9_-]{20}",
    r"(?:^|\W)hf_[A-Za-z0-9]{30}",
    r"(?:^|\W)tskey-[a-z]+-[A-Za-z0-9]{10}",
    r"(?:^|\W)eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10}",
];

static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(&SHAPES.join("|")).expect("the key shapes compile"));

pub(crate) fn has_key(text: &str) -> bool {
    KEY.is_match(text).unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_text_without_a_key_is_not_taken_for_one() {
        let long = "a line of cups and mugs for the shop\n".repeat(30_000);
        assert!(!has_key(&long) && !has_key(&long.replace('\n', " ")));
        assert!(has_key(&format!("{long}ghp_{}", "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8")));
    }

    #[test]
    fn a_text_with_a_key_is_found_and_words_that_look_like_one_are_not() {
        let long = "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8";
        for start in ["ghp_", "github_pat_", "glpat-", "xoxb-", "sk-", "sk-ant-", "sk_live_", "AIza", "npm_", "hf_", "tskey-auth-"] {
            assert!(has_key(&format!("the key is `{start}{long}`.")), "{start}");
        }
        assert!(has_key(&format!("AK{}", "IA2B3C4D5E6F7G8H9I")));
        assert!(has_key(&format!("Bearer eyJ{long}.eyJ{long}.{long}")));
        for kind in ["", "RSA ", "OPENSSH ", "ENCRYPTED "] {
            assert!(has_key(&format!("x\r\n-----BEGIN {kind}{}-----\r\n", "PRIVATE KEY")), "{kind}");
        }
        for text in ["", "the task-review-approval-of-each-document", "sk-...", "ghp_<your token>", "-----BEGIN PUBLIC KEY-----", "npm_config_registry"] {
            assert!(!has_key(text), "{text}");
        }
    }
}
