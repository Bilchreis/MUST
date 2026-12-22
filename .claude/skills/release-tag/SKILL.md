---
name: release-tag
description: Tag a merged MUST release pull request and see the Release workflow through to the draft GitHub release. Use after a "Release X.Y.Z" pull request is merged, when the user asks to tag a release, or to continue the release skill.
compatibility: Requires git, cargo and the GitHub CLI (gh) logged in.
---

The second half of a release (`docs/releasing.md`), after the release pull request is
merged.

## 1. Tag

```bash
cargo xtask tag
```

It tags the tip of upstream's `main` with the version of its `Cargo.toml` (`v<version>`)
through the GitHub API, which starts the `Release` workflow. Do not push the tag over
SSH instead: the API needs no SSH key, and a tag created with the `gh` login reliably
starts the workflow.

- "`v<version>` is already tagged": `main`'s version was released already. Check that
  the release pull request really is merged (`gh pr list --state merged --limit 3`);
  if it is, the tag exists and only the workflow (step 2) remains.
- Anything merged after the release pull request ends up in the tag too. If something
  other than the release pull request was merged since, tell the user before tagging.

## 2. Wait for the workflow

```bash
commit=$(gh api repos/Bilchreis/MUST/commits/tags/v<version> --jq .sha)
gh run list --workflow Release --event push --commit "$commit" --json databaseId,status,headBranch
```

Take the run whose `headBranch` is `v<version>`; others may be for another tag on
the same commit. It may take a
few seconds to appear. Wait for that run in the background until it completes, rather than polling in the
foreground. It runs all of CI's checks on the tagged commit, builds the archives for Linux
x86_64 and Windows x86_64 and i686 without a cache, and creates the draft release only if
every check succeeded. The summary of the job "release gate" lists the results.

- Success: `gh release view v<version> --json isDraft,assets` should show a draft with
  three archives, `must-shall-<version>-<target>.zip`/`.tar.gz`.
- Failure: normally there is no draft. But if the job "draft release" itself failed, it may
  have left one without all archives, and one from an earlier run stays: look with
  `gh release view v<version> --json isDraft,assets`, and tell the user that such a draft
  must not be published. Show the failing job's log
  (`gh run view <id> --log-failed | tail -50`) and stop. If the cause is outside the code
  (a download, a runner), `gh run rerun <id> --failed` runs the failed jobs again. A fix
  in the code goes into a new pull request and needs a new version, as the tag stays on
  its commit. Do not move the tag.
- To try the workflow without a tag: `gh workflow run Release --ref <branch>`, a rehearsal
  that never creates a draft.

## 3. Hand back

Do not publish the draft: the maintainer reviews the notes and the files and publishes
it. Report the tag, its commit, the archives and the draft's URL
(`gh release view v<version> --json url`).
