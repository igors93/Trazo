## What does this change?

<!-- A short description of the change and why it is needed. -->

Closes #<!-- issue number -->
Roadmap: #<!-- item number, if any -->

## How was it tested?

<!-- Tests added or changed, and what you checked by hand in the app. -->

## Screenshots

<!-- Before and after, for any change people can see. Delete this section otherwise. -->

## Project impact

<!-- Which modelling, engineering, coordination, or review workflow changes? Explain any effect on assumptions, limits, or outputs. -->

## Checklist

- [ ] Findings are concise, with technical inputs and limits available for review
- [ ] No check, limit or refusal is weakened, and no red result can be hidden or turned green without evidence (by a person or an AI assistant)
- [ ] The capability is usable through MCP, not only through the interface
- [ ] `cargo fmt --all`, `cargo clippy --workspace --all-targets --all-features -- -D warnings` and `cargo test --workspace` pass
- [ ] New behaviour has tests, and bug fixes have a test that fails without the fix
- [ ] Interface text follows the current locale; code, comments and documentation are in English
- [ ] Saved project files stay compatible (`#[serde(default)]`, migration tested if needed)
- [ ] Docs updated (README, `docs/`, `CHANGELOG.md`) when behaviour changes
- [ ] New or changed MCP tools are listed in `docs/mcp.md`
