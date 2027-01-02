# Check your download

How to make sure your vicerpf is the real one, and what to do when Windows warns you about it.

## Where to get it

Download vicerpf from one of these two places:

- the [releases on GitHub](https://github.com/0x000NULL/vicerpf/releases)
- the mirror that [the README](../../README.md#where-to-download) links to

ViceHook also comes with a copy, in the `vicerpf` folder next to its `install.bat`. For Python and Rust there are packages on PyPI and crates.io. A copy from anywhere else isn't from me.

Some GitHub repos that show up next to the real GTA VI tools look like malware. Two are named OpenIV and one says it's a PC port. They link to installers. Don't run them.

## Check who signed it

This is the quickest way. The Windows builds are signed since 0.9.5.

1. Right-click `vicerpf.exe` and click **Properties**.
2. Open the **Digital Signatures** tab.
3. The name of the signer has to be **Ethan Aldrich**.
4. Click the name, then **Details**. It has to say **This digital signature is OK**.

If there's no such tab, the file is older than 0.9.5 or it's not from me. If Windows says the signature isn't valid, somebody changed the file. Delete it.

The mod loader, `vicerpf_mods.dll`, is signed the same way since its version 0.2.5.

## Check the hash

A hash is a long number made from a file. If one byte differs, the number is different. Every release has a file `SHA256SUMS` with the right numbers.

1. Download the zip and `SHA256SUMS` from the same release.
2. Open your Downloads folder. Click the address bar, type `cmd` and press Enter.
3. Type this with your version and press Enter:

```bat
certutil -hashfile vicerpf-v0.16.0-windows-x64.zip SHA256
```

4. Open `SHA256SUMS` with Notepad and find the line with your zip's name. The two numbers have to be the same.

When vicerpf downloads the mod loader or an update for you, it does this check itself. A file that doesn't match isn't saved.

## Check where it was built

Releases are built on GitHub from the public source code, and GitHub keeps a record for each file. With the [GitHub CLI](https://cli.github.com/) you can check it:

```bat
gh attestation verify vicerpf-v0.16.0-windows-x64.zip -R 0x000NULL/vicerpf
gh attestation verify vicerpf_mods.dll -R 0x000NULL/vicerpf-modloader
```

## Windows protected your PC

Windows can show a blue window with that title when you open a program from a download. Check the zip first, with one of the ways above. If it's right, click **More info**, then **Run anyway**.

## Mods from other people

These checks only say that vicerpf is real. A mod for vicerpf has game files in it, like textures and sounds, and no programs. If a mod's page tells you to run an installer, that isn't a mod for vicerpf.

In 0.5.0 to 0.9.8 a mod could write files outside its own folder. That is fixed in 0.9.9, so use 0.9.9 or newer. ViceHook 0.21.0 to 0.30.0 came with an older vicerpf that has the problem too. The [notes of 0.9.9](https://github.com/0x000NULL/vicerpf/releases/tag/v0.9.9) say how to replace it.
