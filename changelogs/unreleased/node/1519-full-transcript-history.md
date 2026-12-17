### Fixed

- Node: Long agent sessions with many large tool outputs keep their earlier entries in the retained follow window instead of shrinking to the short live tail (#1519).
- Node: Agent transcripts longer than 32 MiB are streamed from the start of the file with incremental append caching instead of being truncated (#1519).
