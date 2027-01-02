# IureFiles

**English** · [Español](README.es.md)

Browse your folders, look at and play what is in them, and find any file by name, type, date or contents. It also
keeps them in order: tag them, link them to clients and projects, create folders, rename, copy, move and send to
the trash, **only when you ask and with undo**. Everything happens on your computer: neither text nor names leave it.

![IureFiles window](docs/screenshots/1.png)

> **Early version.** Most tested on Linux; the Windows and macOS packages are newer and not yet signed.

The window is in English and Spanish. The full plan ([docs/plan.md](docs/plan.md)) and the measurements
([phase 3](docs/fase-3.md), [phase 2](docs/fase-2.md), [phase 1](docs/fase-1.md), [phase 0](docs/fase-0.md)) are in Spanish.

## Install on Linux

From [iureapps](https://github.com/ellaguno/iureapps), the suite's launcher, or with the packages of the
[latest release](https://github.com/ellaguno/iurefiles/releases/latest): `.AppImage`, `.deb`, `.rpm` or `.tar.gz`
(unpack it and run `./instalar.sh`). Changes are listed in [CHANGELOG.md](CHANGELOG.md), in Spanish. Or build it:

```bash
cargo build --release -p iurefiles && packaging/linux/instalar.sh
```

It needs a keyring (GNOME Keyring or KWallet) and, for sound, PipeWire, PulseAudio or ALSA (`pw-cat`, `pacat` or
`aplay`). `instalar.sh --quitar` removes what `instalar.sh` installed.

## Install on Windows and macOS

Also from iureapps or the [latest release](https://github.com/ellaguno/iurefiles/releases/latest). They are **not signed
yet**, so the system warns you the first time:

- **Windows 10 or 11** (`…windows-x64.exe`): if SmartScreen appears, choose *More info* and *Run anyway*. It installs
  for your user, without administrator rights.
- **macOS 12 or later**, Apple silicon or Intel (`…macos-universal.dmg`): drag IureFiles to Applications and open it;
  when macOS blocks it, go to *System Settings › Privacy & Security* and choose *Open Anyway*.

`SHA256SUMS` in each release lets you check what you downloaded.

## Keyboard

Just type; the arrows move through the results and Enter opens. Ctrl+K shows every command with its shortcut.

Inside a folder you see its contents, and what you type is searched within it. Alt with the arrows goes back,
forward and up; Ctrl+H shows hidden files.

| Key | What it does |
|---|---|
| Ctrl+Shift+N | New folder |
| F2 | Rename |
| Ctrl+C, Ctrl+X, Ctrl+V | Copy, cut and paste, also with other applications |
| Delete | Move to the trash; nothing is erased |
| Ctrl+Z | Undo |
| Ctrl+T | Tag or link |
| Ctrl+S | Save this search |
| Ctrl or Shift with click, Ctrl+A | Select several |

If there is already something with that name, it asks. What gets replaced goes to the trash.

## Tags, clients, projects and contacts

They are kept encrypted next to the index, never inside your files, and **follow the file** when it is renamed or
moved, even outside IureFiles. When it is not certain which file it is, IureFiles asks instead of guessing. They can
be exported to JSON (a full backup, which can be imported) or CSV; the exported file is not encrypted.

**Suggestions** propose whose each file is and say why: its tax ID is in the text, it is in a folder with that name,
the rest of its folder already is. Give a client, project or contact the data it is recognized by and accept them one
by one or all at once. Nothing is linked by itself, and it is all worked out on your computer.

A **folder rule** links whatever arrives in it by itself: link the folder to its client and tick “Also what arrives in
this folder later”.

If you use **Iurefficient**, it can bring your clients, contacts and projects from there: turn it on in the settings and it
uses the session of your other apps of the suite. It is the only thing that connects to the internet, and it sends nothing
about your files.

## Meetings

With IureTranscribe installed, your meetings show up in the sidebar: each recording with its minutes, summary and
transcript. Search what was said, and click a line to play it from there.

## Mail attachments

With IureDesk installed, the files people sent you are searchable by name, content, sender or subject, with previews.
Open one, see its message or save it to a folder; if you already have that file, it says where.

It is **off by default** and turned on mailbox by mailbox. Only messages IureDesk has already downloaded count, their
text is kept encrypted in a separate index that AI assistants cannot see, and turning a mailbox off deletes it.

In the next version, IureDesk will also be able to show next to each email the files you linked to that person, with a
permission of its own.

## Search

`contract "in writing" type:pdf client:acme after:2026-01 -draft`

- **Operators**, in English or Spanish: `type:`, `name:`, `folder:`, `content:`, `before:`, `after:`, `status:`,
  `tag:`, `client:`, `project:`, `contact:` and `without:` (`without:link`, `without:client`…).
- Quotes for phrases and `-` to exclude. Accents and case do not matter.
- It reads PDF, Word, Excel, PowerPoint, OpenDocument, HTML and text. Anything else is indexed by name. Network
  drives and files that are only in the cloud are indexed by name, without downloading them.
- **`.iurefilesignore`** leaves files out, with the syntax of `.gitignore`.

## AI assistants (MCP)

An assistant can search your files and read their text, if you allow it in Settings › AI assistants. It is **off by
default**, allowed folder by folder and read-only, and there is a log of what was looked up. IureFiles sends nothing
anywhere, but **an assistant that works in the cloud does receive what it reads**.

```json
{ "mcpServers": { "iurefiles": { "command": "iurefiles", "args": ["--mcp"] } } }
```

## Command line

`iurefiles-cli` is for measuring. It uses its own index, **not encrypted**: only for test folders. Its commands are
described in the [Spanish README](README.es.md#línea-de-comandos).

## Layout

| Crate | What it does |
|---|---|
| `model` | Common types |
| `scan` | Walks folders and decides what stays out |
| `extract` | Gets the text and prepares what is shown, in separate processes with time and memory limits |
| `media` | Plays audio and video, also in separate processes |
| `crypt` | Encryption of the index |
| `store` | Index (redb and tantivy), search, tags and links |
| `ops` | The only one that changes files: new folder, rename, copy, move, trash and undo |
| `engine` | Continuous indexing, watching, links that follow their files, duplicates and thumbnails |
| `mcp` | Read-only search for assistants |
| `ui` | The window |
| `iurefiles` | The application |
| `iurefiles-cli` | Command line for measuring |

## License

Apache-2.0. See [NOTICE](NOTICE).
