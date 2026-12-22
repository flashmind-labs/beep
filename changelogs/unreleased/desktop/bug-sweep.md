### Fixed

- Desktop: File and sheet tabs keep unsaved edits when you switch to another session and back. A sheet keeps its edits when you move its tab to another dock.
- Desktop: A message that the machine refused after you left a session returns to that session's input field.
- Desktop: Retrying with another model no longer sends into another session that you opened meanwhile.
- Desktop: Starting an agent from a project's bar leaves another project's draft, model and attachments alone. Attachments stay with their own project.
- Desktop: Saving a CSV file writes back only the rows you changed. A CSV file that is not UTF-8 opens read-only.
- Desktop: Saving no longer damages an .xlsx file whose tags have a prefix. Editing the first cell of a filled formula keeps the formula of the other cells.
- Desktop: Escape cancels a cell edit in a spreadsheet, and cells are locked while a save runs.
- Desktop: A short OpenUI block with nested references no longer freezes the window.
- Desktop: Load more in the session list no longer loses a session when new ones arrive.
- Desktop: The split session tab follows a streaming reply.
- Desktop: A closed @ or / menu stays closed until you type again.
- Desktop: Instructions are not saved over a newer version that another device saved while your draft was open. The save is refused instead.
- Desktop: Local dictation works when you retry a cancelled model download. Closing a window while dictation starts now ends dictation.
- Desktop: Moving a session from a subfolder or worktree on a Windows machine now works from macOS and Linux desktops.
- Desktop: A left project folder is kept when its machine does not say which folders are home or shared.

### Security

- Desktop: Plugins without the ui.add permission can no longer read session names or place anything in the app.
- Desktop: A plugin whose manifest links to a device or a huge file is refused.
