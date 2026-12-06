---
title: CI, Taskfile and hooks
applyTo: ".github/workflows/**,Taskfile.dist.yaml,**/Taskfile.dist.yaml,.pre-commit-config.yaml"
summary: Keep task ci, ci.yml and the hooks in sync. Pin each action and use least privilege.
---

# CI, Taskfile and hooks stay in sync

- The `ci` task in `Taskfile.dist.yaml` mirrors the jobs in `.github/workflows/ci.yml`. If
  a change adds, removes or renames a CI job, or changes its flags, make the same change to
  `task ci` and to the task that it calls. Apply this rule in the other direction too. Flag
  each difference in review.
- Local hooks in `.pre-commit-config.yaml` call Taskfile tasks. The hooks must not contain
  copies of the commands.
- Pin each `uses:` to a full 40-character commit SHA, with a `# vX.Y.Z` comment. Reject tag
  refs and branch refs.
- The workflow sets `permissions: {}` at the top. Each job sets the least privilege that it
  needs. Each `actions/checkout` sets `persist-credentials: false`.
- Do not use `pull_request_target`. Do not put `${{ github.event.* }}` or other untrusted
  expressions directly in `run:`. Pass them through `env:`.
- CI jobs in `ci.yml`: `branch`, `fmt`, `clippy` (also no_std and wasm32), `style`, `doc`,
  `test` (Linux, macOS, Windows), `coverage`, `deny`, `msrv`, `semver`, `fuzz`, `web`. Jobs
  that build the CLI install `libasound2-dev` first, because cpal and midir link ALSA.
- `security.yml` (SARIF, SBOM) and `pages.yml` (web app deploy) are CI-only. They have no
  task in `task ci`.
- `scripts/check-branch.sh` is the single definition of the allowed branch names. The
  Taskfile, the hook and the CI `branch` job use it.
- If a new job must pass before a merge, also add it to branch protection. Say this in the
  PR.
