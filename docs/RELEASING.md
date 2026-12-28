# Releasing a version

For the owner of the project: only the owner creates tags and publishes releases. The agents leave `develop` ready and stop there.

A tag `v0.3.0` on `main` makes GitHub build, test, sign and leave a **draft** of the release. Nobody sees it until you publish it.

The blocks of the signing key are for PowerShell. All the others are for Git Bash, which comes with Git for Windows, or for Linux: PowerShell does not have `sha256sum`, and its `curl` can be another program.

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

**3. Keep `minisign.key` and the password in two safe places**, for example a USB stick kept in a drawer, and a password manager that takes files. Without them you can never publish an update again (see [below](#the-key-is-lost-or-stolen)), and GitHub cannot give them back: a secret can be written but not read. Copy the file straight from this folder to each place. Until step 6 it must not pass through a synchronized folder: that is often the case of the Desktop, Documents and sometimes Downloads.

**Then check each copy, and not the file of this folder.** For the USB stick, here `E:`, type the password as you stored it, not from memory. It must answer `True`:

```powershell
minisign -R -s E:\minisign.key -p check-usb.pub
(Get-Content check-usb.pub)[1] -ceq (Get-Content minisign.pub)[1]
```

For the password manager, take the file out of it again, into a new folder here, and check that one, with the password copied from the manager:

```powershell
mkdir from-manager
# Save the file of the manager as from-manager\minisign.key
minisign -R -s from-manager\minisign.key -p check-manager.pub
(Get-Content check-manager.pub)[1] -ceq (Get-Content minisign.pub)[1]
```

If one is not `True`, or `minisign` gives an error, that copy or its password is no good: make it and check it again.

**4. Give both to GitHub,** in the environment `release`. First read [What must be set on GitHub](#what-must-be-set-on-github). The second command asks for the password, so that it does not stay in the history of the terminal:

```powershell
Get-Content -Raw minisign.key | gh secret set MINISIGN_SECRET_KEY --env release --repo DanielS0720/GridFlow
gh secret set MINISIGN_PASSWORD --env release --repo DanielS0720/GridFlow
gh secret list --env release --repo DanielS0720/GridFlow
```

The last one shows the two names, never the values.

**5. Put the public half in the repository.** Copy `minisign.pub` as `packaging/update-key.pub`, and add it with a normal pull request to `develop`. An agent can do it: this file is public. Without it, a tag stops at its first job.

**6. Delete the folder,** but only if both checks of step 3 answered `True`: from here on, those copies are the only ones. This does not go through the recycle bin:

```powershell
cd $HOME
Remove-Item -Recurse gridflow-key
```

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

They must show `tag v*` and `release tags: owner only: active`. The first job of a tag checks only that the environment is limited to names that you chose, and not to which. The agents use your GitHub account today, so the second rule does not stop them: only `AGENTS.md` does.

## Each release

**1. Prepare `develop`** with a small pull request, `chore: release 0.3.0`:

- `Cargo.toml`: the version, in `[workspace.package]`, and `Cargo.lock` with it (any `cargo` command writes it).
- `CHANGELOG.md`: change `Unreleased` for the date of today: `## [0.3.0] - 2027-01-31`. This section becomes the text of the release on GitHub. The tag is refused if the title does not end in a date like that one.
- `packaging/notes/0.3.0.md`: what the app shows before it updates. Two parts, `## Español` and `## English`, each with 3 to 5 bullets for a person who uses the app: one line that starts with `- ` for each, and no other marks, links or titles. The app shows the part of its language and adds a button to the full notes. No package is built, and the tag is refused, without this file or with an empty part. To read it as the packages will have it: `bash scripts/release-notes.sh 0.3.0 app`.
- The version in the examples of `README.md`, `README.es.md`, `docs/DEPLOYMENT.md`, `docs/es/DESPLIEGUE.md`, `docs/INSTALLING.md`, `docs/es/INSTALAR.md`, and in `deploy/.env.example`.

Before 1.0, a change that makes the app and the server incompatible, or that changes the database, raises the second number: 0.3 → 0.4. A version with a hyphen, such as `0.4.0-rc.1`, is one to try: it is published as a pre-release, and no app offers it, except one that is itself a version to try.

**2. Open the pull request from `develop` to `main`** and wait until it is green. It builds and tests every package without publishing anything, so problems show up here and not in the tag.

```sh
gh pr create --base main --head develop --title "Release v0.3.0"
```

`main` asks for one approval, and nobody can approve their own pull request: merge it with your right as administrator to skip that rule. **Choose Create a merge commit**, not Squash: a squash makes one new commit that `develop` does not have, and the two branches drift apart.

**Then look whether `develop` is still there.** The repository deletes the branch of a pull request when it is merged, and here that branch is `develop`. It is the default branch, so GitHub should keep it, but nobody has checked. This must print one line:

```sh
git ls-remote --heads origin develop
```

If it prints nothing, bring it back at its last commit, with the number of the pull request instead of `NUMBER`. The button **Restore branch** of the pull request does the same:

```sh
SHA=$(gh pr view NUMBER --repo DanielS0720/GridFlow --json headRefOid --jq .headRefOid)
git fetch origin
git push origin "$SHA:refs/heads/develop"
```

**3. Create the tag** on `main`, and push only the tag:

```sh
git fetch origin
git tag -a v0.3.0 origin/main -m "GridFlow 0.3.0"
git push origin v0.3.0
```

**4. Wait for the workflow** `release` in the **Actions** tab. Its first job checks that the tag is the version of `Cargo.toml`, that it is on `main`, that the changelog has its section with a date, that the app has its notes in both languages, and that the public key and the environment are there. Its last one, `draft`, signs, uploads the image of the server and leaves the draft.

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

**7. Bring `main` back to `develop`** with a pull request, also with **Create a merge commit**, so that the next release has no conflicts. Make it from a branch of its own, because GitHub deletes the branch of the pull request:

```sh
git fetch origin
git push origin origin/main:refs/heads/chore/main-into-develop
gh pr create --base develop --head chore/main-into-develop --title "chore: merge main (v0.3.0) back into develop"
```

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

- The job `latest` moves the image `latest` to the new version, if GitHub marks that release as **Latest**. It does not run for a pre-release.
- Update your own server with the [server guide](DEPLOYMENT.md#update), backup first, before the apps.
- Upload the recipe to the AUR, below.

## The recipe for Arch (AUR)

The AUR is the collection of recipes that the users of Arch share. Each release has the recipe of `gridflow-bin` ready, but you upload it, with your own account. **Do it after publishing:** it downloads the `.deb` from the public release, and checks it with the SHA-256 of that exact file.

The first time, create an account on <https://aur.archlinux.org>, add your public SSH key to it, and read its rules for submitting packages: nobody has checked the recipe against them yet. **None of these commands has been tried.** The AUR takes only the branch `master`, and `init.defaultBranch` is for a new repository, which is still empty, to start on it. On an Arch system:

```sh
git -c init.defaultBranch=master clone ssh://aur@aur.archlinux.org/gridflow-bin.git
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

Suppose that you publish 0.3.9 after 0.4.0, to fix something for those who stay on 0.3. None of this has been tried. (For 0.2 it is not possible: its code does not have this workflow.)

- **The commit of 0.3.9 has to be on `main` first**, or the first job refuses the tag. Start a branch from the tag of the last 0.3, with the fix, the version and the changelog, and merge it into `main` with **Create a merge commit**. It will have conflicts: keep what `main` has, so that `main` stays on 0.4. Then put the tag on the commit that has the version 0.3.9, and not on the merge: `git tag -a v0.3.9 <commit>`.
- In the draft, **untick Set as the latest release**. The apps look only at the one with that mark.
- The image `latest` stays on 0.4: the job `latest` only moves it to the release with that mark. If you left the mark on 0.3.9 by mistake, give it back to 0.4.0 in its release, and move the image, signed in to `ghcr.io` with a token that can write packages:

```sh
docker buildx imagetools create --tag ghcr.io/daniels0720/gridflow-api:latest ghcr.io/daniels0720/gridflow-api:0.4.0
```

The [server guide](DEPLOYMENT.md) uses the exact number and never `latest`, so only those who chose `latest` by themselves would notice. This command has not been tried yet.

## The key is lost or stolen

**Lost** (the file, or its password). The installed apps accept no other key, so they can never update themselves again. Make a new key, change the secrets and `packaging/update-key.pub`, publish a version, and tell everybody to download it and install it by hand over the old one, once. Their data stays. The workflow accepts it, and warns in the draft that no installed app will.

**Stolen, or you suspect it.** Whoever has it and also manages to publish on this repository could send a program of theirs to every app. The key alone is not enough: the apps look only at the releases of this repository. At once:

1. Change the password of your GitHub account, close its other sessions, check its two-factor sign-in, and delete the tokens you do not know. Look for releases, tags and secrets that you did not make.
2. Make a new key and keep it safe, with **steps 1 to 3 only** of [Once](#once-the-signing-key). Do not give it to GitHub yet: that would replace the old one, which the next step still needs.
3. Publish a version **signed with the old key** that carries the new public half in `packaging/update-key.pub`: the installed apps trust only the old one. Leave the secrets as they are. The workflow accepts the old key in this version only: it compares with the `update-key.pub` of the highest version that is published. **Read the draft:** at its end it must say that it is signed with the OLD key. If it says NEW, do not publish it, because no app would accept it. Delete that paragraph and publish.
4. Then replace the two secrets by the ones of the new key, with step 4 of [Once](#once-the-signing-key), and delete the folder as in step 6. From the next version on, everything is signed with it: if you forget, the workflow stops, as it no longer accepts the old one. Who skipped the version in between has to install by hand.
5. **Publish the next version soon**, even if it changes little. Until then, the version of step 3 finds its own list on GitHub, which has the old signature that it no longer accepts. So who looks for updates by hand reads that GridFlow could not confirm that the new version is genuine. Nothing is wrong and nothing is installed, but it alarms, and more so while people hear of a stolen key: say it in the notes of that version.

The job `draft` stops if it cannot read which key the installed apps trust (`packaging/published-key.sh`). Run it again. None of this has run with a real release: the scripts were tested with throwaway keys.

If you cannot trust the old key at all, do as if it was lost.

To change only the password of the key, `minisign -C -s minisign.key` is enough: the key is the same. Write the two secrets again after it.
