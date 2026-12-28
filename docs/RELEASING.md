# Releasing a version

For the owner of the project: only the owner creates tags and publishes releases. The agents leave `develop` ready and stop there.

A tag `v0.3.0` on `main` makes GitHub build, test, sign and leave a **draft** of the release. Nobody sees it until you publish it.

- [Once: the signing key](#once-the-signing-key)
- [What must be set on GitHub](#what-must-be-set-on-github)
- [Each release](#each-release)
- [The first release](#the-first-release)
- [After publishing](#after-publishing)
- [The recipe for Arch (AUR)](#the-recipe-for-arch-aur)
- [If the build fails](#if-the-build-fails)
- [A bad release](#a-bad-release)
- [Publishing an older version later](#publishing-an-older-version-later)
- [The key is lost or stolen](#the-key-is-lost-or-stolen)

## Once: the signing key

The app installs an update only if its list carries the signature of your key. The private half signs, and nobody else may have it. The public half goes inside every app, and anyone may see it.

> **Never** put the private key or its password in the repository, a chat, an issue or a message to an agent. The only file you may show is `minisign.pub`.

These commands are for PowerShell on Windows. Do it in a folder **outside** the repository and outside any folder that is synchronized with a cloud, such as OneDrive.

**1. Install [minisign](https://jedisct1.github.io/minisign/)** and open a new PowerShell window, so that it finds the program:

```powershell
winget install --id jedisct1.minisign -e
```

**2. Make the key.** It must be version 2 or later, because of `-E`, which asks for an Ed25519 key: the app accepts no other kind. It asks for a password twice. Use a long one that you use nowhere else:

```powershell
mkdir $HOME\gridflow-key
cd $HOME\gridflow-key
minisign -G -E -p minisign.pub -s minisign.key
```

**3. Keep `minisign.key` and the password in two safe places**, for example a password manager and a USB stick kept in a drawer. Without them you can never publish an update again (see [below](#the-key-is-lost-or-stolen)). GitHub cannot give them back: a secret can be written but not read. Check a copy by making the public half again from it; the second line must be the same as in `minisign.pub`:

```powershell
minisign -R -s minisign.key -p check.pub
Get-Content check.pub, minisign.pub
```

**4. Give both to GitHub,** in the environment `release`. First read [What must be set on GitHub](#what-must-be-set-on-github). The second command asks for the password, so that it does not stay in the history of the terminal:

```powershell
Get-Content -Raw minisign.key | gh secret set MINISIGN_SECRET_KEY --env release --repo DanielS0720/GridFlow
gh secret set MINISIGN_PASSWORD --env release --repo DanielS0720/GridFlow
gh secret list --env release --repo DanielS0720/GridFlow
```

The last one shows the two names, never the values.

**5. Put the public half in the repository.** Copy `minisign.pub` as `packaging/update-key.pub`, and add it with a normal pull request to `develop`. An agent can do it: this file is public. Without it, a tag stops at its first job.

**6. Delete the folder** `gridflow-key` once both copies are in their safe places.

## What must be set on GitHub

Nothing in the repository can replace these two rules, and they must exist **before** the secrets are added. Both exist since 2026-12-27.

| Rule | Where | Why |
|---|---|---|
| The environment `release` accepts only tags `v*` | **Settings → Environments → release → Deployment branches and tags** | Without it, a workflow changed on any branch could read the key |
| Only the owner creates, moves or deletes tags `v*` | **Settings → Rules → Rulesets → release tags: owner only** | A tag on any commit runs the workflow of that commit, with the key |

To check them (only reads):

```sh
gh api repos/DanielS0720/GridFlow/environments/release/deployment-branch-policies --jq '.branch_policies[] | .type + " " + .name'
gh api repos/DanielS0720/GridFlow/rulesets --jq '.[] | .name + ": " + .enforcement'
```

They must show `tag v*` and `release tags: owner only: active`. The agents use your GitHub account today, so the second rule does not stop them: only `AGENTS.md` does.

## Each release

**1. Prepare `develop`** with a small pull request, `chore: release 0.3.0`:

- `Cargo.toml`: the version, in `[workspace.package]`, and `Cargo.lock` with it (any `cargo` command writes it).
- `CHANGELOG.md`: change `Unreleased` for the date of today: `## [0.3.0] - 2027-01-31`. This section becomes the notes of the release and what the app shows to its users. Nothing checks that the word `Unreleased` is gone.
- The version in the examples of `README.md`, `README.es.md`, `docs/DEPLOYMENT.md`, `docs/es/DESPLIEGUE.md`, `docs/INSTALLING.md`, `docs/es/INSTALAR.md`, and in `deploy/.env.example`.

Before 1.0, a change that makes the app and the server incompatible, or that changes the database, raises the second number: 0.3 → 0.4. A version with a hyphen, such as `0.4.0-rc.1`, is one to try: it is published as a pre-release, and no app offers it.

**2. Open the pull request from `develop` to `main`** and wait until it is green. It builds and tests every package without publishing anything, so problems show up here and not in the tag.

```sh
gh pr create --base main --head develop --title "Release v0.3.0"
```

`main` asks for one approval, and nobody can approve their own pull request: merge it with your right as administrator to skip that rule.

**3. Create the tag** on `main`, and push only the tag:

```sh
git fetch origin
git tag -a v0.3.0 origin/main -m "GridFlow 0.3.0"
git push origin v0.3.0
```

**4. Wait for the workflow** `release` in the **Actions** tab. Its first job checks that the tag is the version of `Cargo.toml`, that it is on `main`, that the changelog has its section, and that the public key and the environment are there. Its last one, `draft`, signs, uploads the image of the server and leaves the draft.

**5. Look at the draft** in **Releases**. If its title says `(incomplete: do not publish)`, do not publish it: see [If the build fails](#if-the-build-fails). It must have 24 files besides the source code that GitHub adds:

| Files | Number |
|---|---|
| `.msi`, two `.dmg`, `.AppImage`, `.deb` and two `gridflow-api-…tar.gz` | 7 |
| `GridFlowApp-…-full.nupkg`, what the apps download to update | 4 |
| `releases.….json`, the lists of updates | 4 |
| `releases.….json.minisig`, their signatures | 4 |
| `gridflow-bin-….PKGBUILD` and `.SRCINFO`, for the AUR | 2 |
| `libfuse-….tar.xz` and `appimage-type2-runtime-….tar.gz`, source code that the licence of libfuse asks for | 2 |
| `SHA256SUMS` | 1 |

Check the files and a signature with your public key, in an empty folder:

```sh
gh release download v0.3.0 --repo DanielS0720/GridFlow
sha256sum -c SHA256SUMS
minisign -V -p <repository>/packaging/update-key.pub -m releases.win-x64.json
```

Install at least the package of your own system, following the [installing guide](INSTALLING.md) with its warnings, and open your books, after a backup.

**6. Publish it** with **Edit → Publish release**. From that moment every app offers it to its users. If you want to change the text, do it now: if the `draft` job runs again it makes the draft anew, and your text is lost.

**7. Bring `main` back to `develop`** with a pull request, so that the next release has no conflicts. Do not delete either branch.

## The first release

The workflow was tested with pull requests, which stop before the last part. **These have never run for real, and the first tag is their first time:** the job `draft` with the real key, signing in to the registry of images, uploading the image, making the draft with `gh`, and the job `latest` when you publish. Their scripts were tested with stand-ins for GitHub.

Look at this, in order:

1. In the job `draft`, the step **Sign, and check with the key that the apps trust** ends well: the secret, the password and `packaging/update-key.pub` belong together.
2. The step **Push the image** ends with `ok:` and the two systems, `linux/amd64` and `linux/arm64`.
3. The draft has its 24 files and a title without `incomplete`.
4. **Make the image public.** GitHub creates it private, and then nobody can install the server: your profile → **Packages → gridflow-api → Package settings → Change visibility → Public**. It is needed once. Check it without being signed in: `docker logout ghcr.io`, and then `docker pull ghcr.io/daniels0720/gridflow-api:0.3.0`.
5. After publishing, the job `latest` ends well, and `docker pull ghcr.io/daniels0720/gridflow-api:latest` works.
6. The links of the README download the files.

No app has updated itself from GitHub yet either: the tests used a server of their own. The second release is the first time, so install the first one on a computer and watch it update.

## After publishing

- The job `latest` moves the image `latest` to the new version. It does not run for a pre-release.
- Update your own server with the [server guide](DEPLOYMENT.md#update), backup first, before the apps.
- Upload the recipe to the AUR, below.

## The recipe for Arch (AUR)

The AUR is the collection of recipes that the users of Arch share. Each release has the recipe of `gridflow-bin` ready, but you upload it, with your own account. **Do it after publishing:** it downloads the `.deb` from the public release, and checks it with the SHA-256 of that exact file.

The first time, create an account on <https://aur.archlinux.org>, add your public SSH key to it, and read its rules for submitting packages: nobody has checked the recipe against them yet. Uploading has not been tried either. On an Arch system:

```sh
git clone ssh://aur@aur.archlinux.org/gridflow-bin.git
cd gridflow-bin
VERSION=0.3.0
URL=https://github.com/DanielS0720/GridFlow/releases/download/v$VERSION
curl -fL -o PKGBUILD "$URL/gridflow-bin-$VERSION.PKGBUILD"
curl -fL -o .SRCINFO "$URL/gridflow-bin-$VERSION.SRCINFO"
makepkg -si
git add PKGBUILD .SRCINFO
git commit -m "Update to $VERSION"
git push
```

`makepkg -si` builds and installs it, to see that it works before you share it. The name and e-mail of the commit are public: set the ones you want with `git config` in that folder.

## If the build fails

- **A job of macOS never starts, or is cancelled without a reason:** GitHub sometimes has no Mac free. **Re-run failed jobs.**
- **A job goes over its time limit:** a new stable version of Rust empties the cache, and the first run builds everything. Run it again; do not raise the limit.
- **`draft` says that `MINISIGN_SECRET_KEY` or `MINISIGN_PASSWORD` is missing:** add them and run only that job again, within 7 days, which is how long the packages are kept. This is only noticed at the end, on purpose: no other job may see the key.
- **`draft` fails later, or the draft is `incomplete`:** run that job again. It deletes the draft and makes a new one.
- **The code itself has a problem, and nothing is published:** fix it through `develop` and `main`. Then either use the next number, or delete the draft and the tag, and create the tag again on the new commit.

```sh
gh release delete v0.3.0 --repo DanielS0720/GridFlow
git push origin :refs/tags/v0.3.0
git tag -d v0.3.0
```

**Never move or delete the tag of a published version.**

## A bad release

**Publish a fixed version with a higher number**, such as 0.3.1. The apps offer it as any other update.

**Never replace a file of a published release.** Its SHA-256 is in the signed list, in `SHA256SUMS` and in the recipe of the AUR: the apps would refuse it. The workflow refuses to touch a published version too.

While you prepare the fix, you can stop more people from getting the bad one: edit the release, tick **Set as a pre-release**, and check that the one before has the **Latest** mark. Who already installed it stays on it: the app never goes back to an older version, and an older one may not open the books. Then write in the notes what is wrong. The image `latest` does not go back by itself; see the command below.

For something urgent, start a branch `hotfix/…` from `main`, and merge it into `main` and into `develop`.

## Publishing an older version later

Suppose that you publish 0.2.9 after 0.3.0, to fix something for those who stay on 0.2.

- In the draft, **untick Set as the latest release**. The apps look only at the one with that mark.
- **The image `latest` moves to 0.2.9 anyway:** the job `latest` follows whatever was published last. Put it back at once, signed in to `ghcr.io` with a token that can write packages:

```sh
docker buildx imagetools create --tag ghcr.io/daniels0720/gridflow-api:latest ghcr.io/daniels0720/gridflow-api:0.3.0
```

The [server guide](DEPLOYMENT.md) uses the exact number and never `latest`, so only those who chose `latest` by themselves are affected: their server could go back to a version that cannot open its database. This command has not been tried yet.

## The key is lost or stolen

**Lost** (the file, or its password). The installed apps accept no other key, so they can never update themselves again. Make a new key, change the secrets and `packaging/update-key.pub`, publish a version, and tell everybody to download it and install it by hand over the old one, once. Their data stays.

**Stolen, or you suspect it.** Whoever has it and also manages to publish on this repository could send a program of theirs to every app. The key alone is not enough: the apps look only at the releases of this repository. At once:

1. Change the password of your GitHub account, close its other sessions, check its two-factor sign-in, and delete the tokens you do not know. Look for releases, tags and secrets that you did not make.
2. Make a new key, as in [Once](#once-the-signing-key), and put its public half in `packaging/update-key.pub`.
3. Publish a version **signed with the old key** that carries the new public half: the installed apps trust only the old one. The workflow does not do this as it is, because it checks the signature with the same `update-key.pub` that goes inside the apps, and stops. It needs a change for that one release; ask for it and review it well.
4. Then replace the two secrets by the ones of the new key. From the next version on, everything is signed with it. Who skipped the version in between has to install by hand.

If you cannot trust the old key at all, do as if it was lost.

To change only the password of the key, `minisign -C -s minisign.key` is enough: the key is the same. Write the two secrets again after it.
