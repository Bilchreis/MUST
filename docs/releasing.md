# Releasing

Releases carry the SHALL-named libraries for every platform as downloadable archives.
They are built by the `Release` workflow (`.github/workflows/release.yml`) when a version
tag is pushed, and land in a **draft** release that a maintainer reviews and publishes.

## Steps

Both `cargo xtask` steps need a clean checkout and the [GitHub CLI](https://cli.github.com)
(`gh`) logged in. They read `main` from the public repository over HTTPS, not from your
remote, so the release is always made from upstream's latest `main`.

1. Open the release pull request:

   ```bash
   cargo xtask release patch      # or minor, major, or a version such as 0.3.0
   ```

   This creates the branch `release-v<version>` from upstream's `main`, sets the version
   in `[workspace.package]` of the root `Cargo.toml`, updates `Cargo.lock`, commits,
   pushes the branch to `origin` and opens the pull request. It refuses versions that are
   not newer than `main`'s or that are already tagged. Update the roadmap in
   `docs/roadmap.md` on that branch if needed.
2. Once CI passes, merge the pull request, then tag the merge commit:

   ```bash
   cargo xtask tag
   ```

   This tags the tip of upstream's `main` with its version, prefixed with `v` (e.g.
   `v0.2.1`). It creates the tag through the GitHub API with your `gh` login, so it needs
   no SSH key and starts the workflow. Pushing the tag by hand (`git tag v0.2.1 &&
   git push origin v0.2.1`) works too.
3. The workflow
   - checks that the tag matches the version in `Cargo.toml` (and stops otherwise),
   - runs all checks of CI on the tagged commit (`.github/workflows/checks.yml`): lints,
     docs, the tests on the three platforms, the interoperability checks, and
     `cargo xtask dist` and `cargo xtask check` for `x86_64-unknown-linux-gnu`,
     `x86_64-pc-windows-msvc` and `i686-pc-windows-msvc`, built without a cache,
   - packs each checked `dist/<target>/` folder with the README, `COMPATIBILITY.md` and
     the license files into `must-shall-<version>-<target>.zip` (Windows) or `.tar.gz`
     (Linux),
   - only if every check succeeded, creates a draft release `MUST <version>` with notes
     generated from the merged pull requests and attaches the three archives. A failed,
     cancelled or skipped check, or a tag moved in the meantime, means no draft; the job
     "release gate" lists the results in the run's summary. If the job "draft release"
     itself fails, e.g. while uploading, it can leave a draft without all archives: run it
     again, and do not publish the draft before it succeeded.
4. Open the draft on the repository's Releases page, check the notes and the files,
   and publish it.

## Rehearsal

```bash
gh workflow run Release --ref <branch>
```

runs the same checks and builds the same archives for a branch, but never creates a
draft. The archives are in the run's artifacts, and the summary says how the gate would
have decided.

## Re-running

A check that failed for a reason outside the code (e.g. a download) can be run again with
`gh run rerun <id> --failed`. A fix in the code needs a new version, as the tag stays on
its commit.

Re-running the workflow for the same tag replaces the archives of the draft. Once a
release is published, the workflow refuses to change its files; make a new version
instead.

## Dependencies of the builds

All builds in CI, and `cargo xtask`, use `Cargo.lock` as committed (`--locked`). They fail
if it does not match the manifests, instead of changing it. After editing a `Cargo.toml`,
run `cargo update --workspace` (or any plain `cargo build`) and commit `Cargo.lock` too.

The interoperability checks use a fixed commit each of Frappy and secop-checker (`ref` in
`.github/workflows/checks.yml`) and fixed Python packages. Update them together. With
[uv](https://docs.astral.sh/uv/), from a Frappy checkout at the new commit:

```bash
printf 'pyyaml\nrequests\nrich\n' | uv pip compile --python-version 3.12 \
  --python-platform linux --no-header --no-annotate requirements.txt -
```

prints the new list for `crates/must-server/tests/interop/requirements.txt`; keep the
comment at its top. The first three are what secop-checker needs. CI fails if the list
misses a package.
