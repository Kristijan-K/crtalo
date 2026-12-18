# Getting started and tutorials

[Back to README](../README.md)

On a new installation, a one-time welcome introduces the canvas and offers a short hands-on tour. The tour finishes with optional AI and chat setup, and you can skip either part and draw locally without an account or a model. Reopen the tour or setup later from Settings or Help; opening a drawing or responding to a recovery offer takes precedence over the first-run welcome.

The guided tour highlights the real controls in the editor. Its prompts are not drawing elements and do not appear in exports. If you choose to try a tool, the marks you make are ordinary editable, undoable drawing content.

To explore [Open images](features.md#open-images), choose **Tutorials → Open & save files → Guide me**. The highlights follow the File menu, **+**, numbered pills and sidebar. The drawing name below the pills tells you which drawing you are editing. Try **Ctrl+N**, make a mark, then use **Ctrl+Tab** to switch back and forth.

The in-app tutorial library has searchable visual cards with shortcuts and step-by-step instructions. It works offline. Help (**?**) also has a **What's new** tab built from the bundled `CHANGELOG.md`: the installed version and date, highlights, previous releases, unreleased notes marked as not yet released and the full changelog, with Tutorial library and Guided tour buttons always in its footer. The same topics are indexed in [Tutorials](tutorials.md); existing [replay demos](features.md#replay-videos-and-the-window-frame) supplement the cards. For maintainers, [Tutorial authoring](tutorial-authoring.md) explains how to keep the catalog and documentation in sync.

AI setup uses an existing OpenCode service and shows enabled models that support tools. OpenCode handles provider sign-in; Crtalo does not ask for provider credentials. Connecting a chat to the separate local MCP service is optional, as is allowing a chat to draw into a particular open window. Review the instructions and permissions before making either connection. See [AI and agents](agents.md) for the setup paths.

Setup never rewrites your OpenCode configuration: it prepares a fragment to merge by hand, so comments and unrelated settings stay as they are. Checking the connection without approval sends no token; a separate, clearly labelled action can send the token to the local listener after you approve the exposure. Creating a token or starting the local service happens only after its own confirmation, never at startup or login.
