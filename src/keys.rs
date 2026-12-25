//! A key of another shape passes, so a text without a match is not proven safe.

use std::sync::LazyLock;

use fancy_regex::Regex;

const SHAPES: &[&str] = &[
    r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY",
    r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b",
    r"\bgh[pousr]_[A-Za-z0-9]{36}",
    r"\bgithub_pat_[A-Za-z0-9_]{22}",
    r"\bglpat-[A-Za-z0-9_-]{20}",
    r"\bxox[abeoprs]-[A-Za-z0-9-]{10}",
    r"\bxapp-[A-Za-z0-9-]{10}",
    r"\bsk-[A-Za-z0-9_-]{20}",
    r"\b[rs]k_live_[A-Za-z0-9]{16}",
    r"\bAIza[A-Za-z0-9_-]{35}",
    r"\bGOCSPX-[A-Za-z0-9_-]{20}",
    r"\bya29\.[A-Za-z0-9_-]{20}",
    r"\bnpm_[A-Za-z0-9]{36}",
    r"\bpypi-[A-Za-z0-9_-]{20}",
    r"\bhf_[A-Za-z0-9]{30}",
    r"\btskey-[a-z]+-[A-Za-z0-9]{10}",
    r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10}",
];

static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(&SHAPES.join("|")).expect("the key shapes compile"));

pub(crate) fn has_key(text: &str) -> bool {
    KEY.is_match(text).unwrap_or(true)
}

#[cfg(test)]
mod tests {
    use super::*;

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
