# Installing GridFlow

Leer en español: [es/INSTALAR.md](es/INSTALAR.md)

How to install the app on your computer. To share the books with other people through a server, somebody also has to follow the [server guide](DEPLOYMENT.md); everybody else only installs the app.

- [Which file](#which-file)
- [Windows](#windows)
- [Mac](#mac)
- [Linux: AppImage](#linux-appimage)
- [Ubuntu and Debian](#ubuntu-and-debian)
- [Arch Linux](#arch-linux)
- [Check the file you downloaded](#check-the-file-you-downloaded)
- [The first start](#the-first-start)
- [Your data](#your-data)
- [Updating](#updating)
- [Removing GridFlow](#removing-gridflow)
- [Nobody can sign in](#nobody-can-sign-in)

## Which file

Download it only from the [releases of the project](https://github.com/DanielS0720/GridFlow/releases/latest), under **Assets**. In the names, `<version>` is a number such as `0.3.0`.

| System | File |
|---|---|
| Windows 10 or 11, 64 bits, Intel or AMD | `GridFlow-<version>-win-x64.msi` |
| Mac with Apple Silicon (M1 or later), macOS 11 or later | `GridFlow-<version>-macos-arm64.dmg` |
| Mac with an Intel processor, macOS 11 or later | `GridFlow-<version>-macos-x64.dmg` |
| Ubuntu 22.04, Debian 12 or later, Intel or AMD | `gridflow_<version>_amd64.deb` |
| Any other recent Linux, Intel or AMD | `GridFlow-<version>-linux-x64.AppImage` |

To know which Mac you have, open the Apple menu → **About This Mac**: it says **Chip** (Apple Silicon) or **Processor** (Intel). There is no app for Linux on ARM.

The other files are not for installing by hand. The `.nupkg`, `.json` and `.minisig` ones are what the app downloads to update itself, `gridflow-api-…` is the server, `gridflow-bin-…` is the recipe for Arch, and `libfuse-…` and `appimage-type2-runtime-…` are source code of a part of the AppImage.

GridFlow is free and does not pay Microsoft or Apple to sign it. That is why Windows and macOS warn you the first time that they do not know who made it. The steps below say how to go on. Do it only with a file from the address above.

## Windows

1. Open the `.msi` file.
2. If a blue window says **Windows protected your PC**, press **More info** and then **Run anyway**.
3. Follow the installer. It asks for no folder and no administrator password: it installs GridFlow only for your user.
4. At the end, leave the box that launches GridFlow ticked. Later you find it in the Start menu as **GridFlow App**.

If there is no **Run anyway**, Windows 11 may have **Smart App Control** turned on. It blocks programs that are not signed, and Microsoft gives no way to allow only one. It can be turned off in the Windows Security app, under App & browser control, but that takes a protection away from the whole computer: decide it with whoever takes care of it. On a computer of a company, the administrator may have blocked such programs too.

## Mac

1. Open the `.dmg` file and drag **GridFlow** onto **Applications**.
2. Open GridFlow from Applications. macOS says that it cannot check it and does not open it. Press **Done**, not **Move to Trash**.
3. Open **System Settings → Privacy & Security**, scroll down to the message about GridFlow and press **Open Anyway**. The button is there for about an hour after you tried to open the app; if it is not, try to open it again.
4. Confirm with **Open** and type the password of your Mac.

It is only needed once. Always copy the app to Applications: from inside the `.dmg` it cannot update itself.

## Linux: AppImage

One file that runs on most distributions and updates itself. Put it in a folder of yours, with a name without the version, because an update replaces the file and keeps its name:

```sh
mkdir -p ~/Applications
mv ~/Downloads/GridFlow-*-linux-x64.AppImage ~/Applications/GridFlow.AppImage
chmod +x ~/Applications/GridFlow.AppImage
~/Applications/GridFlow.AppImage
```

It adds nothing to the menu of applications. If it says that it cannot find `fusermount` or FUSE, install the package `fuse3` of your distribution, or start it with `--appimage-extract-and-run` at the end of the last line.

It was tested on Fedora and Debian 12.

## Ubuntu and Debian

In the folder of the downloaded file:

```sh
sudo apt install ./gridflow_*_amd64.deb
```

The `./` is needed. GridFlow is then in the menu of applications, and in the terminal as `gridflow`. This package does not update itself: see [Updating](#updating). It was tested on Ubuntu 22.04 and 24.04 and on Debian 12.

## Arch Linux

Each release has the recipe of the package `gridflow-bin`, which installs the same program as the `.deb`. If it is in the AUR, use your usual way. If it is not there yet, make the package with the file `gridflow-bin-<version>.PKGBUILD` of the release, in an empty folder:

```sh
mv gridflow-bin-*.PKGBUILD PKGBUILD
makepkg -si
```

The recipe was tested on Arch.

## Check the file you downloaded

This is optional, and shows whether the download is damaged. Download `SHA256SUMS` from the same release to the same folder, and open a terminal there.

On Windows, in PowerShell. It must answer `True`; change the name for the one of your file:

```powershell
$file = 'GridFlow-0.3.0-win-x64.msi'
(Select-String -Path SHA256SUMS -SimpleMatch $file).Line.Split(' ')[0] -eq (Get-FileHash $file).Hash
```

On a Mac:

```sh
shasum -a 256 --ignore-missing -c SHA256SUMS
```

On Linux:

```sh
sha256sum --ignore-missing -c SHA256SUMS
```

The line of your file must end in `OK`. If not, delete the file and download it again. It does not prove who made the file: whoever could change it on that page could change the list too. The updates that the app downloads by itself do have a signature, which the app always checks.

## The first start

GridFlow asks where the books are:

- **On this computer:** press **Use this computer**, and create the business with its name, your user and your password. It needs no internet and no account anywhere.
- **On a server:** type the address you were given, such as `https://gridflow.example.com`, press **Connect** and sign in with your user.

**Keep your password safe.** No e-mail can get it back. In a business with several owners, one can set a new password for another; it is a good idea to have two.

**Make backups.** On this computer, the books are in a single file, and if the disk breaks they are lost. An owner makes a copy with **Settings → Backup and sessions → Make a backup…**: keep it on another disk or in the cloud. The copy has all your records, so treat it as private.

## Your data

The program and your data are in different places: updating or removing the program does not touch the data.

| | Books and log | Preferences |
|---|---|---|
| Windows | `%LOCALAPPDATA%\GridFlow\data\` | `%LOCALAPPDATA%\GridFlow\config\` |
| Mac | `~/Library/Application Support/GridFlow/` | the same folder |
| Linux | `~/.local/share/gridflow/` | `~/.config/gridflow/` |

- `gridflow.db` holds the books, when they are on this computer. While GridFlow is open there can be files next to it with the same beginning: do not delete or copy them by hand; use **Make a backup…**.
- `gridflow.db.backup-v…` is a copy that GridFlow makes by itself before a new version changes the file. They are not deleted; you can delete the old ones once everything works.
- `gridflow.log` is what the app writes about its own errors, and `gridflow.log.1` the one before. Each has 5 MB at most.
- `prefs.json` holds the language, the mode and the like.

**About** shows these folders, and **Open the log folder** opens the one of the log. The session, and the Banxico token if you use one, are in the secure store of the system (Windows Credential Manager, the Keychain of the Mac, or GNOME Keyring or KWallet on Linux), with the name `GridFlow`.

To keep everything in another folder, start GridFlow with the environment variable `GRIDFLOW_DATA_DIR` set to it.

## Closing

Close GridFlow as any other program. If something that you typed is not recorded, it asks first and names the forms. On a Mac it also asks with Cmd+Q, **Quit** in the Dock and when you log out, which then stops until you answer.

On Windows and Linux, shutting down the computer or signing out of it does not ask: what is recorded is safe, but what is only typed is lost.

## Updating

When it opens, GridFlow looks on GitHub for a new version and, if there is one, shows its number. A copy that updates itself also shows its notes, in the language of the app, with a button to the full ones on GitHub, which are in English; with the `.deb` or on Arch you see the number and the address of the releases on GitHub, where the full notes are. You decide when: nothing is installed without your pressing **Update GridFlow**. You can hide the notice with **×**, turn the search off with **Look for new versions at start** in **My account**, and search at any time with **Look for updates**, below it.

| How you installed it | How it updates |
|---|---|
| Windows (`.msi`) | From the app |
| Mac (`.dmg`), in Applications | From the app |
| AppImage, in a folder of yours | From the app |
| `.deb` | The app tells you. Download the new `.deb` and install it as the first time |
| Arch | The app tells you. Update the package |

A copy that your user cannot replace, such as one on Windows outside your user's own folder, also only tells you: update it the way it was installed.

**Before you update:**

- What is recorded is safe. What is typed in a form and not recorded is lost, and the app says so before it goes on.
- On Windows the update closes every open window of that GridFlow, also the ones with another data folder. Record or finish what you have in them first.
- Make a backup if the books are on this computer. GridFlow also makes a copy by itself when the new version changes the file, but on the same disk. An older version cannot open the books after such a change.
- **If you use a server, the server goes first.** The first two numbers of the app and the server must be the same: 0.3 with 0.3. The app tells you when your server does not work with the new version yet.

**On a Mac**, after an update macOS may ask whether GridFlow may use the information saved in your keychain, because without Apple's signature it sees each version as another program. It is your saved session: type the password of your Mac and press **Always Allow**. If you press **Deny**, you only have to sign in again. macOS may also ask for permission for GridFlow to change apps: it is in **System Settings → Privacy & Security → App Management**. The update was tested on the Macs of GitHub, where nobody is in front to see these questions, so they may look a little different.

If an update fails, the version you had stays. You can always download the new one and install it over the old one, as the first time; the data stays.

## Removing GridFlow

First make a backup if the books are on this computer. Sign out in the app too, so that no session is left saved.

| System | How |
|---|---|
| Windows | **Settings → Apps → Installed apps → GridFlow App → Uninstall** |
| Mac | Move **GridFlow** from Applications to the Trash |
| AppImage | Delete the file |
| Ubuntu and Debian | `sudo apt remove gridflow` |
| Arch | `sudo pacman -Rns gridflow-bin` |

**Your data stays**, so that you can install GridFlow again and go on where you were.

**To delete the data too**, close GridFlow and delete the folders of [Your data](#your-data). **This deletes the books of this computer for ever.** If the books are on a server, only your preferences and the log are there. What is in the secure store is deleted there: look for `GridFlow`.

An update can leave its downloads in `~/Library/Caches/velopack/GridFlowApp` on a Mac and `~/.cache/gridflow/updates` on Linux. You can delete them at any time with GridFlow closed.

## Nobody can sign in

If the books are on a server, see [its guide](DEPLOYMENT.md#forgot-the-owners-password).

If they are on this computer and there is another owner, that owner signs in and sets a new password in **Users**. If no owner can, the command `reset-owner` of the program `gridflow-api` does it. That program is only published for Linux:

1. Close GridFlow and make a copy of `gridflow.db` and of the files next to it that begin the same.
2. Download `gridflow-api-<version>-linux-x64.tar.gz`, of the same version as your app, and unpack it.
3. Run it on the file of the books, with your user name instead of `maria`:

```sh
GRIDFLOW_DATABASE_URL="sqlite://$HOME/.local/share/gridflow/gridflow.db" ./gridflow-api reset-owner maria
```

It asks for the new password twice, of 10 to 128 characters. **On Windows and on a Mac** there is no published program for this: somebody with [Rust](https://rustup.rs) can run it from the source code, as [the API page](API.md#forgot-the-owner-password) says, or do it on a Linux computer with a copy of the file.
