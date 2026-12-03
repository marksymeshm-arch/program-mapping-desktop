# Program Mapping desktop app (Windows)

This project turns the Program Mapping & Gap Analysis Tool (v4.5.16) into an installable Windows app. It uses Tauri 2, which shows the tool in Windows' built-in WebView2 (the Edge engine), so the installer stays small and the tool runs exactly as it does in Edge.

The app adds what a browser can't give a desktop program:

- Native Windows Save and folder dialogs for every file the tool writes (workfiles, Word, Markdown, CSV, SVG, PNG, planner ZIP).
- Auto Save, the remembered workfile folders and the Teams edit lock, all working through those dialogs.
- File access limited to folders and files the user picks. The app can't read or write anywhere else.
- A warning on close when work isn't saved. On close it also runs a last Auto Save and releases a shared edit lock.
- Bundled fonts, so it works offline. Web links open in the default browser.
- A 30-day free trial, then a product key to unlock it. See Licensing below.

## What's in the folder

| Path | What it is |
|---|---|
| `tool/` | The tool HTML. Replace it to update the app (see below). |
| `ui-assets/desktop-bridge.js` | Connects the tool to the Windows dialogs and file access. |
| `ui-assets/fonts/`, `ui-assets/licenses/` | Bundled fonts and their open font licences. |
| `scripts/prepare-ui.mjs` | Builds `dist/` (the app's web content) from the tool. Runs on every build. |
| `scripts/set-version.mjs` | Sets the version number in all three config files. |
| `src-tauri/src/lib.rs` | The app: window, dialogs, file commands and access checks, with unit tests. |
| `src-tauri/tauri.conf.json` | Name, version, publisher, icons and installer settings. |
| `src-tauri/icons/` | App icons, made from `icon-source/app-icon.png`. |
| `src-tauri/src/license.rs` | Product key checks and the trial, with unit tests. |
| `src-tauri/license-config.json` | Your public key, trial length, and the buy link and email the licence screen shows. |
| `owner-tools/Product_key_builder.html` | For you only: makes product keys. Never ship it. |
| `LICENSE.txt` | Placeholder licence that the installer shows. Replace it with your EULA. |
| `.github/workflows/build-windows.yml` | Builds the installers on GitHub, with optional signing. |

## Licensing

The app runs as a 30-day free trial from first launch. After that it locks until the user enters a product key. You make keys with `owner-tools/Product_key_builder.html`, which runs offline in Chrome or Edge.

Set up once, before your first build:

1. Open `owner-tools/Product_key_builder.html` in Chrome or Edge. Go to Set up (once) and select Create signing keys.
2. Move `ProgramMapping_signing_key_PRIVATE.json` from Downloads to a safe place and back it up. Never commit it or put it in the project folder.
3. Paste the public key into `publicKey` in `src-tauri/license-config.json`. Set `purchaseUrl` and `contactEmail` so the licence screen can tell users where to buy.

The build stops with "LICENCE SET-UP NEEDED" until step 3 is done.

To issue a key: load the private key file in the builder, enter the customer's name and email, and select Make product key. Copy the ready-made email to the customer. Export the register as CSV after each session.

How it works: each key is signed with your private Ed25519 key and tied to the customer's email. The app holds only the public key, so it can check keys offline but can't make them. The trial start is kept in the config folder, the local data folder and the Windows registry (`HKCU\Software\ProgramMapping\Desktop`), with a check value and a clock-rollback check. Press Ctrl+Shift+L in the app to see or remove the licence.

Limits: keys work offline, so a customer can share a key with someone who also knows their email. A determined user can reset the trial by clearing all three records. If you need seat limits or remote revocation, use an online licensing service such as Keygen or Lemon Squeezy instead.

## Option A. Build on your Windows PC

1. Install the tools. You only do this once.
   - Node.js LTS from nodejs.org.
   - Rust from rustup.rs. Accept the defaults.
   - Microsoft C++ Build Tools from visualstudio.microsoft.com/visual-cpp-build-tools. Tick "Desktop development with C++".
   - WebView2 is already part of Windows 10 and 11.
2. Open a terminal in this folder and run `npm install`.
3. Run `npm run dev` to open the app and try it.
4. Run `npm run build` to make the installers. The first build takes 5 to 10 minutes. You'll find them in:
   - `src-tauri\target\release\bundle\nsis\Program Mapping_4.5.16_x64-setup.exe` (the usual installer, per user or for all users)
   - `src-tauri\target\release\bundle\msi\Program Mapping_4.5.16_x64_en-US.msi` (for IT departments to deploy)

## Option B. Build on GitHub (nothing to install)

1. Create a private repository on GitHub and upload this folder.
2. Open the Actions tab, choose "Build Windows installers" and select Run workflow.
3. When the run finishes, download "ProgramMapping-windows-installers" from the run's Artifacts.

Pushing a tag such as `v4.5.16` also starts a build.

## Updating to a new tool version

1. Put the new HTML file, for example `Program_mapping_v4.5.16.html`, in `tool/`. The build uses the highest version there.
2. Run `npm run set-version 4.5.16`.
3. Build again.

`prepare-ui` makes four small changes to a copy of the tool. If a future tool version changes the code those steps rely on, the build stops and names the step, instead of shipping a broken app.

## How file access works

The tool's own code still calls the browser's File System Access functions. `desktop-bridge.js` answers those calls with native dialogs and passes every read and write to the app (`lib.rs`). The app checks each path against the folders the user picked in a folder dialog and the files picked in a Save dialog. It refuses everything else, and it never deletes a folder. Picked folders are remembered in `granted-folders.json` in the app's settings folder (`%APPDATA%\com.programmapping.desktop`). Writes go through a temporary file and a rename, so a OneDrive or Teams folder never syncs half a file.

## Before you sell it

- Rights. Clear ownership with UTAS and permission for the EA NCS 2026, GCF and Assured Assessment Standard text first.
- Identifier. Change `identifier` in `tauri.conf.json` to your own reverse domain, such as `au.com.yourcompany.programmapping`. Do this before the first public release. Changing it later moves the app's settings, so users lose their remembered folders.
- Publisher and copyright. Set `publisher` and `copyright` in `tauri.conf.json` to your company name.
- EULA. Replace `LICENSE.txt` with your licence agreement. The installer asks users to accept it.
- Licence keys. Set up your signing key (see Licensing) and keep the private key file backed up.
- Code signing. Without a signature, Windows SmartScreen warns users not to run the installer. See below.

## Code signing

Microsoft's Azure Artifact Signing is the cheapest route for an Australian organisation. Individual developers are only accepted in the USA and Canada, so sign up as your company.

1. Create the Artifact Signing account, identity validation and certificate profile in Azure.
2. Create an app registration with the "Artifact Signing Certificate Profile Signer" role.
3. In GitHub, open Settings, then Secrets and variables, then Actions. Add these secrets:
   - `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET` and `AZURE_TENANT_ID`, from the app registration.
   - `SIGNING_ENDPOINT`, for example `https://eus.codesigning.azure.net`.
   - `SIGNING_ACCOUNT`, your Artifact Signing account name.
   - `SIGNING_PROFILE`, your certificate profile name.
4. Run the workflow. It signs the app and both installers when these secrets exist.

With a certificate from a commercial certificate authority, set `certificateThumbprint` and `timestampUrl` under `bundle.windows` in `tauri.conf.json` and build on the PC that holds the certificate.

## Microsoft Store

The Store signs and hosts MSIX packages for free. Tauri builds an EXE and an MSI, not an MSIX, so convert the MSI with Microsoft's MSIX Packaging Tool and submit the MSIX in Partner Center. You can also submit the signed EXE or MSI as a Win32 app, but then you supply the signature yourself.

## Tests

- `npm test` runs the Rust unit tests: access limited to picked folders, paths with `..` refused, remembered folders, single-file Save grants, atomic writes, link handling, product keys (including one made by the key builder), the 30-day trial, edited trial records and clock rollback.
- Licensing was run end to end on Linux with WebDriver: trial badge, wrong-email refusal, activation, lock after the trial with file access refused, activation from the lock screen, clock rollback and damaged trial records. The registry copy of the trial record is Windows-only and has not been run on Windows.
- The build was also run end to end (Linux build, driven with WebDriver):
  - Auto Save wrote the workfile into the chosen folder.
  - The shared edit lock was created and then released on close.
  - Reading a folder that wasn't picked was refused.
  - Remembered folders came back after a restart.
  - The Save dialogs wrote a report and a workfile.
  - A cancelled Save kept the unsaved state.
  - The unsaved-changes warning on close worked for both Cancel and Close.
- It has not yet been built or run on Windows itself. Build it there and check it before you sell it.
