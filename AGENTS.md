# AGENTS.md: VidFox

Guidance for coding agents (Codex, Claude Code and others). Read first:
`docs/DEVELOPMENT.md` (build, layout, playback memory, power), then the
series notes in `../nx-zoo/AGENTS.md` (Switch pitfalls shared by all apps:
focus safety, idle rendering, quitting, TLS, crash debugging).

- The app ships no content sources: users enter a Kazumi rule repo and a 采集站
  subscription. Do not add built-in sources, site names or URLs.
- Offline first: favourites and downloads must work with no network.
- Vendored borealis patches live in `patches/`; re-apply after updating borealis.
- Keep `CHANGELOG.md` (Unreleased section) and `docs/DEVELOPMENT.md` up to date
  with every user-visible change or hard-won lesson.
- Releases go through `../nx-zoo/tools/release.sh VidFox`.
