# Our own setup

Only holds on footprint's own setup (mf, wicket, signed builds).

## Install

Each commit on main is built by CI (`.mf/workflows/build.yml`) and published on mf as version
`<commit>` of the package `fp-main` (`fp`, `fp.sha256`, and `fp.sig` for signed builds), linked
against the glibc of wicket's agent image. Download and verify a build:

```sh
commit=<commit on main>
mf package download fp-main "$commit" fp -o fp
mf package download fp-main "$commit" fp.sig -o fp.sig
python3 scripts/ci/verify-release fp fp.sig --commit "$commit"
```

`scripts/ci/verify-release` works offline (Python 3 standard library only) against the pinned key
`release-signing.pub`, a copy of microforge's `deploy/release-signing.pub`; it checks the
signature, the file's sha256 and name `fp`, and the claims repo `footprint`, ref
`refs/heads/main`, environment `mf-ci` and commit. The script's docstring covers pin rotation
and why `mf release verify` alone is not enough (it prints repo, ref and environment but does not
refuse another repo's signature made with the same key). CI runs `scripts/ci/test-verify-release`
in the format step to check the verifier.
