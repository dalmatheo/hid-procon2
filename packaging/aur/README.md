# AUR Packaging

Two independent AUR packages are maintained from this repository:

- `hid-procon2`: builds from the tagged GitHub source tarball (`cargo build --release --frozen`)
- `hid-procon2-bin`: installs the prebuilt `x86_64` binary tarball from GitHub Releases

## GitHub Actions Setup

Configure the following secrets in GitHub Settings -> Secrets and variables -> Actions:

- `AUR_SSH_PRIVATE_KEY`: Ed25519 or RSA private key whose public key is registered on your AUR account
- `AUR_USERNAME`: git commit author name for AUR pushes (optional, defaults to `dalmatheo`)
- `AUR_EMAIL`: git commit author email (optional, defaults to `<github-actor>@users.noreply.github.com`)

Create the empty `hid-procon2` and `hid-procon2-bin` package repositories on `aur.archlinux.org` before enabling automatic pushes. If `AUR_SSH_PRIVATE_KEY` is not set, releases still publish to GitHub and skip the AUR push cleanly.
