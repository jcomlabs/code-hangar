# Code Hangar 0.1.3

Released: 4 December 2026. The installers were rebuilt later that month (see [Rebuilt installers](#rebuilt-installers)).

This is the first public version of Code Hangar. It is an early preview, for Windows only.

## What Code Hangar does

- Finds the projects your AI coding apps worked on, from the project lists and conversations those apps keep on your PC.
- Shows what your AI tools changed since you last looked, with Git changes beside them.
- Reads Markdown and code with plain-language notes, and lets you fix a file one change at a time, keeping the previous version.
- Searches your project docs at once, and code, AI conversations, or the other text files and databases of your projects when you ask.
- Shows the folders on your drives in the Explorer, biggest first, with your projects in color. A drive is measured only when you ask.
- Helps you free up space, in your projects or in a folder outside them: back up, then delete; send to the Recycle Bin; or move to a recovery folder.
- Puts back the files you moved to a recovery folder, or deletes them for good when you're sure.
- In the AI Connector, explains code with an AI you choose and lets your AI apps work with Code Hangar, with your permission.

## Two editions

Both editions are free and open source (Apache-2.0). They use the same data on your PC, so you can install either or both and switch at any time. Only one can be open at a time.

| Edition | What's in it | Internet |
|---|---|---|
| **Code Hangar** | Everything above except the AI features. No AI inside. | Code Hangar itself never connects: it has no network code of its own. |
| **Code Hangar AI Connector** | Everything in Code Hangar, plus Explain with AI, Second opinion and connected AI apps. | Off until you set up an online AI service, and Code Hangar asks you before the first connection. A local AI model on your PC needs no internet. |

Choose **Code Hangar** if you want an app that never connects to the internet by itself. A command-line tool you open, or a project check you run, is your own program and may use the internet. Choose **Code Hangar AI Connector** if you want to connect your AI apps or an AI of your choice.

## Safety model

Nothing in your files changes until you confirm it. The one exception is yours to turn on: with **Let AI apps make changes** on, a connected AI app can back up, edit and put back files of its projects without asking each time, and Code Hangar keeps the old text of what it edits. In Review & clean, a delete asks how: after a backup, to the Recycle Bin, or permanently with no copy, and you confirm the exact number of files. A delete leaves the private and protected files Code Hangar recognises (such as `.env` and keys) where they are unless you tick them for that delete; a move to a recovery folder, and the backup made for it, include them after a warning. A delete always leaves files another project uses and files that are open. Code Hangar never follows or deletes a link, such as a junction or symbolic link. Code Hangar only reads your Git repositories: it never commits, pushes or changes a branch. The one way to lose a project's Git history here is a cleanup where you tick **Include the Git history** yourself.

## Installing: Windows will warn you

The installers are not signed with a paid certificate. When you run one, Windows SmartScreen shows "Windows protected your PC" and "Unknown publisher".

1. Check the file's SHA256 first (see below).
2. Choose **More info**, then **Run anyway**.

Each installer installs for your Windows user only and needs no admin rights. When Code Hangar asks for permission to delete files for good, Windows also shows "Unknown publisher". That's expected.

Signing with a trusted certificate is planned for a later version.

## Rebuilt installers

The installers first published with 0.1.3 were replaced later in December 2026. The version is still 0.1.3, but the files and their hashes are different. What changed:

- The licences of the open source parts Code Hangar is built with are now inside each installer.
- What a connected AI app can read, ask for and see about your other projects is held to tighter limits.
- A file that was moved but couldn't be checked at its new place is still listed in Recovery.
- Uninstalling one edition never deletes the data the other edition still uses.
- Large lists of projects answer much faster: opening Code Hangar, Quick open (Ctrl+P), cleanup checks, What changed and searches.
- A scan finishes even when another part of Code Hangar is saving at the same moment. Before, the folder could stay marked as not fully read until you scanned it again.
- In What changed, an earlier copy of a conversation is no longer listed under Saved from earlier reviews when newer copies hold all its changes, so that list can be shorter than before. Nothing saved was deleted.
- The first start after this update takes longer, once, while Code Hangar prepares its list for faster searches: about 10 seconds with a very large list on a fast PC, more on a slower one.
- These documents describe what the app does more exactly.

If you installed one of the first ones, run the new installer over it. Your data stays.

## Verify your download

Each release comes with a `SHA256SUMS` file. Save it in the same folder as the installer. Then open PowerShell in that folder and run:

```powershell
foreach ($line in Get-Content .\SHA256SUMS) {
  $expected, $name = $line -split '  ', 2
  if (Test-Path -LiteralPath $name) {
    $actual = (Get-FileHash -LiteralPath $name -Algorithm SHA256).Hash
    if ($actual -eq $expected) { "OK         $name" } else { "DIFFERENT  $name  (don't run it)" }
  }
}
```

Each installer you downloaded should show OK. To check one file by hand, run `Get-FileHash '.\Code-Hangar_0.1.3_x64-setup.exe' -Algorithm SHA256` (or `Code-Hangar-AI-Connector_0.1.3_x64-setup.exe`) and compare the hash with its line in `SHA256SUMS`. Upper or lower case doesn't matter.

## Known limitations

- **Windows only.** Projects inside WSL are found from Windows when you turn that option on. There's no Mac or Linux version yet. Work on a port starts when the "Mac and Linux" issue reaches 100 thumbs-up.
- **Smart App Control blocks the installer.** On a Windows 11 PC with Smart App Control on, Windows refuses to run it, with no "Run anyway". Code Hangar can't be installed there until its releases are signed. Turning Smart App Control off usually can't be undone, so this isn't a suggestion to turn it off.
- **Seeing Git changes needs Git for Windows installed.**
- **Search inside files may miss Chinese, Japanese or Korean words** that sit inside a sentence in your project docs.
- **Uninstalling: the "Delete the application data" box erases more than it says.** It is unticked by default, and has no effect while the other edition is installed. If you tick it, the uninstaller erases Code Hangar's project list, its Recovery records, the previous versions of files you edited in Code Hangar, and its backups of AI app project lists. Files in a recovery folder stay on disk, but Code Hangar can no longer put them back for you. Your project files and the backup and recovery folders you chose are not touched. This can't be undone, so leave the box unticked unless you want a clean slate.
- **Shrink needs room.** Shrinking Code Hangar's data file needs free disk space about the size of that file and a lot of memory, and can take several minutes. Code Hangar warns you before it starts but doesn't check the space for you yet. If a shrink fails, nothing is lost and the file stays as it was.
- **Early preview.** Things may change before 1.0.
- **No automatic updates and no telemetry.** Check the [Releases page](https://github.com/jcomlabs/code-hangar/releases) for new versions.
- **Connecting AI apps is new.** AI apps change their settings files from time to time, so connecting one may need a fix after an app update.
- **No independent security audit yet.** Code Hangar has many automated tests, but nobody outside the project has audited it.

More known issues are in [KNOWN_ISSUES.md](../KNOWN_ISSUES.md). For the technical details, see the [README](../README.md), [SECURITY.md](../SECURITY.md) and [SECURITY_INVARIANTS.md](../SECURITY_INVARIANTS.md).
