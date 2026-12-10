# Privacy and security

[Back to README](../README.md)

- **What goes to a model.** Only when you use AI. The prompt, the frozen canvas as structured data, and for vision models the frozen canvas as a PNG go to the OpenCode service you configure. That service sends them to its model provider. Local drawing, saving and export never call a model.
- **OpenCode CLI arguments.** Crtalo passes request data to the OpenCode CLI as command-line arguments. On a shared machine, other local users may be able to read them.
- **Chats are not archived.** Each AI prompt runs in a fresh OpenCode session with only the three Crtalo canvas tools allowed. Crtalo archives that session after the prompt. It never archives your ordinary chat sessions.
- **The service.** `--serve` listens on `127.0.0.1` only. Every route needs the bearer token. It rejects requests that carry a browser `Origin`. Keep the token in a file only you can read, outside version control. Do not put the service behind a network proxy or share the token. It accepts at most four jobs at once. Jobs stay on disk until you remove them; the service does not delete them. On restart, jobs whose process is gone are marked interrupted.
- **Live drawing from chats.** OpenCode chats draw in an open window only when **Let OpenCode chats draw in this window** (Settings > OpenCode connection) is on. It is **off** by default, and you can turn it off at any time. The AI panel only runs when you send a prompt.
- **Updates.** `crtalo update --check` and Help > Check for updates contact the git remote of your installation (by default the repository's `origin`) to list release tags, and `update` downloads and verifies the release archive, or builds the source for a checkout install. They run only when you ask. Nothing else goes online for updates: there are no automatic checks, no installs without your go-ahead, and no telemetry.
- **Images.** Images are stored beside the drawing, named by their SHA-256 hash, and are checked before they are stored. PNG, JPEG, WebP and SVG are accepted. Files up to 32 MB (SVG up to 4 MB), up to 8,192 pixels per side and 48 million pixels in total. Saving pauses if a referenced image is missing.
