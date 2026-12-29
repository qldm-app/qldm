# Security policy

## Supported versions

Security fixes are provided for the latest release only.

## Reporting a vulnerability

Do not open a public issue. Use *Security → Report a vulnerability* in this repository and include the impact, the conditions for an attack and the steps to
reproduce it. Remove real cookies and private links.

## Scope

In scope:

- Writing outside the selected folder, overwriting files or executing code through a server, web page, torrent or media file
- Exposure of cookies or authorization headers to other sites, logs or unencrypted files
- Access to the background service or the native messaging host by other users, web pages or extensions
- Corrupted or modified files reported as complete
- Misuse of the video download button by a web page
- Installation of updates that are not authentic or are older than the installed version
- Bypassing the restrictions under which yt-dlp and QuickJS run. Report vulnerabilities in these programs to their projects

Out of scope:

- Attacks by programs that already run under the same user account
- Download addresses stored in plain text in the download list
- Servers that deliver incorrect files

The security design is described in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md#security).
