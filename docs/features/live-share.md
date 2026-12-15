# Live Share

[Back to feature tour](../features.md)

Live Share lets people work on one drawing at the same time, directly between their computers. There is nothing to sign up for or configure: the host clicks **Share**, copies a link, and each guest pastes it into their own Crtalo window.

## Hosting

Choose **File → Share live…** in the menu bar, the **Share** button at the top of the window, or **Share drawing live** in the Command Palette (File section). Crtalo starts the room in your window and copies a `crtalo://join/…` link to the clipboard. The Share popover shows the link, with **Copy link** to copy it again, and the list of participants.

The drawing stays on your disk. Guests do not receive the file. They receive a copy of the drawing in memory, and their edits are sent to your window, which applies them and saves them into your drawing file as it does for your own edits. Crtalo does not upload the drawing to any server; it reaches guests only over the room's connections.

Hosting works in an open window only. The headless service (`crtalo --serve`) does not host or join a room, so agents using the MCP service do not take part in a Live Share session.

## Joining

Open **Open → External** (the **External** entry in the Open dialog's sidebar), paste the `crtalo://join/…` link, and choose **Connect**. You can add a display name that others see; it is saved in your settings. You can also start Crtalo with the link on the command line, `crtalo --join "crtalo://join/…"`.

When the connection succeeds, the drawing opens in your window as a live session, with the host's current state. Your window does not write to a drawing file of its own: **Save drawing** only confirms that the session is synced. Use **Save local copy…** in the Share popover (or **Save copy…** in the top bar) to write the drawing to a file of your own. That copy is a separate file from the shared drawing, and it is never merged back automatically. While the session is live, Crtalo asks what to do with it: **Open the local copy** leaves the session and continues in the copy as an ordinary, editable drawing, and **Stay in the live session** saves the file and leaves it alone, so you stay in the session.

## Access

The host chooses the access for the whole room in the Share popover:

- **Can edit** (the default): every guest can change the drawing.
- **View only**: guests see the drawing, cursors and selections, and can still look at its pictures. They cannot edit the drawing or add pictures to the host's folder: their edits are refused with the message "View-only live session: ask the host for edit access." Switching back to **Can edit** lets them edit again.

A guest's window shows the same access, and it names a host switch as it happens.

## What guests see

Each participant has a colour. Their cursor is shown on the canvas, and the things they have selected get a subtle outline in their colour, so you can see what others are working on without the drawing being locked. The Share popover lists the participants, with the host marked and yourself marked as You. Each link shows whether it is connected:

- **Direct P2P**: the two computers talk to each other directly.
- **Relayed (E2EE)**: the traffic passes through a relay server, but it is encrypted end to end. See [Privacy and security](../privacy.md).

The host can **Kick** a participant from the list. A kicked guest's session ends: see [When the connection drops](#when-the-connection-drops).

## AI in a shared room

An AI job started in the room takes a claim on its area for everyone, as a local job does. Its claim shows as a dashed frame on every window, and the job's live preview is drawn for the people in the room. A person's edit to an area that an AI job has claimed is refused until the job finishes. Each person runs their own AI jobs with their own agent and settings; the host only coordinates which job may work where. See [AI in the app](../features.md#ai-in-the-app).

## When the connection drops

If a guest's connection drops, the guest's window says it is reconnecting and retries every few seconds until it connects again or the guest disconnects. On reconnection it takes the host's current state and sends again any of its edits the host had not confirmed, so an edit made just before the drop is not lost.

If the host stops sharing, quits Crtalo cleanly, or removes a guest with **Kick**, that guest's session ends. The guest's window keeps the last state it synced, but it becomes **read-only**: its edits are refused, and the top bar and Share popover show "Session ended · Save a local copy to keep editing". The popover also gives the reason, "Host stopped sharing" or "Removed by host". Use **Save local copy…** to keep the drawing in a file of your own; the copy opens at once as an editable drawing, because the session has already ended. Joining another session from an ended window is refused until you have saved a local copy. The host's file keeps the changes the host's window had applied.

A window that is only reconnecting after a short drop is not ended. It keeps its edits, sends them again when the connection returns, and stays editable while it waits.

When a guest disconnects or leaves, the others see them leave the participant list. Their cursor and selection disappear with them.

## Sharing links

A link is a credential. It contains the room's secret, and anyone who has it can join while the host is sharing. It also contains the host's network address, so the people who receive it can reach the host's computer. Send a link only to people you want in the drawing, and stop sharing when they no longer need it. A new **Share live…** after **Stop sharing** creates a new room and a new link.

## Limits

- Only open windows host and join. The headless service and agent chats do not take part.
- Both sides need this version or later. A guest on an older build cannot join, and a host refuses a guest whose protocol version differs, with a "Protocol version mismatch" message.
- Connections need a network path. Direct connections work where the network lets two computers reach each other; otherwise traffic is relayed, which needs outbound connections to the relay servers.
- Like the rest of Crtalo, Live Share is tested by hand on Linux only; macOS and Windows are unconfirmed (see [Current limitations](../limitations.md)).

See [Privacy and security](../privacy.md) for what leaves your computer, and [Current limitations](../limitations.md) for what is not finished.
