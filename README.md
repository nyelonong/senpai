<div align="center">

# 先輩 senpai

**Every agent needs a senpai.**

Review your coding agent’s real diff or plan in a local browser. The agent waits for your decision, and approval covers exactly the state you reviewed.

https://github.com/user-attachments/assets/ca54d78c-e9fb-4deb-b499-7c11f3181977

</div>

## Install

```sh
curl -fsSL https://raw.githubusercontent.com/nyelonong/senpai/main/install.sh | sh
senpai skill install
```

The installer checks the package’s SHA-256 checksum and puts `senpai` in
`~/.local/bin`. It supports macOS and Linux on ARM64 and x86_64. Run it again to
update, then check it with `senpai --version`. Senpai needs Git and a local
browser, not Node or Python. The skill supports Claude Code, Codex, Pi, and
Antigravity.

## Quick start

Ask your agent: *“When you're done, ask me to review the diff with senpai.”*
Or run this yourself from a Git repository with uncommitted changes:

```sh
senpai review --criterion "Check this change and its tests" --repo "$(pwd -P)"
```

Comment on any line and choose **Approve**, **Request changes**, or **Return to
planning**. After approval, run `senpai commit --message "..."`: it commits exactly
what you approved. If the reviewed state changes, review it again.

## Guided Diff

When the agent supplies a guide, open **Guided** to explore the same diff with
more context:

- **Mermaid diagrams** explain a changed flow, call sequence, or state transition.
  Use **Play** or **Step** when the guide includes a highlighted path.
- **Before-and-after screenshots** compare the same UI interaction side by side.
  Choose **Enlarge comparison** for a closer look. The agent supplies the local
  captures; senpai does not take screenshots automatically.

Both are optional. The real diff, line comments, and approval checks are the
same in either tab.

## Review a document

```sh
senpai review-doc --criterion "Check this plan before implementation" --doc "$PWD/plan.md"
```

Read the rendered Markdown and leave comments anchored to source lines.
Use `senpai verify-doc` to check the approval before relying on it.

## Reference

The [technical reference](https://github.com/nyelonong/senpai/blob/main/REFERENCE.md)
covers install options, review scope, guide examples, the inbox, Rex and Tern,
and recovery. See [GitHub Releases](https://github.com/nyelonong/senpai/releases)
for downloads and release notes.

Code: [MIT](LICENSE). Third-party terms: [NOTICE](NOTICE). The film and its
assets have [separate credits and terms](https://github.com/nyelonong/senpai/blob/main/REFERENCE.md#license-and-assets).
