# Releasing

## Automatic (preferred)

Bump `version` in `Cargo.toml`, merge to `main`, then push a tag `vX.Y.Z` on that commit (or run
the **release** workflow by hand with the tag). `.github/workflows/release.yml` builds Marathon on
an Apple Silicon runner, uploads the tarball, DMG and checksums to the GitHub release, then
publishes Homebrew, crates.io, npm and PyPI. Each publish needs its repo secret
(`HOMEBREW_TAP_TOKEN`, `CARGO_REGISTRY_TOKEN`, `NPM_TOKEN`, `PYPI_API_TOKEN`, each optionally with a
`_MARATHON_APP` suffix, which wins); without one, that job is skipped with a warning naming the secret.
npm and PyPI prefer Trusted Publishing (OIDC, no token): PyPI needs a trusted publisher for
project `marathon-mac`, owner `abe238`, repo `marathon`, workflow `release.yml`, no environment;
npm needs one token for the first publish, then a trusted publisher for the same workflow, after
which the token can be deleted. Re-running is safe: anything already published is skipped.

## By hand

Run on the Mac that builds Marathon, from a clean `main`. The repo must be public so the
release downloads work for everyone.

1. Bump `version` in `Cargo.toml` (and nothing else; the recipes copy it everywhere).
2. `just release`: builds and signs `Marathon.app`, uploads
   `Marathon-macos-arm64.tar.gz`, `Marathon.dmg` (from `just dmg`) and their `.sha256` files
   to a GitHub release `vX.Y.Z`, and writes
   `dist/marathon.rb`.
3. Homebrew: copy `dist/marathon.rb` to `Formula/marathon.rb` in `abe238/homebrew-tap`.
4. `just publish-crates` (crates.io, `cargo install marathon-cli`).
5. `just publish-npm` (npm, `npx marathon-mac`).
6. `just publish-pypi` (PyPI, `uvx marathon-mac`).
7. The site serves `site/install.sh`; it always fetches the latest release, so it needs no
   change.

Every installer downloads the same release file and checks its SHA-256 before using it.
Names: `marathon-cli` on crates.io (plain `marathon` is taken), `marathon-mac` on npm and
PyPI (`marathon` and `marathon-cli` are taken there).
