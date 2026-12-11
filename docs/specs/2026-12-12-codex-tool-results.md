# Codex tool results

A tool card belongs to one call id. Input completion closes the arguments. Output can arrive after that point, including while another call is running. The same result renderer serves the live view, the host snapshot on reattachment and the transcript on disk.

| Source | Card |
| --- | --- |
| Started | Input, waiting for output |
| Command output delta | Append to that call only |
| Completed | The aggregate replaces the stream. A missing aggregate keeps streamed text. Empty commands show exit status. |
| Host snapshot | Restore the latest output once |
| Rollout | The saved item takes over by id. Keep the reader's expanded card. |
| Image view | Prefer a matched recorded preview. Use a readable local file when no preview is available. Explain missing images. |

Codex 0.177.1 reports command output as text in app-server and in the rollout. The app-server image item supplies a path. An exec wrapper can record several image results in an ordered response array. Use that array only when the wrapper id and number of image items agree. Search and listing skip image loading. Secret question answers stay redacted.
